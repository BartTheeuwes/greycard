//! `greycard export`, the editor's `--export` on the command line:
//! the process writes the file and exits 0, a frame without what its
//! edit names exits 2, and a frame that will not decode exits 1 with
//! the reason on stderr. On a linear DNG of the test's own writing, so
//! it needs no sample raw. The editor's own tests run the same through
//! its `--export`.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::time::{Duration, Instant};

/// A folder of the test's own, gone when the test is, however it ends.
struct Scratch(PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        greycard_core::testing::remove_dir_retry(&self.0);
    }
}

/// A linear DNG of a textured ramp, `width` by `height`.
fn dng(path: &Path, width: usize, height: usize) {
    use greycard_core::raw::{
        Calibration, CfaPattern, LevelPattern, Levels, Orientation, RawFrame, Samples, SensorLayout,
    };
    let m = greycard_core::color::WORKING_SPACE
        .from_xyz_matrix()
        .expect("the working space has a matrix");
    let frame = RawFrame {
        make: "Test".into(),
        model: "Cam".into(),
        other_names: Vec::new(),
        width,
        height,
        channels: 1,
        layout: SensorLayout::Cfa(CfaPattern::rggb()),
        samples: Samples::U16(Vec::new()),
        levels: Levels {
            black: LevelPattern::uniform(0.0, 1),
            white: LevelPattern::uniform(65535.0, 1),
            black_deltas: None,
            saturation: None,
        },
        as_shot_coefficients: Some([2.0, 1.0, 1.6]),
        calibrations: vec![Calibration {
            illuminant: 21,
            color_matrix: m.rows.iter().flatten().map(|v| *v as f32).collect(),
            forward_matrix: None,
        }],
        crop: None,
        orientation: Orientation::Normal,
        shot: Default::default(),
        dng: Default::default(),
    };
    let mut data = Vec::with_capacity(width * height * 3);
    for y in 0..height {
        for x in 0..width {
            let v = 0.5 + 0.2 * (x as f32 * 0.13).sin() * (y as f32 * 0.09).cos();
            let ramp = 0.02 + 0.9 * x as f32 / width as f32;
            data.extend_from_slice(&[ramp * v * 0.5, ramp * v, ramp * v * 0.6]);
        }
    }
    let image = greycard_core::CameraImage::from_data(width, height, data).unwrap();
    let mut file = std::fs::File::create(path).unwrap();
    greycard_core::dng::write_linear_dng(
        &mut file,
        &frame,
        &image,
        [2.0, 1.0, 1.6],
        &Default::default(),
    )
    .unwrap();
}

/// `greycard export` on `args`, its settings, caches and log in
/// `home`, waited on for at most two minutes.
fn export(home: &Path, args: &[&std::ffi::OsStr]) -> Output {
    export_with(home, args, &[])
}

/// `export` with more of the environment set.
fn export_with(home: &Path, args: &[&std::ffi::OsStr], env: &[(&str, &std::ffi::OsStr)]) -> Output {
    export_in(Path::new("."), home, args, env)
}

/// `export_with`, run from the folder `at`.
fn export_in(
    at: &Path,
    home: &Path,
    args: &[&std::ffi::OsStr],
    env: &[(&str, &std::ffi::OsStr)],
) -> Output {
    let started = Instant::now();
    let child = Command::new(env!("CARGO_BIN_EXE_greycard"))
        .current_dir(at)
        .arg("export")
        .args(args)
        .envs(env.iter().copied())
        .env_remove("DISPLAY")
        .env_remove("WAYLAND_DISPLAY")
        .env("XDG_CONFIG_HOME", home.join("config"))
        .env("XDG_DATA_HOME", home.join("data"))
        .env("XDG_CACHE_HOME", home.join("cache"))
        .env("XDG_STATE_HOME", home.join("state"))
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .expect("greycard starts");
    let id = child.id();
    let waited = std::thread::spawn(move || child.wait_with_output().expect("waited on"));
    while !waited.is_finished() {
        if started.elapsed() > Duration::from_secs(120) {
            let _ = Command::new("kill").arg(id.to_string()).status();
            panic!("greycard export ran past two minutes");
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    waited.join().unwrap()
}

#[test]
fn an_export_s_exit_code_says_how_it_went() {
    let home = Scratch(
        Path::new(env!("CARGO_TARGET_TMPDIR"))
            .join(format!("greycard-headless-export-{}", std::process::id())),
    );
    greycard_core::testing::remove_dir_retry(&home.0);
    std::fs::create_dir_all(&home.0).unwrap();
    let source = home.0.join("frame.dng");
    dng(&source, 240, 160);
    let out = home.0.join("out.jpg");
    let ran = export(
        &home.0,
        &[
            source.as_os_str(),
            "--no-sidecars".as_ref(),
            "--long-edge".as_ref(),
            "120".as_ref(),
            out.as_os_str(),
        ],
    );
    let said = String::from_utf8_lossy(&ran.stderr);
    assert!(ran.status.success(), "{said}");
    assert!(said.contains("exported"), "{said}");
    let picture = image::open(&out).unwrap();
    assert_eq!((picture.width(), picture.height()), (120, 80));

    // An edit that asks for a Subject mask, with no model downloaded
    // (the run's cache is the test's own, and empty): the file is
    // written without it, the frame and the shape named on stderr,
    // and exit 2.
    let masked = home.0.join("masked.dng");
    std::fs::copy(&source, &masked).unwrap();
    let mut sidecar = greycard_edit::Sidecar::default();
    {
        let mut e = sidecar.current().clone();
        {
            e.adjustments.push(greycard_edit::Adjustment {
                name: "Person".into(),
                mask: greycard_edit::mask::Mask {
                    components: vec![greycard_edit::mask::Component {
                        shape: greycard_edit::mask::Shape::Subject { fine: false },
                        ..Default::default()
                    }],
                    invert: false,
                    ..Default::default()
                },
                ..Default::default()
            })
        }
        sidecar.record(e);
    }
    sidecar
        .save_unchecked(&masked, greycard_edit::Placement::Beside)
        .unwrap();
    let without = home.0.join("without.jpg");
    let ran = export(&home.0, &[masked.as_os_str(), without.as_os_str()]);
    let said = String::from_utf8_lossy(&ran.stderr);
    assert_eq!(ran.status.code(), Some(2), "{said}");
    assert!(
        said.contains("masked.dng") && said.contains("Person's Subject shape"),
        "{said}"
    );
    assert!(
        said.contains("without something its edit names that this machine has not got"),
        "{said}"
    );
    assert!(without.is_file());

    // An edit that names a camera profile in the run's profile folder
    // that will not read (a few bytes of garbage): written under the
    // file's own, the profile named on stderr, and exit 2.
    let profiles = home.0.join("data").join("greycard").join("profiles");
    std::fs::create_dir_all(&profiles).unwrap();
    std::fs::write(profiles.join("Garbage.dcp"), b"not a profile").unwrap();
    let profiled = home.0.join("profiled.dng");
    std::fs::copy(&source, &profiled).unwrap();
    let mut sidecar = greycard_edit::Sidecar::default();
    let mut e = sidecar.current().clone();
    e.camera.profile = greycard_edit::camera::ProfileChoice::Named("Garbage".into());
    sidecar.record(e);
    sidecar
        .save_unchecked(&profiled, greycard_edit::Placement::Beside)
        .unwrap();
    let unread = home.0.join("unread.jpg");
    let ran = export(&home.0, &[profiled.as_os_str(), unread.as_os_str()]);
    let said = String::from_utf8_lossy(&ran.stderr);
    assert_eq!(ran.status.code(), Some(2), "{said}");
    assert!(
        said.contains("profiled.dng")
            && said.contains("the camera profile Garbage: it would not read; written without it"),
        "{said}"
    );
    assert!(unread.is_file());

    // A frame that will not decode: exit 1, and why on stderr.
    let broken = home.0.join("broken.CR3");
    std::fs::write(&broken, b"not a raw").unwrap();
    let ran = export(
        &home.0,
        &[
            broken.as_os_str(),
            "--no-sidecars".as_ref(),
            home.0.join("broken.jpg").as_os_str(),
        ],
    );
    let said = String::from_utf8_lossy(&ran.stderr);
    assert_eq!(ran.status.code(), Some(1), "{said}");
    assert!(said.contains("failed"), "{said}");
    assert!(!home.0.join("broken.jpg").exists());

    // A set asked of one frame's file: refused, nothing written.
    let ran = export(
        &home.0,
        &[
            source.as_os_str(),
            masked.as_os_str(),
            home.0.join("again.jpg").as_os_str(),
        ],
    );
    let said = String::from_utf8_lossy(&ran.stderr);
    assert_eq!(ran.status.code(), Some(1), "{said}");
    assert!(said.contains("names a set"), "{said}");
    assert!(!home.0.join("again.jpg").exists());

    // A version asked with no sidecars read: refused, nothing written.
    let ran = export(
        &home.0,
        &[
            source.as_os_str(),
            "--no-sidecars".as_ref(),
            "--version-name".as_ref(),
            "Warm".as_ref(),
            home.0.join("version.jpg").as_os_str(),
        ],
    );
    let said = String::from_utf8_lossy(&ran.stderr);
    assert_eq!(ran.status.code(), Some(1), "{said}");
    assert!(
        said.contains("--version-name reads each frame's sidecar"),
        "{said}"
    );
    assert!(!home.0.join("version.jpg").exists());

    // Both into a folder: each under its own edit, the Subject frame
    // without its shape, so exit 2.
    let mut folder = home.0.join("set").into_os_string();
    folder.push(std::path::MAIN_SEPARATOR_STR);
    let ran = export(&home.0, &[source.as_os_str(), masked.as_os_str(), &folder]);
    let said = String::from_utf8_lossy(&ran.stderr);
    assert_eq!(ran.status.code(), Some(2), "{said}");
    assert!(home.0.join("set").join("frame.jpg").is_file(), "{said}");
    assert!(home.0.join("set").join("masked.jpg").is_file(), "{said}");
}

/// With no ONNX Runtime to be had (here `GREYCARD_ORT_DYLIB` names a file
/// that is not there, which is decided the same way as a processor
/// without AVX2 or no library beside the executable), an export with
/// no learned mask runs and says nothing of it; an edit with a learned
/// mask goes without it, the shape named and the reason given, exit 2.
/// Nothing of the runtime is loaded on the way: the line comes from the
/// decision alone.
#[test]
fn without_onnx_runtime_an_export_runs_and_says_why() {
    let home = Scratch(Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!(
        "greycard-headless-no-runtime-{}",
        std::process::id()
    )));
    greycard_core::testing::remove_dir_retry(&home.0);
    std::fs::create_dir_all(&home.0).unwrap();
    let nowhere = home.0.join("nowhere").join("libonnxruntime.so");
    let env = [("GREYCARD_ORT_DYLIB", nowhere.as_os_str())];
    let source = home.0.join("frame.dng");
    dng(&source, 240, 160);
    let out = home.0.join("out.jpg");
    let ran = export_with(
        &home.0,
        &[
            source.as_os_str(),
            "--no-sidecars".as_ref(),
            "--long-edge".as_ref(),
            "120".as_ref(),
            out.as_os_str(),
        ],
        &env,
    );
    let said = String::from_utf8_lossy(&ran.stderr);
    assert!(ran.status.success(), "{said}");
    let line = format!(
        "the AI features are off: GREYCARD_ORT_DYLIB names {}, which is not there",
        nowhere.display()
    );
    assert!(!said.contains(&line), "{said}");
    assert!(said.contains("exported"), "{said}");
    assert!(out.is_file());

    let masked = home.0.join("masked.dng");
    std::fs::copy(&source, &masked).unwrap();
    let mut sidecar = greycard_edit::Sidecar::default();
    {
        let mut e = sidecar.current().clone();
        {
            e.adjustments.push(greycard_edit::Adjustment {
                name: "Sky".into(),
                mask: greycard_edit::mask::Mask {
                    components: vec![greycard_edit::mask::Component {
                        shape: greycard_edit::mask::Shape::Subject { fine: false },
                        ..Default::default()
                    }],
                    invert: false,
                    ..Default::default()
                },
                ..Default::default()
            })
        }
        sidecar.record(e);
    }
    sidecar
        .save_unchecked(&masked, greycard_edit::Placement::Beside)
        .unwrap();
    let without = home.0.join("without.jpg");
    let ran = export_with(&home.0, &[masked.as_os_str(), without.as_os_str()], &env);
    let said = String::from_utf8_lossy(&ran.stderr);
    assert_eq!(ran.status.code(), Some(2), "{said}");
    assert!(
        said.contains(&format!("Sky's Subject shape: {line}")),
        "{said}"
    );
    assert!(without.is_file());

    // `ort`'s own variable is anybody's and not read: naming nothing
    // with it, the Subject mask goes without for the reason it would
    // anyway (no model in the run's cache, or no library beside the
    // test's binary), and no line names the variable.
    let foreign = [("ORT_DYLIB_PATH", nowhere.as_os_str())];
    let ran = export_with(
        &home.0,
        &[masked.as_os_str(), home.0.join("again.jpg").as_os_str()],
        &foreign,
    );
    let said = String::from_utf8_lossy(&ran.stderr);
    assert_eq!(ran.status.code(), Some(2), "{said}");
    assert!(said.contains("Sky's Subject shape"), "{said}");
    assert!(!said.contains("ORT_DYLIB_PATH"), "{said}");
}

#[test]
fn an_export_preset_with_a_border_writes_a_file_larger_by_the_band() {
    let home = Scratch(
        Path::new(env!("CARGO_TARGET_TMPDIR"))
            .join(format!("greycard-headless-border-{}", std::process::id())),
    );
    greycard_core::testing::remove_dir_retry(&home.0);
    std::fs::create_dir_all(home.0.join("config").join("greycard")).unwrap();
    let source = home.0.join("frame.dng");
    dng(&source, 240, 160);
    // A preset at 120 px on the long edge with a black border a tenth
    // of it: 12 px each side, the file 144 by 104.
    let settings = r#"{
        "export_presets": [{
            "name": "Framed",
            "export_format": "JPEG",
            "export_quality": 95,
            "export_size": "Custom",
            "export_custom": "120",
            "export_border": true,
            "export_border_width": 10,
            "export_border_color": "Black"
        }]
    }"#;
    std::fs::write(
        home.0.join("config").join("greycard").join("settings.json"),
        settings,
    )
    .unwrap();
    let out = home.0.join("framed.jpg");
    let ran = export(
        &home.0,
        &[
            source.as_os_str(),
            "--no-sidecars".as_ref(),
            "--export-preset".as_ref(),
            "Framed".as_ref(),
            out.as_os_str(),
        ],
    );
    let said = String::from_utf8_lossy(&ran.stderr);
    assert!(ran.status.success(), "{said}");
    let picture = image::open(&out).unwrap().into_rgb8();
    assert_eq!(picture.dimensions(), (144, 104));
    // The band is black at the corners and the middle of each edge,
    // and the picture's lit right side is inside it.
    for (x, y) in [
        (0, 0),
        (143, 0),
        (0, 103),
        (143, 103),
        (72, 2),
        (72, 101),
        (2, 52),
        (141, 52),
    ] {
        let p = picture.get_pixel(x, y).0;
        assert!(p.iter().all(|c| *c < 12), "({x}, {y}) is {p:?}");
    }
    let lit = picture.get_pixel(12 + 110, 52).0;
    assert!(lit.iter().any(|c| *c > 60), "{lit:?}");
}

/// A WebP's canvas, from its VP8X chunk: an export with a profile or
/// metadata has one.
fn webp_canvas(bytes: &[u8]) -> (u32, u32) {
    assert!(bytes.starts_with(b"RIFF") && &bytes[8..12] == b"WEBP");
    assert_eq!(&bytes[12..16], b"VP8X");
    let side = |at: usize| u32::from_le_bytes([bytes[at], bytes[at + 1], bytes[at + 2], 0]) + 1;
    (side(24), side(27))
}

#[test]
fn a_webp_is_written_by_its_extension_and_by_a_preset() {
    let home = Scratch(
        Path::new(env!("CARGO_TARGET_TMPDIR"))
            .join(format!("greycard-headless-webp-{}", std::process::id())),
    );
    greycard_core::testing::remove_dir_retry(&home.0);
    std::fs::create_dir_all(home.0.join("config").join("greycard")).unwrap();
    let source = home.0.join("frame.dng");
    dng(&source, 240, 160);
    let out = home.0.join("out.webp");
    let ran = export(
        &home.0,
        &[
            source.as_os_str(),
            "--no-sidecars".as_ref(),
            "--long-edge".as_ref(),
            "120".as_ref(),
            out.as_os_str(),
        ],
    );
    let said = String::from_utf8_lossy(&ran.stderr);
    assert!(ran.status.success(), "{said}");
    assert_eq!(webp_canvas(&std::fs::read(&out).unwrap()), (120, 80));
    // Into a folder, a preset's format names the file.
    let settings = r#"{
        "export_presets": [{
            "name": "Lossless",
            "export_format": "WebP",
            "export_size": "Custom",
            "export_custom": "96"
        }]
    }"#;
    std::fs::write(
        home.0.join("config").join("greycard").join("settings.json"),
        settings,
    )
    .unwrap();
    let set = home.0.join("set");
    std::fs::create_dir_all(&set).unwrap();
    let ran = export(
        &home.0,
        &[
            source.as_os_str(),
            "--no-sidecars".as_ref(),
            "--export-preset".as_ref(),
            "Lossless".as_ref(),
            set.as_os_str(),
        ],
    );
    let said = String::from_utf8_lossy(&ran.stderr);
    assert!(ran.status.success(), "{said}");
    let file = set.join("frame.webp");
    assert_eq!(webp_canvas(&std::fs::read(&file).unwrap()), (96, 64));
}

/// A picture with 8 bits a sample is on the 8-bit grid already: with
/// nothing done to it, an 8-bit export of it is the file it came from,
/// to the byte, never dithered (§50). A 16-bit one may be smooth
/// between those levels, and its 8-bit export is dithered: a ramp
/// across comes out with rows that differ.
#[test]
fn an_8_bit_picture_exports_as_itself_and_a_16_bit_one_is_dithered() {
    let home = Scratch(
        Path::new(env!("CARGO_TARGET_TMPDIR"))
            .join(format!("greycard-headless-bits-{}", std::process::id())),
    );
    greycard_core::testing::remove_dir_retry(&home.0);
    std::fs::create_dir_all(&home.0).unwrap();
    let (w, h) = (96u32, 64u32);
    let graphic = image::RgbImage::from_fn(w, h, |x, y| {
        let v = (x * 255 / (w - 1)) as u8;
        match y / 16 {
            0 => image::Rgb([v, v, v]),
            1 => image::Rgb([v, 40, 255 - v]),
            2 => image::Rgb([200, v / 2, 30]),
            _ => image::Rgb([(x * 7 % 256) as u8, (y * 11 % 256) as u8, 128]),
        }
    });
    let source = home.0.join("graphic.png");
    graphic.save(&source).unwrap();
    let out = home.0.join("out.png");
    let ran = export(
        &home.0,
        &[
            source.as_os_str(),
            "--no-sidecars".as_ref(),
            out.as_os_str(),
        ],
    );
    assert!(
        ran.status.success(),
        "{}",
        String::from_utf8_lossy(&ran.stderr)
    );
    let back = image::open(&out).unwrap().to_rgb8();
    assert!(back == graphic, "the 8-bit picture came out as it went in");

    // A slow ramp of a few levels in 16 bits.
    let (w, h) = (512u32, 16u32);
    let smooth = image::ImageBuffer::<image::Rgb<u16>, _>::from_fn(w, h, |x, _| {
        let v = (20.0 + 6.0 * x as f32 / (w - 1) as f32) * 257.0;
        image::Rgb([v as u16; 3])
    });
    let source = home.0.join("smooth.tif");
    smooth.save(&source).unwrap();
    let out = home.0.join("smooth.png");
    let ran = export(
        &home.0,
        &[
            source.as_os_str(),
            "--no-sidecars".as_ref(),
            out.as_os_str(),
        ],
    );
    assert!(
        ran.status.success(),
        "{}",
        String::from_utf8_lossy(&ran.stderr)
    );
    let back = image::open(&out).unwrap().to_rgb8();
    let row = |y: u32| (0..w).map(|x| back.get_pixel(x, y)[1]).collect::<Vec<_>>();
    assert!(
        (1..h).any(|y| row(y) != row(0)),
        "the 16-bit ramp is dithered"
    );
}

/// The default preset in the settings file is what `greycard export`
/// gives a raw with no edit, and nothing to `greycard develop`, whose
/// file is the same to the pixel with it and without.
#[test]
fn a_default_preset_is_an_export_s_start_and_no_develop_s() {
    use greycard_edit::{DisplayCurve, Edit, Preset, Section, preset::Store};
    let home = Scratch(
        Path::new(env!("CARGO_TARGET_TMPDIR"))
            .join(format!("greycard-default-preset-{}", std::process::id())),
    );
    greycard_core::testing::remove_dir_retry(&home.0);
    let config = home.0.join("config/greycard");
    std::fs::create_dir_all(&config).unwrap();
    let source = home.0.join("frame.dng");
    dng(&source, 96, 64);
    let look = Edit {
        display_curve: DisplayCurve::Agx,
        ..Edit::default()
    };
    Store::at(config.join("presets"))
        .save(&Preset::from_edit("Soft", &look, &[Section::DisplayCurve]))
        .unwrap();
    let exported = |name: &str| {
        let out = home.0.join(name);
        let ran = export(
            &home.0,
            &[
                source.as_os_str(),
                "--no-sidecars".as_ref(),
                out.as_os_str(),
            ],
        );
        let said = String::from_utf8_lossy(&ran.stderr).into_owned();
        assert!(ran.status.success(), "{said}");
        image::open(&out).unwrap().to_rgb8()
    };
    let developed = |name: &str| {
        let out = home.0.join(name);
        let ran = Command::new(env!("CARGO_BIN_EXE_greycard"))
            .arg("develop")
            .arg(&source)
            .arg("--preview")
            .arg(&out)
            .env_remove("DISPLAY")
            .env_remove("WAYLAND_DISPLAY")
            .env("XDG_CONFIG_HOME", home.0.join("config"))
            .env("XDG_DATA_HOME", home.0.join("data"))
            .env("XDG_CACHE_HOME", home.0.join("cache"))
            .env("XDG_STATE_HOME", home.0.join("state"))
            .output()
            .expect("greycard runs");
        let said = String::from_utf8_lossy(&ran.stderr).into_owned();
        assert!(ran.status.success(), "{said}");
        image::open(&out).unwrap().to_rgb8()
    };
    let plain = (exported("plain.png"), developed("plain-develop.png"));
    std::fs::write(
        config.join("settings.json"),
        r#"{"default_preset": "soft.gcp"}"#,
    )
    .unwrap();
    assert!(exported("soft.png") != plain.0, "the export takes it");
    assert!(
        developed("soft-develop.png") == plain.1,
        "the develop does not"
    );
}

/// A shoot of one raw for `greycard export` into its own folder, and the
/// presets a run may name.
fn own_folder(name: &str) -> (Scratch, PathBuf) {
    let home = Scratch(
        Path::new(env!("CARGO_TARGET_TMPDIR"))
            .join(format!("greycard-cli-{name}-{}", std::process::id())),
    );
    greycard_core::testing::remove_dir_retry(&home.0);
    std::fs::create_dir_all(home.0.join("config").join("greycard")).unwrap();
    std::fs::write(
        home.0.join("config").join("greycard").join("settings.json"),
        r#"{"export_presets": [
            {"name": "JPEG", "export_format": "JPEG"},
            {"name": "WebP", "export_format": "WebP"},
            {"name": "PNG", "export_format": "PNG"},
            {"name": "Bare", "export_format": "JPEG", "export_metadata": "None"}
        ]}"#,
    )
    .unwrap();
    let shoot = home.0.join("shoot");
    std::fs::create_dir(&shoot).unwrap();
    dng(&shoot.join("IMG_1.dng"), 48, 32);
    (home, shoot)
}

/// `raw` exported to `target` under `preset` and `policy`, none for the
/// settings' own, which must go well.
fn export_to(home: &Scratch, raw: &Path, target: &Path, preset: &str, policy: Option<&str>) {
    let mut args: Vec<&std::ffi::OsStr> = vec!["--export-preset".as_ref(), preset.as_ref()];
    if let Some(policy) = policy {
        args.extend::<[&std::ffi::OsStr; 2]>(["--on-exists".as_ref(), policy.as_ref()]);
    }
    args.extend([raw.as_os_str(), target.as_os_str()]);
    let ran = export(&home.0, &args);
    let said = String::from_utf8_lossy(&ran.stderr);
    assert!(ran.status.success(), "{said}");
}

/// The pictures of `shoot`, by name.
fn pictures(shoot: &Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(shoot)
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .filter(|n| !n.ends_with(".dng") && !n.ends_with(".gcd") && !n.starts_with('.'))
        .collect();
    names.sort();
    names
}

const POLICIES: [Option<&str>; 5] = [
    None,
    Some("increment"),
    Some("overwrite"),
    Some("overwrite-if-changed"),
    Some("skip"),
];

/// Into the frame's own folder, over what is there: the camera's JPEG of
/// the name stays, and the export goes beside it, and over itself the
/// next time, in each format and under Metadata None.
#[test]
fn into_the_raw_s_own_folder_the_camera_s_jpeg_stays_and_ours_is_written_over() {
    let (home, shoot) = own_folder("export-own");
    let raw = shoot.join("IMG_1.dng");
    let camera = greycard_core::testing::exports::plain_jpeg();
    std::fs::write(shoot.join("IMG_1.JPG"), &camera).unwrap();
    for preset in ["JPEG", "JPEG", "WebP", "WebP", "Bare", "Bare"] {
        export_to(&home, &raw, &shoot, preset, Some("overwrite"));
    }
    assert_eq!(
        pictures(&shoot),
        [
            "IMG_1-1.jpg",
            "IMG_1.JPG",
            "IMG_1.greycard.jpg",
            "IMG_1.webp"
        ]
    );
    assert_eq!(std::fs::read(shoot.join("IMG_1.JPG")).unwrap(), camera);
}

/// An export another program saved over, its mark kept, and a camera's
/// JPEG stay under every policy, the folder named or the very file.
#[test]
fn in_the_raw_s_own_folder_only_an_untouched_export_is_written_over() {
    let (home, shoot) = own_folder("export-retouched");
    let (raw, out) = (shoot.join("IMG_1.dng"), shoot.join("IMG_1.jpg"));
    export_to(&home, &raw, &shoot, "JPEG", None);
    let mut retouched = std::fs::read(&out).unwrap();
    assert!(greycard_edit_io::ours::marked(&out));
    *retouched.last_mut().unwrap() ^= 1;
    for there in [retouched, greycard_core::testing::exports::plain_jpeg()] {
        for policy in POLICIES {
            for target in [&shoot, &out] {
                std::fs::write(&out, &there).unwrap();
                export_to(&home, &raw, target, "JPEG", policy);
                let kept = std::fs::read(&out).unwrap() == there;
                assert!(kept, "{policy:?} to {}", target.display());
            }
        }
    }
}

/// Two raws whose names meet at a number, the first beside its camera's
/// JPEG: each has an export of its own under every policy.
#[test]
fn a_raw_s_numbered_export_never_takes_another_raw_s_name() {
    for policy in POLICIES {
        let (home, shoot) = own_folder("export-shared");
        std::fs::write(shoot.join("IMG_1.JPG"), b"camera").unwrap();
        dng(&shoot.join("IMG_1-1.dng"), 64, 32);
        for raw in ["IMG_1.dng", "IMG_1-1.dng"] {
            export_to(&home, &shoot.join(raw), &shoot, "JPEG", policy);
        }
        assert_eq!(
            pictures(&shoot),
            ["IMG_1-1.jpg", "IMG_1-2.jpg", "IMG_1.JPG"],
            "{policy:?}"
        );
        let made = |n: &str| greycard_edit_io::ours::made_from_on_disk(&shoot.join(n));
        assert_eq!(made("IMG_1-1.jpg").as_deref(), Some("IMG_1-1.dng"));
        assert_eq!(made("IMG_1-2.jpg").as_deref(), Some("IMG_1.dng"));
    }
}

/// A photo nobody edited, a JPEG and then a PNG of it, three times over:
/// one of each, under every policy but Increment.
#[test]
fn an_unedited_photo_exported_two_ways_keeps_one_file_of_each() {
    for policy in ["overwrite", "overwrite-if-changed", "skip"] {
        let (home, shoot) = own_folder("export-two-ways");
        for _ in 0..3 {
            for preset in ["JPEG", "PNG"] {
                export_to(
                    &home,
                    &shoot.join("IMG_1.dng"),
                    &shoot,
                    preset,
                    Some(policy),
                );
            }
        }
        assert_eq!(pictures(&shoot), ["IMG_1.jpg", "IMG_1.png"], "{policy}");
    }
}

/// Run inside the shoot, on a bare file name and into `.`, the names are
/// as for a full path: off the camera's JPEG, and `.greycard` under
/// Metadata None.
#[test]
fn a_bare_name_into_the_folder_we_are_in_is_named_as_a_full_path_is() {
    for target in [".", "./"] {
        let (home, shoot) = own_folder("export-relative");
        std::fs::write(shoot.join("IMG_1.JPG"), b"camera").unwrap();
        for preset in ["JPEG", "JPEG", "Bare", "Bare"] {
            let args = [
                "--on-exists",
                "overwrite",
                "--export-preset",
                preset,
                "IMG_1.dng",
                target,
            ];
            let ran = export_in(&shoot, &home.0, &args.map(AsRef::as_ref), &[]);
            assert!(
                ran.status.success(),
                "{}",
                String::from_utf8_lossy(&ran.stderr)
            );
        }
        assert_eq!(
            pictures(&shoot),
            ["IMG_1-1.jpg", "IMG_1.JPG", "IMG_1.greycard.jpg"],
            "{target}"
        );
    }
}

/// `greycard presets --apply` gives a film preset with no format the one
/// each raw's size picks, recorded in its sidecar, and leaves a raw that
/// has a film already at its own format.
#[test]
fn a_film_preset_applied_takes_the_format_each_raw_s_size_picks() {
    use greycard_edit::{Edit, FilmFormat, Preset, Section, Sidecar, preset::Store};
    let (home, shoot) = own_folder("film-format");
    let small = shoot.join("IMG_1.dng");
    let large = shoot.join("pano.dng");
    dng(&large, 21_016, 8);
    let mut film = Edit::default();
    film.film.enabled = true;
    film.film.negative = "kodak_gold_200".into();
    film.film.paper = "kodak_portra_endura".into();
    film.film.base = Some(-0.28);
    let store = home.0.join("presets");
    Store::at(store.clone())
        .save(&Preset::from_edit("Gold", &film, &[Section::Film]))
        .unwrap();
    let applied = || {
        let ran = Command::new(env!("CARGO_BIN_EXE_greycard"))
            .args(["presets", "--apply", "Gold", "--dir"])
            .arg(&store)
            .args([&small, &large])
            .env_remove("DISPLAY")
            .env_remove("WAYLAND_DISPLAY")
            .env("XDG_CONFIG_HOME", home.0.join("config"))
            .env("XDG_DATA_HOME", home.0.join("data"))
            .env("XDG_CACHE_HOME", home.0.join("cache"))
            .env("XDG_STATE_HOME", home.0.join("state"))
            .output()
            .expect("greycard runs");
        let said = String::from_utf8_lossy(&ran.stderr).into_owned();
        assert!(ran.status.success(), "{said}");
        String::from_utf8_lossy(&ran.stdout).into_owned()
    };
    let format = |raw: &Path| {
        let sidecar = Sidecar::load_as_file(raw).unwrap().unwrap();
        assert!(sidecar.current().film.enabled);
        sidecar.current().film.format
    };
    applied();
    assert_eq!(format(&small), FilmFormat::Mm35);
    assert_eq!(format(&large), FilmFormat::SixNine);
    // Again: nothing to change.
    let said = applied();
    assert_eq!(said.matches("unchanged").count(), 2, "{said}");
    // 35 mm chosen on the large one, and another film: the preset's film
    // goes on, and the format stays.
    let mut sidecar = Sidecar::load_as_file(&large).unwrap().unwrap();
    let mut own = sidecar.current().clone();
    own.film.negative = "kodak_portra_400".into();
    own.film.format = FilmFormat::Mm35;
    assert!(sidecar.record(own));
    sidecar.save(&large).unwrap();
    applied();
    let sidecar = Sidecar::load_as_file(&large).unwrap().unwrap();
    assert_eq!(sidecar.current().film.negative, "kodak_gold_200");
    assert_eq!(format(&large), FilmFormat::Mm35);
}

/// Into a folder that may not be written to: exit 1 with the reason on
/// stderr, the file there as it was, and nothing new beside it.
#[cfg(unix)]
#[test]
fn an_export_into_a_folder_it_may_not_write_to_says_so_and_leaves_it_alone() {
    use std::os::unix::fs::PermissionsExt;
    let (home, shoot) = own_folder("export-shut");
    let shut = home.0.join("shut");
    std::fs::create_dir(&shut).unwrap();
    let older = greycard_core::testing::exports::plain_jpeg();
    std::fs::write(shut.join("IMG_1.jpg"), &older).unwrap();
    let mode = |m| {
        std::fs::set_permissions(&shut, std::fs::Permissions::from_mode(m)).unwrap();
    };
    mode(0o555);
    let refuses = std::fs::write(shut.join("probe"), "").is_err();
    let ran = export(
        &home.0,
        &[
            "--export-preset".as_ref(),
            "JPEG".as_ref(),
            "--on-exists".as_ref(),
            "overwrite".as_ref(),
            shoot.join("IMG_1.dng").as_os_str(),
            shut.as_os_str(),
        ],
    );
    mode(0o755);
    // Run as root, the mode stops nothing, and there is nothing to test.
    if !refuses {
        return;
    }
    let said = String::from_utf8_lossy(&ran.stderr);
    assert_eq!(ran.status.code(), Some(1), "{said}");
    assert!(said.contains("Permission denied"), "{said}");
    assert!(std::fs::read(shut.join("IMG_1.jpg")).unwrap() == older);
    let there: Vec<_> = std::fs::read_dir(&shut)
        .unwrap()
        .map(|e| e.unwrap().file_name())
        .collect();
    assert_eq!(there, ["IMG_1.jpg"]);
}
