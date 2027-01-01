use super::*;

/// A profile as RawTherapee 5.10 writes one, cut to what the tests
/// read, with most tools present and switched off as they are in a
/// real one.
const SAMPLE: &str = "\
[Version]
AppVersion=5.10
Version=351

[General]
Rank=3
ColorLabel=1
InTrash=false

[Exposure]
Auto=false
Clip=0.02
Compensation=0.5
Brightness=0
Contrast=12
Saturation=-20
Black=150
HighlightCompr=0
ShadowCompr=50
HistogramMatching=false
CurveMode=Standard
CurveMode2=Standard
Curve=0;
Curve2=0;

[HLRecovery]
Enabled=false
Method=Blend

[Local Contrast]
Enabled=true
Radius=80
Amount=0.2

[Wavelet]
Enabled=false

[White Balance]
Enabled=true
Setting=Custom
Temperature=5200
Green=1.04
Equal=1
TemperatureBias=0

[Crop]
Enabled=true
X=600
Y=400
W=4800
H=3200
FixedRatio=true
Ratio=3:2
Orientation=As Image
Guide=Frame

[Coarse Transformation]
Rotate=0
HorizontalFlip=false
VerticalFlip=false

[Common Properties for Transformations]
Method=log
AutoFill=true

[Rotation]
Degree=0

[Distortion]
Amount=0

[LensProfile]
LcMode=lfauto
LCPFile=
UseDistortion=true
UseVignette=true
UseCA=false

[Perspective]
Method=simple
Horizontal=0
Vertical=0

[CACorrection]
Red=0
Blue=0

[Vignetting Correction]
Amount=0
Radius=50
Strength=1

[Color Management]
InputProfile=(cameraICC)

[RAW Bayer]
Method=amaze
";

fn frame(w: u32, h: u32) -> Frame {
    Frame {
        size: Some((w, h)),
        turned: false,
    }
}

#[test]
fn a_key_file_reads_with_its_comments_and_quotes() {
    let p = parse(
        "\u{feff}# a comment\n; another\n stray=before any section\n\
         [General]\r\nRank = 2 \r\n\n[Exposure]\nCurve=1;0;0;1;1;\nnoequals\n\
         [LensProfile]\nLCPFile=\"C:\\\\lenses\\\\a\\sb.lcp\"\n\
         [General]\nRank=4\n",
    )
    .unwrap();
    // The second [General] joins the first, its Rank the last one.
    assert_eq!(
        p.sections().collect::<Vec<_>>(),
        ["General", "Exposure", "LensProfile"]
    );
    assert_eq!(p.get("General", "Rank"), Some("4"));
    assert_eq!(p.get("Exposure", "Curve"), Some("1;0;0;1;1;"));
    assert_eq!(p.get("LensProfile", "LCPFile"), Some(r"C:\lenses\a b.lcp"));
    assert_eq!(p.get("Exposure", "noequals"), None);
    assert_eq!(p.get("Missing", "Rank"), None);
    assert!(parse("no sections here\nRank=3").is_err());
    assert!(parse("").is_err());
}

#[test]
fn the_meta_comes_across_exactly() {
    let i = read(SAMPLE, frame(6000, 4000)).unwrap();
    assert_eq!(
        i.rated,
        Rated {
            rating: Some(3),
            label: Some(Label::Red),
            trash: Some(false),
        }
    );
    // RawTherapee's labels, 0 to 5.
    for (n, label) in Label::ALL.iter().enumerate() {
        let i = read(&format!("[General]\nColorLabel={n}\n"), Frame::default()).unwrap();
        assert_eq!(i.rated.label, Some(*label), "{n}");
    }
    // The trash is a reject; out of it clears a reject and leaves
    // a pick; out of range is named, not held.
    let i = read(
        "[General]\nInTrash=true\nRank=7\nColorLabel=9\n",
        Frame::default(),
    )
    .unwrap();
    assert_eq!(i.rated.trash, Some(true));
    assert_eq!(i.rated.rating, None);
    assert_eq!(i.rated.label, None);
    assert_eq!(i.skipped, ["General Rank 7", "General ColorLabel 9"]);
    let mut meta = Meta {
        rating: 5,
        flag: Flag::Pick,
        ..Meta::default()
    };
    assert!(i.rated.apply(&mut meta));
    assert_eq!(meta.flag, Flag::Reject);
    assert_eq!(meta.rating, 5, "a rank out of range leaves the stars");
    let out = Rated {
        trash: Some(false),
        ..Rated::default()
    };
    assert!(out.apply(&mut meta));
    assert_eq!(meta.flag, Flag::None);
    meta.flag = Flag::Pick;
    assert!(!out.apply(&mut meta));
    assert_eq!(meta.flag, Flag::Pick);
    // A profile with no [General] carries none.
    assert!(
        read("[Exposure]\nCompensation=1\n", Frame::default())
            .unwrap()
            .rated
            .is_empty()
    );
}

#[test]
fn the_sample_maps_and_names_what_it_cannot_carry() {
    let i = read(SAMPLE, frame(6000, 4000)).unwrap();
    let e = i.applied(&Edit::default());
    assert_eq!(e.light.exposure, 0.5);
    // 150 of 65535 is about 1.3% of mid grey to black.
    assert!(
        (e.light.tone.blacks + 0.0127).abs() < 1e-3,
        "{}",
        e.light.tone.blacks
    );
    assert!((e.color.saturation + 0.2).abs() < 1e-6);
    match e.white_balance {
        WhiteBalance::Custom { temperature, tint } => {
            // The daylight locus's white at 5200 K, and greener
            // there a magenta shift of it here.
            let (cct, duv) = rt_white(5200.0);
            assert_eq!(temperature, cct);
            assert!((temperature - 5200.0).abs() < 30.0, "{temperature}");
            let shift = tint - duv;
            assert!(shift < 0.0 && shift > -0.005, "{shift}");
        }
        _ => panic!("custom"),
    }
    assert!(e.lens.profile && e.lens.distortion && e.lens.vignetting);
    assert!(!e.lens.chromatic_aberration);
    let c = e.geometry.crop.expect("a crop");
    assert!((c.x - 0.1).abs() < 1e-6 && (c.y - 0.1).abs() < 1e-6);
    assert!((c.w - 0.8).abs() < 1e-6 && (c.h - 0.8).abs() < 1e-6);
    assert_eq!(e.geometry.aspect, Aspect::Ratio { w: 3.0, h: 2.0 });
    assert!(!e.geometry.portrait);
    // The base curve and everything not read stay as they were.
    assert_eq!(e.curves, greycard_edit::Curves::default());
    assert_eq!(e.light.tone.contrast, 1.0);
    assert_eq!(e.detail, greycard_edit::Detail::default());
    assert_eq!(
        i.skipped,
        ["Exposure Contrast", "Local Contrast"],
        "switched-off tools, plumbing and neutral sections are not named"
    );
    assert_eq!(i.exact, ["3 stars", "label red", "lens profile (lensfun)"]);
    assert_eq!(
        i.approximated,
        [
            "exposure +0.50 EV",
            "black point",
            "saturation",
            "white balance 5200 K, green 1.040",
            "crop"
        ]
    );
    assert_eq!(i.version_note(), None);
    assert_eq!(i.source(), "RawTherapee 5.10, profile version 351");
}

#[test]
fn the_report_says_each_kind_on_a_line() {
    let i = read(SAMPLE, frame(6000, 4000)).unwrap();
    assert_eq!(
        i.report(),
        [
            (
                "exact",
                "3 stars, label red, lens profile (lensfun)".to_string()
            ),
            (
                "approximate",
                "exposure +0.50 EV, black point, saturation, \
                 white balance 5200 K, green 1.040, crop"
                    .to_string()
            ),
            ("no place", "Exposure Contrast, Local Contrast".to_string()),
        ]
    );
    // A version this reader does not know is read, and said.
    let newer = SAMPLE.replace("Version=351", "Version=360");
    let i = read(&newer, frame(6000, 4000)).unwrap();
    assert_eq!(i.rated.rating, Some(3));
    assert_eq!(
        i.report()[0],
        (
            "version",
            "profile version 360 is newer than this reader knows (353); read as that".to_string()
        )
    );
    let i = read("[General]\nRank=1\n", Frame::default()).unwrap();
    assert_eq!(
        i.report(),
        [
            (
                "version",
                "no profile version; read as a current one".to_string()
            ),
            ("exact", "1 star".to_string()),
        ]
    );
    assert_eq!(i.source(), "RawTherapee");
    assert!(!i.has_edit());
}

#[test]
fn white_balance_as_shot_auto_and_off() {
    let wb = |body: &str| read(&format!("[White Balance]\n{body}"), Frame::default()).unwrap();
    let i = wb("Setting=Camera\nTemperature=6504\nGreen=1\n");
    assert_eq!(i.preset.sections, [Section::WhiteBalance]);
    assert_eq!(i.preset.edit.white_balance, WhiteBalance::AsShot);
    assert_eq!(i.exact, ["white balance as shot"]);
    let i = wb("Setting=autold\nTemperature=5000\n");
    assert!(i.preset.is_empty());
    assert_eq!(i.skipped, ["White Balance autold"]);
    let i = wb("Enabled=false\nSetting=Custom\nTemperature=5000\nEqual=1.2\n");
    assert!(i.preset.is_empty());
    assert_eq!(
        i.skipped,
        ["White Balance (switched off)", "White Balance Equal"]
    );
    // A named one is a kelvin there, and a green below one a
    // green white point, positive Duv.
    let i = wb("Setting=Daylight\nTemperature=1000\nGreen=0.9\n");
    match i.preset.edit.white_balance {
        WhiteBalance::Custom { temperature, tint } => {
            assert_eq!(temperature, 2000.0, "held to the slider's range");
            assert!((tint - 0.05 * (1.0 / 0.9 - 1.0)).abs() < 1e-9, "{tint}");
        }
        _ => panic!("custom"),
    }
}

#[test]
fn the_turns_and_mirrors_land_the_way_up_rawtherapee_shows() {
    let g = |body: &str| {
        read(
            &format!("[Coarse Transformation]\n{body}"),
            Frame::default(),
        )
        .unwrap()
        .geometry
        .expect("a geometry")
    };
    // Clockwise there, counter-clockwise turns here.
    assert_eq!(g("Rotate=90\n").turns, 3);
    assert_eq!(g("Rotate=270\n").turns, 1);
    assert!(!g("Rotate=90\n").flip);
    // A mirror alone is the source mirrored.
    let h = g("HorizontalFlip=true\n");
    assert_eq!((h.turns, h.flip), (0, true));
    let v = g("VerticalFlip=true\n");
    assert_eq!((v.turns, v.flip), (2, true));
    // Turned clockwise and then mirrored left to right: a point
    // at the source's top left lands where RawTherapee puts it.
    // Turned clockwise a quarter, the top left goes to the top
    // right; mirrored, back to the top left: the transpose.
    let t = g("Rotate=90\nHorizontalFlip=true\n");
    let (w, h) = (300.0, 200.0);
    let at = |px: (f32, f32)| t.to_source(px, w, h);
    let (sx, sy) = at((0.5, 0.5));
    assert!(sx < 1.0 && sy < 1.0, "({sx}, {sy})");
    // The plane's bottom left is the source's top right.
    let (sx, sy) = at((0.5, 299.5));
    assert!((sx - 299.5).abs() < 1.0 && sy < 1.0, "({sx}, {sy})");
    // Both mirrors are a half turn.
    let both = g("HorizontalFlip=true\nVerticalFlip=true\n");
    assert_eq!((both.turns, both.flip), (2, false));
    let i = read(
        "[Coarse Transformation]\nRotate=90\nHorizontalFlip=true\n[Rotation]\nDegree=-1.5\n",
        Frame::default(),
    )
    .unwrap();
    assert_eq!(i.geometry.as_ref().unwrap().angle, -1.5);
    assert_eq!(
        i.exact,
        [
            "turned 90° clockwise",
            "mirrored left to right",
            "straightened -1.50°"
        ]
    );
}

#[test]
fn the_crop_is_held_on_the_plane_and_zoomed_under_an_angle() {
    let body = "[Crop]\nEnabled=true\nX=0\nY=0\nW=6000\nH=4000\nFixedRatio=false\n";
    let i = read(body, frame(6000, 4000)).unwrap();
    let c = i.geometry.unwrap().crop.unwrap();
    assert_eq!((c.x, c.y, c.w, c.h), (0.0, 0.0, 1.0, 1.0));
    // RawTherapee's decode is a few pixels larger than this one's:
    // held to the plane.
    let body2 = "[Crop]\nEnabled=true\nX=10\nY=10\nW=6040\nH=4030\n";
    let c = read(body2, frame(6000, 4000))
        .unwrap()
        .geometry
        .unwrap()
        .crop
        .unwrap();
    assert!(c.x + c.w <= 1.0 + 1e-6 && c.y + c.h <= 1.0 + 1e-6, "{c:?}");
    // Turned a quarter, the plane is the frame on end.
    let turned = format!("{body}[Coarse Transformation]\nRotate=90\n")
        .replace("W=6000\nH=4000", "W=4000\nH=6000");
    let g = read(&turned, frame(6000, 4000)).unwrap().geometry.unwrap();
    assert_eq!(g.crop.unwrap().w, 1.0);
    assert!(g.portrait);
    // Under an angle the whole frame is RawTherapee's fill: the
    // largest of its shape inside the frame turned, which fits.
    let angled = format!("{body}[Rotation]\nDegree=5\n");
    let g = read(&angled, frame(6000, 4000)).unwrap().geometry.unwrap();
    let c = g.crop.unwrap();
    assert!(c.w < 1.0 && (c.x + c.w / 2.0 - 0.5).abs() < 1e-6, "{c:?}");
    assert!(g.fits(&c, 6000.0, 4000.0), "{c:?}");
    let fit = g.largest_fit((0.5, 0.5), 1.5, 6000.0, 4000.0);
    assert!((fit.w - c.w).abs() < 1e-3, "{fit:?} {c:?}");
    // Without AutoFill nothing is zoomed.
    let unfilled = format!("{angled}[Common Properties for Transformations]\nAutoFill=false\n");
    let c = read(&unfilled, frame(6000, 4000))
        .unwrap()
        .geometry
        .unwrap()
        .crop
        .unwrap();
    assert_eq!(c.w, 1.0);
    // A ratio with words after it, and the image's own.
    assert_eq!(
        ratio("1.414 - DIN EN ISO 216"),
        Aspect::Ratio { w: 1.414, h: 1.0 }
    );
    assert_eq!(ratio("As Image"), Aspect::Original);
    assert_eq!(ratio("Current"), Aspect::Free);
}

#[test]
fn the_geometry_waits_on_the_frame() {
    let body = "[Crop]\nEnabled=true\nX=0\nY=0\nW=600\nH=400\n[Rotation]\nDegree=2\n";
    // No size: the crop is named, the angle still comes.
    let i = read(body, Frame::default()).unwrap();
    assert_eq!(i.skipped, ["Crop (the frame's size is not known)"]);
    let g = i.geometry.unwrap();
    assert_eq!((g.angle, g.crop), (2.0, None));
    // A frame turned here: none of it.
    let i = read(
        body,
        Frame {
            size: Some((600, 400)),
            turned: true,
        },
    )
    .unwrap();
    assert_eq!(i.geometry, None);
    assert_eq!(
        i.skipped,
        [
            "Rotation (the frame is turned here)",
            "Crop (the frame is turned here)"
        ]
    );
    // A crop switched off is no crop.
    let off = read(
        "[Crop]\nEnabled=false\nX=10\nY=10\nW=100\nH=100\n",
        frame(600, 400),
    )
    .unwrap();
    assert_eq!(off.geometry, None);
}

#[test]
fn the_lens_settings_land_where_this_engine_has_them() {
    let i = read(
        "[LensProfile]\nLcMode=lcp\nLCPFile=lens.lcp\nUseDistortion=false\nUseVignette=true\nUseCA=true\n\
         [Distortion]\nAmount=-0.1\n[CACorrection]\nRed=0.002\nBlue=-0.001\n\
         [Vignetting Correction]\nAmount=30\n",
        frame(6000, 4000),
    )
    .unwrap();
    let e = i.applied(&Edit::default());
    assert!(e.lens.profile && !e.lens.distortion && e.lens.vignetting);
    assert!(e.lens.chromatic_aberration);
    assert_eq!((e.lens.ca_red, e.lens.ca_blue), (0.002, -0.001));
    // Barrel there is barrel here, a fraction of it for the
    // longer unit radius.
    assert!(
        e.lens.manual < 0.0 && e.lens.manual > -0.1,
        "{}",
        e.lens.manual
    );
    assert_eq!(
        i.approximated,
        ["lens profile (lensfun for the LCP)", "manual distortion"]
    );
    assert_eq!(i.exact, ["chromatic aberration by hand"]);
    assert_eq!(i.skipped, ["Vignetting Correction"]);
    assert!(
        i.preset
            .parts
            .contains(&Part::LensManualChromaticAberration)
    );
    // No profile there leaves this engine's own lookup alone.
    let i = read("[LensProfile]\nLcMode=none\n", Frame::default()).unwrap();
    assert!(i.preset.is_empty());
    let i = read("[LensProfile]\nLcMode=later\n", Frame::default()).unwrap();
    assert_eq!(i.skipped, ["LensProfile LcMode later"]);
}

#[test]
fn a_lens_profile_carried_leaves_the_aberration_set_by_hand_alone() {
    // A frame with amounts of its own set by hand.
    let mut mine = Edit::default();
    mine.lens.ca_red = 0.003;
    mine.lens.ca_blue = -0.002;
    // The profile's lookup with its switch for the aberration, and
    // no amounts by hand (RawTherapee writes the section at zero).
    let profile = "[LensProfile]\nLcMode=lfauto\nUseDistortion=true\nUseVignette=true\n\
                   UseCA=true\n[CACorrection]\nRed=0\nBlue=0\n";
    let set = read(profile, frame(6000, 4000)).unwrap();
    assert!(set.preset.parts.contains(&Part::LensChromaticAberration));
    assert!(
        !set.preset
            .parts
            .contains(&Part::LensManualChromaticAberration)
    );
    let e = set.applied(&mine);
    assert!(e.lens.profile && e.lens.chromatic_aberration);
    assert_eq!((e.lens.ca_red, e.lens.ca_blue), (0.003, -0.002));
    assert!(!set.neutral.iter().any(|n| n.contains("aberration")));
    // Forced, the section at zero sets them back to zero, and the
    // report names it.
    let every = read_carrying(profile, frame(6000, 4000), Carry::Every).unwrap();
    let e = every.applied(&mine);
    assert_eq!((e.lens.ca_red, e.lens.ca_blue), (0.0, 0.0));
    assert!(
        every
            .neutral
            .iter()
            .any(|n| n == "no chromatic aberration by hand")
    );
    // Amounts in the profile come across over the frame's, said as
    // exact.
    let given = read(&profile.replace("Red=0", "Red=0.001"), frame(6000, 4000)).unwrap();
    assert_eq!(given.applied(&mine).lens.ca_red, 0.001);
    assert_eq!(given.applied(&mine).lens.ca_blue, 0.0);
    assert!(
        given
            .exact
            .iter()
            .any(|n| n == "chromatic aberration by hand")
    );
}

#[test]
fn the_distortion_fit_agrees_at_the_center_and_the_corner() {
    let (w, h) = (6000.0f64, 4000.0f64);
    let a = 0.2;
    let k = poly3_for(a, w, h);
    let c = w.min(h) / w.hypot(h);
    let rt = |r: f64| 1.0 - a + a * r;
    let here = |rho: f64| 1.0 - k + k * rho * rho;
    let corner = 1.0 / c;
    assert!(
        ((here(corner) / here(0.0)) - (rt(1.0) / rt(0.0))).abs() < 1e-9,
        "{k}"
    );
    assert_eq!(poly3_for(0.0, w, h), 0.0);
}

#[test]
fn a_tone_curve_is_named_not_carried() {
    assert!(is_linear_curve("0;"));
    assert!(is_linear_curve(""));
    assert!(is_linear_curve("1;0;0;0.5;0.5;1;1;"));
    assert!(!is_linear_curve("1;0;0;0.5;0.6;1;1;"));
    assert!(!is_linear_curve("2;0.25;0.5;0.75;10;0;0;0;"));
    let i = read(
        "[Exposure]\nCurve=1;0;0;0.4;0.5;1;1;\nCurve2=0;\nHistogramMatching=true\n",
        Frame::default(),
    )
    .unwrap();
    assert!(i.preset.is_empty());
    assert_eq!(i.skipped, ["Exposure Curve"]);
    // A lift is not this engine's black point.
    let i = read("[Exposure]\nBlack=-200\n", Frame::default()).unwrap();
    assert_eq!(i.skipped, ["Exposure Black (a lift)"]);
}

#[test]
fn sections_with_no_switch_are_named_when_they_say_something() {
    let i = read(
        "[Perspective]\nMethod=simple\nHorizontal=0\nVertical=12\n\
         [Some Later Tool]\nStrength=3\n[Color Management]\nInputProfile=x\n\
         [Retinex]\nEnabled=true\n[Wavelet]\nEnabled=false\n",
        Frame::default(),
    )
    .unwrap();
    assert_eq!(i.skipped, ["Perspective", "Some Later Tool", "Retinex"]);
}

/// A fresh folder a test can write into, its own by name and pid.
fn scratch(name: &str) -> greycard_core::testing::Scratch {
    greycard_core::testing::Scratch::new(&format!("edit-pp3-{name}"))
}

#[test]
fn an_import_is_the_meta_and_one_named_state_through_the_sidecar() {
    let dir = scratch("import");
    let raw = dir.join("IMG_0001.CR3");
    std::fs::write(&raw, b"").unwrap();
    let i = read(SAMPLE, frame(6000, 4000)).unwrap();
    let mut sidecar = Sidecar::default();
    assert!(!has_history(&sidecar));
    let landed = import_into(&mut sidecar, &i);
    assert_eq!(
        landed,
        Landed {
            meta: true,
            edit: true
        }
    );
    sidecar.save(&raw).unwrap();
    let back = Sidecar::load_as_file(&raw).unwrap().expect("a sidecar");
    assert_eq!(back.meta.rating, 3);
    assert_eq!(back.meta.label, Label::Red);
    assert_eq!(back.meta.flag, Flag::None);
    assert_eq!(back.history.len(), 1, "one state before the import's");
    assert_eq!(*back.history[0].edit(), Edit::default());
    assert_eq!(back.current_label(), Some("Imported from RawTherapee"));
    assert_eq!(back.current().light.exposure, 0.5);
    assert!(has_history(&back));
    // Again: nothing more to record, and the meta is as it was.
    let mut again = back.clone();
    assert_eq!(import_into(&mut again, &i), Landed::default());
    assert_eq!(again.history.len(), 1);
}

#[test]
fn a_crop_at_the_very_edge_is_held_to_it() {
    // Held to 0.98 of the way across, 1 - 0.98 is a hair under
    // the smallest crop in f32: no panic, and on the plane.
    for body in [
        "[Crop]\nEnabled=true\nX=590\nY=0\nW=100\nH=400\n",
        "[Crop]\nEnabled=true\nX=600\nY=400\nW=1\nH=1\n",
        "[Crop]\nEnabled=true\nX=-50\nY=-50\nW=5000\nH=5000\n",
    ] {
        let c = read(body, frame(600, 400))
            .unwrap()
            .geometry
            .unwrap()
            .crop
            .unwrap();
        assert!(c.x >= 0.0 && c.y >= 0.0, "{body}: {c:?}");
        assert!(
            c.x + c.w <= 1.0 + 1e-6 && c.y + c.h <= 1.0 + 1e-6,
            "{body}: {c:?}"
        );
        assert!(c.w > 0.0 && c.h > 0.0, "{body}: {c:?}");
    }
}

#[test]
fn a_number_that_is_not_finite_is_no_number() {
    for v in ["nan", "NaN", "inf", "-inf", "infinity"] {
        let i = read(
            &format!(
                "[Exposure]\nCompensation={v}\nBlack={v}\nSaturation={v}\n\
                 [Rotation]\nDegree={v}\n[Distortion]\nAmount={v}\n"
            ),
            Frame::default(),
        )
        .unwrap();
        assert!(i.preset.is_empty(), "{v}");
        assert_eq!(i.geometry, None, "{v}");
        // And what is carried writes a sidecar that reads back.
        let edit = i.applied(&Edit::default());
        assert_eq!(Edit::from_json(&edit.to_json()).unwrap(), edit);
    }
}

#[test]
fn the_image_s_own_ratio_keeps_a_tall_frame_tall() {
    // RawTherapee's default crop: the ratio fixed, as the image.
    let crop = |w: u32, h: u32| {
        format!(
            "[Crop]\nEnabled=true\nX=0\nY=0\nW={w}\nH={h}\n\
             FixedRatio=true\nRatio=As Image\nOrientation=As Image\n"
        )
    };
    let tall = read(&crop(4000, 6000), frame(4000, 6000))
        .unwrap()
        .geometry
        .unwrap();
    assert_eq!(tall.aspect, Aspect::Original);
    assert!(!tall.portrait, "a tall crop of a tall frame is not turned");
    let ratio = tall.aspect.ratio(4000.0, 6000.0, tall.portrait).unwrap();
    assert!((ratio - 4000.0 / 6000.0).abs() < 1e-6, "{ratio}");
    // A wide crop of the image's ratio on a tall frame is turned.
    let wide = read(&crop(4000, 2667), frame(4000, 6000))
        .unwrap()
        .geometry
        .unwrap();
    assert!(wide.portrait);
    // A named ratio's way up is the crop's own.
    let named = read(
        &crop(4000, 6000).replace("Ratio=As Image", "Ratio=2:3"),
        frame(4000, 6000),
    )
    .unwrap()
    .geometry
    .unwrap();
    assert_eq!(named.aspect, Aspect::Ratio { w: 2.0, h: 3.0 });
    assert!(named.portrait);
}

#[test]
fn the_scales_zoom_the_crop_and_a_stretch_is_named() {
    let common = "[Common Properties for Transformations]\nAutoFill=false\nScale=1.25\n\
                  Scale horizontally=1\nScale vertically=1\n";
    let whole = "[Crop]\nEnabled=true\nX=0\nY=0\nW=6000\nH=4000\n";
    let i = read(&format!("{common}{whole}"), frame(6000, 4000)).unwrap();
    let c = i.geometry.unwrap().crop.unwrap();
    assert!(
        (c.w - 0.8).abs() < 1e-6 && (c.x - 0.1).abs() < 1e-6,
        "{c:?}"
    );
    assert!(i.skipped.is_empty(), "{:?}", i.skipped);
    // With no crop to carry it, the zoom is named; a stretch is
    // named always.
    let i = read(
        &common.replace("Scale horizontally=1", "Scale horizontally=1.1"),
        frame(6000, 4000),
    )
    .unwrap();
    assert_eq!(
        i.skipped,
        [
            "Common Properties for Transformations Scale",
            "Common Properties for Transformations Scale horizontally"
        ]
    );
    // AutoFill on, the scales do nothing there.
    let i = read(
        &format!(
            "{}{whole}",
            common.replace("AutoFill=false", "AutoFill=true")
        ),
        frame(6000, 4000),
    )
    .unwrap();
    assert_eq!(i.geometry.unwrap().crop.unwrap().w, 1.0);
    assert!(i.skipped.is_empty());
}

#[test]
fn a_scale_of_nothing_is_held_to_the_slider_s_range() {
    for scale in ["1e-300", "1e-45", "1e-39", "0", "-2", "1e300"] {
        let body = format!(
            "[Common Properties for Transformations]\nAutoFill=false\nScale={scale}\n\
             Scale horizontally={scale}\nScale vertically=1\n\
             [Crop]\nEnabled=true\nX=300\nY=200\nW=1\nH=1\n"
        );
        let i = read(&body, frame(600, 400)).unwrap();
        let c = i.geometry.as_ref().unwrap().crop.unwrap();
        for v in [c.x, c.y, c.w, c.h] {
            assert!(v.is_finite() && (0.0..=1.0).contains(&v), "{scale}: {c:?}");
        }
        let edit = i.applied(&Edit::default());
        assert_eq!(
            Edit::from_json(&edit.to_json()).unwrap(),
            edit,
            "{scale}: the sidecar reads back"
        );
    }
}

#[test]
fn a_forced_geometry_keeps_what_a_profile_cannot_say() {
    let mut developed = Edit::default();
    developed.geometry.vertical = 6.0;
    developed.geometry.horizontal = -2.0;
    developed.geometry.stretch = 15.0;
    developed.geometry.shear = 3.0;
    developed.geometry.strength = 75.0;
    developed.geometry.crop = Some(Crop {
        x: 0.1,
        y: 0.1,
        w: 0.5,
        h: 0.5,
    });
    developed.geometry.aspect = Aspect::Ratio { w: 1.0, h: 1.0 };
    developed.geometry.past_edge = true;
    developed.geometry.fill_edge = true;
    let body = "[Coarse Transformation]\nRotate=0\n[Rotation]\nDegree=1\n\
                [Crop]\nEnabled=true\nX=0\nY=0\nW=300\nH=200\n";
    // The keystone has no counterpart in a profile: it stays.
    let i = read_carrying(body, frame(600, 400), Carry::Every).unwrap();
    assert!(!i.keeps_crop);
    let g = i.applied(&developed).geometry;
    assert_eq!((g.vertical, g.horizontal), (6.0, -2.0));
    assert_eq!((g.stretch, g.shear, g.strength), (15.0, 3.0, 75.0));
    assert_eq!(g.angle, 1.0);
    assert_ne!(g.crop, developed.geometry.crop, "the profile's crop placed");
    // With the frame's size unknown the profile's crop cannot be
    // placed, and the frame's own is kept rather than cleared.
    let i = read_carrying(body, Frame::default(), Carry::Every).unwrap();
    assert!(i.keeps_crop);
    assert_eq!(i.skipped, ["Crop (the frame's size is not known)"]);
    let g = i.applied(&developed).geometry;
    assert_eq!(g.crop, developed.geometry.crop);
    assert_eq!(g.aspect, developed.geometry.aspect);
    assert!(g.past_edge && g.fill_edge);
    assert_eq!((g.angle, g.vertical), (1.0, 6.0));
}

#[test]
fn rawtherapee_s_daylight_sits_above_the_black_body() {
    let (cct, duv) = rt_white(6504.0);
    assert!((cct - 6504.0).abs() < 15.0, "{cct}");
    assert!((0.0025..0.004).contains(&duv), "{duv}");
    let (cct, duv) = rt_white(5000.0);
    assert!((cct - 5000.0).abs() < 15.0, "{cct}");
    assert!((0.002..0.004).contains(&duv), "{duv}");
    // Up to 4000 K it is the black body's own.
    assert_eq!(rt_white(3200.0), (3200.0, 0.0));
}

#[test]
fn an_lcp_with_no_file_is_no_profile() {
    let i = read("[LensProfile]\nLcMode=lcp\nLCPFile=\n", Frame::default()).unwrap();
    assert!(i.preset.is_empty());
    assert!(i.skipped.is_empty() && i.approximated.is_empty());
}

#[test]
fn the_raw_s_own_sections_are_never_named() {
    let i = read(
        "[RAW]\nCA=true\n[RAW Bayer]\nMethod=amaze\n[RAW Preprocess WB]\nMode=1\n\
         [HLRecovery]\nEnabled=true\nMethod=Coloropp\n\
         [PostDemosaicSharpening]\nEnabled=true\nContrast=10\n\
         [Common Properties for Transformations]\nMethod=log\nAutoFill=true\n",
        Frame::default(),
    )
    .unwrap();
    assert!(i.skipped.is_empty(), "{:?}", i.skipped);
}

#[test]
fn forced_every_setting_a_read_section_speaks_to_comes_across() {
    let profile = "[Exposure]\nCompensation=0\nBlack=0\nSaturation=0\nContrast=0\n\
                   [Coarse Transformation]\nRotate=0\n[Rotation]\nDegree=0\n\
                   [Crop]\nEnabled=false\n[LensProfile]\nLcMode=none\n\
                   [Distortion]\nAmount=0\n[CACorrection]\nRed=0\nBlue=0\n";
    // Carrying what is set, a profile at its neutral carries nothing.
    let set = read(profile, frame(6000, 4000)).unwrap();
    assert!(!set.has_edit());
    assert!(set.neutral.is_empty());
    // Forced over a frame developed here, it takes it back.
    let mut developed = Edit::default();
    developed.light.exposure = 0.3;
    developed.light.tone.blacks = -0.1;
    developed.color.saturation = 0.4;
    developed.geometry.angle = 3.0;
    developed.lens.manual = -0.05;
    developed.lens.ca_red = 0.001;
    developed.light.tone.contrast = 1.3;
    let every = read_carrying(profile, frame(6000, 4000), Carry::Every).unwrap();
    let e = every.applied(&developed);
    assert_eq!(e.light.exposure, 0.0);
    assert_eq!(e.light.tone.blacks, 0.0);
    assert_eq!(e.color.saturation, 0.0);
    assert_eq!(e.geometry, greycard_edit::Geometry::default());
    assert!(!e.lens.profile);
    assert_eq!((e.lens.manual, e.lens.ca_red), (0.0, 0.0));
    // What it does not read is not touched.
    assert_eq!(e.light.tone.contrast, 1.3);
    assert_eq!(
        every.report(),
        [
            (
                "version",
                "no profile version; read as a current one".to_string()
            ),
            (
                "neutral",
                "exposure 0, no black point, saturation 0, no crop or turn, \
                 no lens profile, no manual distortion, no chromatic aberration by hand"
                    .to_string()
            ),
        ]
    );
}

/// A profile of the shape ART writes, composed for the tests: the
/// sections it kept from RawTherapee, its Exposure with a switch
/// and the highlight method in it (and a saturation of the old
/// kind, as a profile carried forward from RawTherapee's has), and
/// tools of its own. The cull as ART's default leaves it here: no
/// rank, and whatever label and trash mark were set.
const ART_SAMPLE: &str = "\
[Version]
AppVersion=1.25
Version=1048

[General]
ColorLabel=4
InTrash=false

[Exposure]
Enabled=true
HLRecovery=Blend
Compensation=0.7
Black=0.01
Saturation=25

[Saturation]
Enabled=true
Saturation=20
Vibrance=10

[ToneCurve]
Enabled=true
Contrast=15

[Local Contrast]
Enabled=true

[Smoothing]
Enabled=true

[ColorCorrection]
Enabled=false

[White Balance]
Enabled=true
Setting=CustomTemp
Temperature=5200
Green=1.04
Equal=1

[Crop]
Enabled=true
X=600
Y=400
W=4800
H=3200
FixedRatio=true
Ratio=3:2

[Coarse Transformation]
Rotate=0
HorizontalFlip=true
VerticalFlip=false

[Rotation]
Degree=1.5

[LensProfile]
LcMode=lfauto
UseDistortion=true
UseVignette=true
UseCA=false
";

fn art(text: &str, carry: Carry) -> Imported {
    read_as(text, frame(6000, 4000), carry, Dialect::Art).unwrap()
}

#[test]
fn a_profile_s_dialect_is_its_extension() {
    let of = |name: &str| Dialect::of_path(Path::new(name));
    assert_eq!(of("/s/IMG_0001.CR3.arp"), Some(Dialect::Art));
    assert_eq!(of("IMG_0001.ARP"), Some(Dialect::Art));
    assert_eq!(of("IMG_0001.pp3"), Some(Dialect::RawTherapee));
    assert_eq!(of("IMG_0001.xmp"), None);
    assert_eq!(of("arp"), None);
    assert_eq!(Dialect::BY_PRECEDENCE[0], Dialect::Art);
}

#[test]
fn art_s_shared_keys_map_as_rawtherapee_s_and_its_own_tools_are_named() {
    let i = art(ART_SAMPLE, Carry::Set);
    let rt = read(ART_SAMPLE, frame(6000, 4000)).unwrap();
    // The label set comes across; no rank, and the trash mark
    // unset clears nothing.
    assert_eq!(
        i.rated,
        Rated {
            rating: None,
            label: Some(Label::Blue),
            trash: None,
        }
    );
    let (e, by_rt) = (i.applied(&Edit::default()), rt.applied(&Edit::default()));
    assert_eq!(e.light.exposure, 0.7);
    // The keys the two share land alike.
    assert_eq!(e.white_balance, by_rt.white_balance);
    assert!(matches!(e.white_balance, WhiteBalance::Custom { .. }));
    assert_eq!(e.geometry, by_rt.geometry);
    assert_eq!(e.geometry.angle, 1.5);
    assert!(e.geometry.crop.is_some() && e.geometry.flip);
    assert_eq!(e.lens, by_rt.lens);
    assert!(e.lens.profile);
    // ART's black is not RawTherapee's, nor is a saturation under
    // its Exposure the one its Saturation tool sets: named, and
    // nothing set from them, where RawTherapee's rule reads both.
    assert!(
        by_rt.light.tone.blacks < 0.0,
        "RawTherapee's rule reads one"
    );
    assert!(by_rt.color.saturation > 0.0);
    assert_eq!(e.light.tone.blacks, 0.0);
    assert_eq!(e.color.saturation, 0.0);
    assert!(!i.preset.parts.contains(&Part::LightBlacks));
    assert!(!i.preset.parts.contains(&Part::ColorSaturation));
    assert_eq!(
        i.skipped,
        [
            "Exposure Black",
            "Exposure Saturation",
            "Saturation",
            "ToneCurve",
            "Local Contrast",
            "Smoothing"
        ]
    );
    assert_eq!(i.source(), "ART 1.25, profile version 1048");
    assert_eq!(i.version_note(), None);
    assert_eq!(i.preset.name, "ART");
    // Forced, still nothing of the saturation: ART's is elsewhere.
    let every = art(ART_SAMPLE, Carry::Every);
    assert!(!every.preset.parts.contains(&Part::ColorSaturation));
    assert!(!every.neutral.iter().any(|n| n.contains("saturation")));
    // A temperature set the RawTherapee way is read too.
    let custom = art(
        &ART_SAMPLE.replace("Setting=CustomTemp", "Setting=Custom"),
        Carry::Set,
    );
    assert_eq!(
        custom.applied(&Edit::default()).white_balance,
        e.white_balance
    );
}

#[test]
fn art_s_cull_never_clears_one_and_its_exif_lens_is_the_file_s_own() {
    // ART's default: the cull in its XMP, the profile's at nothing.
    let i = art("[General]\nColorLabel=0\nInTrash=false\n", Carry::Set);
    assert!(i.rated.is_empty(), "{:?}", i.rated);
    assert!(i.exact.is_empty());
    // RawTherapee's carries both, as it always has.
    let rt = read("[General]\nColorLabel=0\nInTrash=false\n", Frame::default()).unwrap();
    assert_eq!(
        (rt.rated.label, rt.rated.trash),
        (Some(Label::None), Some(false))
    );
    // A rank, a label and a trash mark set come across.
    let set = art(
        "[General]\nRank=4\nColorLabel=2\nInTrash=true\n",
        Carry::Set,
    );
    assert_eq!(
        set.rated,
        Rated {
            rating: Some(4),
            label: Some(Label::Yellow),
            trash: Some(true),
        }
    );
    // ART's `exif` is RawTherapee's `metadata`; to RawTherapee it
    // is no mode at all.
    let lens = "[LensProfile]\nLcMode=exif\nUseDistortion=true\nUseVignette=false\nUseCA=true\n";
    let i = art(lens, Carry::Set);
    let e = i.applied(&Edit::default());
    assert!(e.lens.profile && e.lens.distortion && !e.lens.vignetting);
    assert!(e.lens.chromatic_aberration);
    assert_eq!(
        i.approximated,
        ["lens profile (lensfun for the file's own)"]
    );
    assert!(i.skipped.is_empty());
    let rt = read(lens, Frame::default()).unwrap();
    assert_eq!(rt.skipped, ["LensProfile LcMode exif"]);
}

#[test]
fn art_s_switched_off_tools_and_multiplier_whites_are_not_read() {
    // A tool switched off is nothing set, and nothing said.
    let off = "[Exposure]\nEnabled=false\nCompensation=1.5\nBlack=0.2\n\
               [Distortion]\nEnabled=false\nAmount=0.1\n";
    let i = art(off, Carry::Set);
    assert!(!i.has_edit(), "{:?}", i.preset);
    assert!(i.skipped.is_empty(), "{:?}", i.skipped);
    // Forced, it is the neutral it means.
    let i = art(off, Carry::Every);
    let mut developed = Edit::default();
    developed.light.exposure = 0.4;
    developed.lens.manual = -0.05;
    let e = i.applied(&developed);
    assert_eq!((e.light.exposure, e.lens.manual), (0.0, 0.0));
    // A white kept as multipliers: the temperature beside it is not
    // the white, so it is named.
    for setting in ["CustomMult", "CustomMultLegacy"] {
        let i = art(
            &format!(
                "[White Balance]\nEnabled=true\nSetting={setting}\nTemperature=5000\n\
                 Green=1\nMultipliers=2.1;1;1.6\n"
            ),
            Carry::Set,
        );
        assert!(i.preset.is_empty(), "{setting}");
        assert_eq!(i.skipped, [format!("White Balance {setting}")]);
    }
    let i = art(
        "[White Balance]\nSetting=CustomTemp\nTemperature=3000\nGreen=1\n",
        Carry::Set,
    );
    assert_eq!(
        i.preset.edit.white_balance,
        WhiteBalance::Custom {
            temperature: 3000.0,
            tint: 0.0
        }
    );
    // A saturation under ART's Exposure is not one ART wrote.
    let i = art("[Exposure]\nSaturation=30\n", Carry::Set);
    assert!(i.preset.is_empty());
    assert_eq!(i.skipped, ["Exposure Saturation"]);
}

#[test]
fn art_s_versions_and_a_malformed_arp() {
    let older = art("[Version]\nVersion=351\n[General]\nRank=1\n", Carry::Set);
    assert_eq!(
        older.version_note().as_deref(),
        Some("profile version 351 is older than this reader knows (1000); read as that")
    );
    let newer = art("[Version]\nVersion=4000\n", Carry::Set);
    assert_eq!(newer.version_note(), None);
    assert_eq!(newer.source(), "ART, profile version 4000");
    // Refused as a malformed pp3 is.
    for text in ["", "not a profile\nRank=3"] {
        let e = read_as(text, Frame::default(), Carry::Set, Dialect::Art).unwrap_err();
        assert_eq!(
            e.to_string(),
            read(text, Frame::default()).unwrap_err().to_string()
        );
    }
}

#[test]
fn an_art_import_is_named_for_art() {
    let mut sidecar = Sidecar::default();
    let landed = import_into(&mut sidecar, &art(ART_SAMPLE, Carry::Set));
    assert!(landed.meta && landed.edit);
    assert_eq!(sidecar.current_label(), Some("Imported from ART"));
}
