use super::*;

/// A crop carried on the picture: neither drawn in nor let past.
const ON: Cropped = Cropped::Carried {
    drawn_in: false,
    past_edge: false,
};
use greycard_edit::Edit;
use greycard_edit::geometry::Handle;

use crate::lightroom::transform::product;
use crate::lightroom::transform::tests::{GUIDED, ends, off_axis};

/// The plane's crop in pixels: origin and size.
fn pixels(p: &Placed, shown: (f32, f32)) -> (f32, f32, f32, f32) {
    let g = p.applied(&Geometry::default());
    let (pw, ph) = g.plane_size(shown.0, shown.1);
    (p.crop.x * pw, p.crop.y * ph, p.crop.w * pw, p.crop.h * ph)
}

/// A sweep of the Transform sliders over a 6000 by 4000 frame, at
/// four focal lengths: how many are carried, and why the rest are
/// not. Run by hand, `-- --ignored --nocapture sweep`; the line of
/// ones and zeros is each case's, in a fixed order, for comparing
/// two builds.
#[test]
#[ignore = "a sweep, run by hand"]
fn sweep_of_the_sliders_counts_what_is_carried() {
    let size = (6000.0, 4000.0);
    let f = frame(size, Orientation::Normal);
    let steps = ["-100", "-60", "-25", "0", "25", "60", "100"];
    let mut line = String::new();
    let mut counts: BTreeMap<String, usize> = BTreeMap::new();
    for focal35 in [24.0, 28.0, 41.0, 50.0] {
        for vertical in steps {
            for horizontal in steps {
                for (rotate, aspect, scale) in [
                    ("0", "0", "100"),
                    ("3", "0", "100"),
                    ("0", "-30", "100"),
                    ("0", "30", "114"),
                    ("-5", "20", "90"),
                ] {
                    let set = [
                        ("Vertical", vertical),
                        ("Horizontal", horizontal),
                        ("Rotate", rotate),
                        ("Aspect", aspect),
                        ("Scale", scale),
                    ];
                    let words = set
                        .iter()
                        .map(|(k, v)| (format!("Perspective{k}"), v.to_string()))
                        .collect();
                    let seen = match Transform::of(&words, size, Some(focal35)) {
                        Transform::Matrix(m) => match place_transform(&f, &m) {
                            Ok(_) => "carried".to_string(),
                            Err(why) => format!("{why:?}"),
                        },
                        Transform::None => "carried".to_string(),
                        Transform::Not(_) => "Transform::Not".to_string(),
                    };
                    line.push(if seen == "carried" { '1' } else { '0' });
                    *counts.entry(seen).or_default() += 1;
                }
            }
        }
    }
    eprintln!("SWEEP {counts:?}");
    eprintln!("SWEEPLINE {line}");
}

fn frame(size: (f64, f64), tag: Orientation) -> Frame {
    Frame {
        size,
        catalog: None,
        tag,
        turn: 0,
        lightroom: None,
    }
}

/// The vertical and the horizontal tilt a crop was placed through.
fn tilts(p: &Placed) -> (f32, f32) {
    let through = p.perspective.unwrap();
    (through.vertical, through.horizontal)
}

/// The stretch and the shear a crop was placed through.
fn skew(p: &Placed) -> (f32, f32) {
    let through = p.perspective.unwrap();
    (through.stretch, through.shear)
}

fn near(a: f32, b: f32, by: f32) -> bool {
    (a - b).abs() <= by
}

#[test]
fn an_unturned_crop_on_an_untagged_frame_is_its_rectangle() {
    let crop = Crop {
        left: 0.1,
        top: 0.2,
        right: 0.7,
        bottom: 0.9,
        angle: 0.0,
    };
    let p = place(&crop, false, &frame((6000.0, 4000.0), Orientation::Normal)).unwrap();
    assert_eq!((p.turns, p.angle), (0, 0.0));
    let (x, y, w, h) = pixels(&p, (6000.0, 4000.0));
    assert!(near(x, 600.0, 0.5) && near(y, 800.0, 0.5), "{x} {y}");
    assert!(near(w, 3600.0, 0.5) && near(h, 2800.0, 0.5), "{w} {h}");
    assert_eq!(p.aspect, Aspect::Free);
    assert!(!p.drawn_in);
}

#[test]
fn a_tagged_frame_takes_the_rectangle_the_way_it_is_shown() {
    // A frame tagged 8 (the camera turned left) is shown on its
    // side: its own right edge on top. The file's rectangle from
    // (600, 800) to (4200, 3600) of 6000 by 4000 is shown at
    // (800, 6000 - 4200) to (3600, 6000 - 600).
    let crop = Crop {
        left: 0.1,
        top: 0.2,
        right: 0.7,
        bottom: 0.9,
        angle: 0.0,
    };
    let p = place(
        &crop,
        false,
        &frame((6000.0, 4000.0), Orientation::Rotate270),
    )
    .unwrap();
    assert_eq!(p.turns, 0);
    let (x, y, w, h) = pixels(&p, (4000.0, 6000.0));
    assert!(near(x, 800.0, 0.5) && near(y, 1800.0, 0.5), "{x} {y}");
    assert!(near(w, 2800.0, 0.5) && near(h, 3600.0, 0.5), "{w} {h}");
    // The other way round, tagged 6, the left edge on top.
    let p = place(
        &crop,
        false,
        &frame((6000.0, 4000.0), Orientation::Rotate90),
    )
    .unwrap();
    let (x, y, w, h) = pixels(&p, (4000.0, 6000.0));
    assert!(
        near(x, 4000.0 - 3600.0, 0.5) && near(y, 600.0, 0.5),
        "{x} {y}"
    );
    assert!(near(w, 2800.0, 0.5) && near(h, 3600.0, 0.5), "{w} {h}");
}

#[test]
fn a_turned_crop_is_the_turned_rectangle_level_in_the_plane() {
    // The catalog's own: a 6000 by 4000 frame at 1.1 degrees, whose
    // cropped size Lightroom keeps as 5201 by 3901.
    let crop = Crop {
        left: 0.066054,
        top: 1e-6,
        right: 0.920273,
        bottom: 1.0,
        angle: 1.1,
    };
    let p = place(&crop, true, &frame((6000.0, 4000.0), Orientation::Normal)).unwrap();
    assert_eq!(p.angle, 1.1);
    let (_, _, w, h) = pixels(&p, (6000.0, 4000.0));
    assert!(near(w, 5201.0, 1.0) && near(h, 3901.0, 1.0), "{w} {h}");
    // Each corner of Lightroom's rectangle lands on a corner of
    // ours: the plane's corners taken back to the file are the
    // rectangle's.
    let g = p.applied(&Geometry::default());
    let (x, y, w, h) = pixels(&p, (6000.0, 4000.0));
    let ours =
        [(x, y), (x + w, y), (x + w, y + h), (x, y + h)].map(|q| g.to_source(q, 6000.0, 4000.0));
    for (a, b) in ours.iter().zip(crop.corners(6000.0, 4000.0)) {
        assert!(
            near(a.0, b.0 as f32, 1.0) && near(a.1, b.1 as f32, 1.0),
            "{a:?} {b:?}"
        );
    }
    // Held to its shape in Lightroom, which is not the frame's:
    // 4:3 within its rounding, one of the panel's.
    assert_eq!(p.aspect, Aspect::Ratio { w: 4.0, h: 3.0 });
    assert!(!p.portrait);
    // A tall shape of none of the panel's is its own, turned.
    let tall = Crop {
        left: 0.3,
        top: 0.0,
        right: 0.7,
        bottom: 1.0,
        angle: 0.0,
    };
    let p = place(&tall, true, &frame((6000.0, 4000.0), Orientation::Normal)).unwrap();
    assert_eq!(p.aspect, Aspect::Ratio { w: 1.667, h: 1.0 });
    assert!(p.portrait);
}

#[test]
fn a_turned_crop_on_a_frame_on_its_side_keeps_its_corners() {
    // Tagged 8, 2 degrees: every corner of the file's rectangle,
    // shown, is a corner of the plane's crop taken back.
    let crop = Crop {
        left: 0.08,
        top: 0.05,
        right: 0.9,
        bottom: 0.93,
        angle: 2.0,
    };
    for tag in [
        Orientation::Rotate270,
        Orientation::Rotate90,
        Orientation::Rotate180,
        Orientation::FlipHorizontal,
        Orientation::Transpose,
    ] {
        let f = frame((6000.0, 4000.0), tag);
        let p = place(&crop, false, &f).unwrap();
        let shown = if swaps(tag) {
            (4000.0, 6000.0)
        } else {
            (6000.0, 4000.0)
        };
        let g = p.applied(&Geometry::default());
        let (x, y, w, h) = pixels(&p, shown);
        let ours: Vec<(f32, f32)> = [(x, y), (x + w, y), (x + w, y + h), (x, y + h)]
            .iter()
            .map(|&q| g.to_source(q, shown.0, shown.1))
            .collect();
        for c in crop.corners(6000.0, 4000.0) {
            let s = shown_point(tag, c, 6000.0, 4000.0);
            assert!(
                ours.iter()
                    .any(|o| near(o.0, s.0 as f32, 1.0) && near(o.1, s.1 as f32, 1.0)),
                "{tag:?}: {s:?} not among {ours:?}"
            );
        }
        let expected = if mirrors(tag) { -2.0 } else { 2.0 };
        assert_eq!(p.angle, expected, "{tag:?}");
    }
}

#[test]
fn a_turn_in_lightroom_becomes_the_edit_s_quarter_turns() {
    // The file untagged, turned right in Lightroom (`BC`): the
    // export stands on its side, the file's left edge on top. A
    // point of the file lands in our plane where Lightroom's
    // orientation puts it.
    let crop = Crop {
        left: 0.1,
        top: 0.2,
        right: 0.7,
        bottom: 0.9,
        angle: 0.0,
    };
    let f = Frame {
        lightroom: orientation_of("BC"),
        ..frame((6000.0, 4000.0), Orientation::Normal)
    };
    let p = place(&crop, false, &f).unwrap();
    assert_eq!(p.turns, 3, "a quarter clockwise is three of ours");
    let g = p.applied(&Geometry::default());
    let (x, y, w, h) = pixels(&p, (6000.0, 4000.0));
    assert!(near(w, 2800.0, 0.5) && near(h, 3600.0, 0.5), "{w} {h}");
    let point = (1000.0, 1000.0);
    let want = shown_point(Orientation::Rotate90, point, 6000.0, 4000.0);
    let got = g.to_plane((point.0 as f32, point.1 as f32), 6000.0, 4000.0);
    assert!(
        near(got.0, want.0 as f32, 0.5) && near(got.1, want.1 as f32, 0.5),
        "{got:?} {want:?}"
    );
    // And the crop's corner is the shown rectangle's.
    let corner = shown_point(Orientation::Rotate90, (600.0, 3600.0), 6000.0, 4000.0);
    assert!(near(x, corner.0 as f32, 0.5) && near(y, corner.1 as f32, 0.5));
    // A Lightroom turn agreeing with the tag adds none.
    let f = Frame {
        lightroom: orientation_of("DA"),
        ..frame((6000.0, 4000.0), Orientation::Rotate270)
    };
    assert_eq!(place(&crop, false, &f).unwrap().turns, 0);
    // A mirror Lightroom has and the frame has not is refused.
    let f = Frame {
        lightroom: Some(Orientation::FlipHorizontal),
        ..frame((6000.0, 4000.0), Orientation::Normal)
    };
    assert_eq!(place(&crop, false, &f), Err(NotPlaced::Mirrored));
}

#[test]
fn the_shares_are_of_the_catalog_s_frame_and_land_on_ours() {
    // Lightroom's 6000 by 4000 against our 6024 by 4016 of the same
    // sensor: the crop's middle is the frame's middle either way.
    let crop = Crop {
        left: 0.25,
        top: 0.25,
        right: 0.75,
        bottom: 0.75,
        angle: 0.0,
    };
    let f = Frame {
        catalog: Some((6000.0, 4000.0)),
        ..frame((6024.0, 4016.0), Orientation::Normal)
    };
    let p = place(&crop, true, &f).unwrap();
    let (x, y, w, h) = pixels(&p, (6024.0, 4016.0));
    assert!(near(x + w / 2.0, 3012.0, 0.5) && near(y + h / 2.0, 2008.0, 0.5));
    assert!(near(w, 3012.0, 0.5) && near(h, 2008.0, 0.5));
    // Its shape the frame's own: held as Original.
    assert_eq!(p.aspect, Aspect::Original);
}

#[test]
fn a_crop_past_the_turned_picture_is_drawn_in_to_stay_on_it() {
    // The whole frame at 5 degrees: its corners are off the picture,
    // which ours never shows, so it is drawn in about its center.
    let crop = Crop {
        left: 0.0,
        top: 0.0,
        right: 1.0,
        bottom: 1.0,
        angle: 5.0,
    };
    let f = frame((6000.0, 4000.0), Orientation::Normal);
    let p = place(&crop, false, &f).unwrap();
    assert!(p.drawn_in);
    let g = p.applied(&Geometry::default());
    assert!(g.fits(&p.crop, 6000.0, 4000.0));
    assert_eq!(g.effective_crop(6000.0, 4000.0, None), p.crop);
}

/// An edge finite but far past the frame, on a turned crop, runs
/// the arithmetic past the floats: refused, not placed as `NaN`.
#[test]
fn a_crop_past_the_floats_is_not_placed() {
    let crop = Crop {
        left: 0.0,
        top: 0.0,
        right: 1e300,
        bottom: 0.9,
        angle: 5.0,
    };
    let f = frame((6000.0, 4000.0), Orientation::Normal);
    for constrained in [false, true] {
        assert_eq!(
            place(&crop, constrained, &f),
            Err(NotPlaced::Unreadable),
            "{constrained}"
        );
    }
}

/// A crop key there and no finite number is a crop that does not
/// read, not an edge at the file's own; `HasCrop` false is still no
/// crop.
#[test]
fn a_crop_key_that_is_no_number_is_no_crop_and_says_so() {
    let words = |pairs: &[(&str, &str)]| -> std::collections::BTreeMap<String, String> {
        pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect()
    };
    for v in ["nan", "NaN", "inf", "-inf", "infinity", "wide"] {
        for key in KEYS {
            let w = words(&[("CropLeft", "0.1"), ("CropTop", "0.1"), (key, v)]);
            assert!(Crop::unreadable(&w), "{key} {v}");
            assert_eq!(Crop::of(&w), None, "{key} {v}");
        }
        let off = words(&[("HasCrop", "False"), ("CropAngle", v)]);
        assert!(!Crop::unreadable(&off), "{v}");
        assert_eq!(Crop::of(&off), None, "{v}");
    }
    let fine = words(&[("CropLeft", "0.1"), ("CropAngle", "2")]);
    assert!(!Crop::unreadable(&fine));
    assert!(Crop::of(&fine).is_some());
}

#[test]
fn no_size_is_no_crop() {
    let crop = Crop {
        left: 0.1,
        top: 0.1,
        right: 0.9,
        bottom: 0.9,
        angle: 0.0,
    };
    assert_eq!(
        place(&crop, false, &frame((0.0, 0.0), Orientation::Normal)),
        Err(NotPlaced::NoSize)
    );
}

#[test]
fn the_four_codes_read_and_others_do_not() {
    assert_eq!(orientation_of("AB"), Some(Orientation::Normal));
    assert_eq!(orientation_of("BC"), Some(Orientation::Rotate90));
    assert_eq!(orientation_of("CD"), Some(Orientation::Rotate180));
    assert_eq!(orientation_of("DA"), Some(Orientation::Rotate270));
    assert_eq!(orientation_of("BA"), Some(Orientation::FlipHorizontal));
    assert_eq!(orientation_of("AD"), Some(Orientation::Transpose));
    assert_eq!(orientation_of("DC"), Some(Orientation::FlipVertical));
    assert_eq!(orientation_of("CB"), Some(Orientation::Transverse));
    assert_eq!(orientation_of("XY"), None);
    assert_eq!(orientation_of(""), None);
    // Each code read as the corners it names: the file's top left
    // and top right land where its letters are in the shown frame.
    let corners = |o: Orientation| {
        let (w, h) = (6.0, 4.0);
        let (sw, sh) = if swaps(o) { (h, w) } else { (w, h) };
        let named = |p: (f64, f64)| match (p.0 == 0.0, p.1 == 0.0) {
            (true, true) => 'A',
            (false, true) => 'B',
            (false, false) => 'C',
            (true, false) => 'D',
        };
        let at = |p: (f64, f64)| {
            let s = shown_point(o, p, w, h);
            named(((s.0 / sw).round(), (s.1 / sh).round()))
        };
        format!("{}{}", at((0.0, 0.0)), at((w, 0.0)))
    };
    for code in ["AB", "BC", "CD", "DA", "BA", "AD", "DC", "CB"] {
        assert_eq!(corners(orientation_of(code).unwrap()), code);
    }
}

/// The Upright in settings holding `transform` as a Guided one's.
fn matrix(transform: &str) -> Matrix {
    let words = BTreeMap::from([
        ("PerspectiveUpright".to_string(), "5".to_string()),
        ("UprightTransform_5".to_string(), transform.to_string()),
    ]);
    match Transform::upright(&words) {
        Transform::Matrix(m) => m,
        other => panic!("{other:?}"),
    }
}

/// The matrix Lightroom would keep for a correction that is `g`
/// exactly, on an untagged frame `w` by `h` with no quarter turn:
/// the file's shares to the plane's, the inverse of `to_source`
/// with tilts of any size.
fn as_lightroom_keeps(angle: f64, vertical: f64, horizontal: f64, (w, h): (f64, f64)) -> Matrix {
    let (sin, cos) = angle.to_radians().sin_cos();
    let (kh, kv) = (
        horizontal.to_radians().tan() / (w / 2.0),
        -vertical.to_radians().tan() / (h / 2.0),
    );
    let core = [[cos, -sin, 0.0], [sin, cos, 0.0], [kh, kv, 1.0]];
    let to = [[1.0, 0.0, w / 2.0], [0.0, 1.0, h / 2.0], [0.0, 0.0, 1.0]];
    let from = [[1.0, 0.0, -w / 2.0], [0.0, 1.0, -h / 2.0], [0.0, 0.0, 1.0]];
    let pixels = [[w, 0.0, 0.0], [0.0, h, 0.0], [0.0, 0.0, 1.0]];
    let shares = [[1.0 / w, 0.0, 0.0], [0.0, 1.0 / h, 0.0], [0.0, 0.0, 1.0]];
    let to_source = product(&to, &product(&core, &from));
    let m = product(
        &shares,
        &product(&transform::inverse(&to_source).unwrap(), &pixels),
    );
    m.map(|row| row.map(|v| v / m[2][2]))
}

#[test]
fn a_crop_over_a_correction_of_our_own_kind_is_placed_exactly() {
    let size = (6000.0, 4000.0);
    let f = frame(size, Orientation::Normal);
    for (angle, vertical, horizontal) in [
        (3.5, 12.0, -7.0),
        (-1.2, 0.0, 25.0),
        (0.0, -30.0, 0.0),
        (10.0, 0.0, 0.0),
    ] {
        let m = as_lightroom_keeps(angle, vertical, horizontal, size);
        let crop = Crop {
            left: 0.3,
            top: 0.25,
            right: 0.7,
            bottom: 0.65,
            angle: 0.0,
        };
        let p = place_through(&crop, true, &f, &m).unwrap();
        let said = format!("{angle} {vertical} {horizontal}: {p:?}");
        let (v, h) = tilts(&p);
        assert!(near(p.angle, angle as f32, 1e-3), "{said}");
        assert!(
            near(v, vertical as f32, 1e-3) && near(h, horizontal as f32, 1e-3),
            "{said}"
        );
        let (x, y, cw, ch) = pixels(&p, (6000.0, 4000.0));
        assert!(near(x, 1800.0, 0.05) && near(y, 1000.0, 0.05), "{said}");
        assert!(near(cw, 2400.0, 0.05) && near(ch, 1600.0, 0.05), "{said}");
        assert!(!p.drawn_in, "{said}");
        assert_eq!(
            (p.turns, p.aspect, p.portrait),
            (0, Aspect::Original, false)
        );
        // Laid on an edit, the tilts are the Upright's.
        let g = p.applied(&Geometry {
            vertical: 5.0,
            flip: true,
            ..Geometry::default()
        });
        assert_eq!((g.vertical, g.horizontal, g.flip), (v, h, true));
    }
    // With no Upright under it a crop leaves the tilts alone.
    let crop = Crop {
        left: 0.1,
        top: 0.2,
        right: 0.7,
        bottom: 0.9,
        angle: 0.0,
    };
    let p = place(&crop, false, &f).unwrap();
    assert_eq!(p.perspective, None);
    let kept = Geometry {
        vertical: 5.0,
        ..Geometry::default()
    };
    assert_eq!(p.applied(&kept).vertical, 5.0);
}

/// The frames of the catalog the Uprights were read from, with the
/// crop Lightroom drew over each and its orientation of the image.
fn guided() -> [(Matrix, Crop, bool, Frame); 3] {
    let of = |n: usize, crop: [f64; 4], held: bool, o: Orientation| {
        let size = GUIDED[n].size;
        (
            matrix(GUIDED[n].transform),
            Crop {
                left: crop[0],
                top: crop[1],
                right: crop[2],
                bottom: crop[3],
                angle: 0.0,
            },
            held,
            Frame {
                size,
                catalog: Some(size),
                tag: o,
                turn: 0,
                lightroom: Some(o),
            },
        )
    };
    [
        of(
            0,
            [0.07801, 0.049951, 0.856236, 0.977599],
            false,
            Orientation::Rotate90,
        ),
        of(
            1,
            [0.185894, 0.041166, 0.803458, 0.967512],
            true,
            Orientation::Rotate180,
        ),
        of(
            2,
            [0.0, 0.141567, 0.914771, 0.872578],
            false,
            Orientation::Normal,
        ),
    ]
}

/// How far the placed crop's corners stand from where Lightroom's
/// rectangle's do on the shown picture, at the farthest, in pixels:
/// each of Lightroom's taken back through its matrix to the file
/// and shown the frame's way, against ours through `to_source`.
fn corners_apart(p: &Placed, crop: &Crop, m: &Matrix, f: &Frame) -> f64 {
    let (w, h) = f.size;
    let (cw, ch) = f.catalog.unwrap_or(f.size);
    let shown = f.tag.turned(i32::from(f.turn % 4));
    let (sw, sh) = if swaps(shown) { (h, w) } else { (w, h) };
    let back = transform::inverse(m).unwrap();
    let g = p.applied(&Geometry::default());
    let (pw, ph) = g.plane_size(sw as f32, sh as f32);
    let c = p.crop;
    let ours = [
        (c.x, c.y),
        (c.x + c.w, c.y),
        (c.x + c.w, c.y + c.h),
        (c.x, c.y + c.h),
    ]
    .map(|(x, y)| g.to_source((x * pw, y * ph), sw as f32, sh as f32));
    crop.corners(cw, ch)
        .iter()
        .map(|corner| {
            let share = transform::through(&back, (corner.0 / cw, corner.1 / ch)).unwrap();
            let at = shown_point(shown, (share.0 * w, share.1 * h), w, h);
            ours.iter()
                .map(|o| (f64::from(o.0) - at.0).hypot(f64::from(o.1) - at.1))
                .fold(f64::MAX, f64::min)
        })
        .fold(0.0, f64::max)
}

/// A file's point, in shares, in the plane `g` gives the frame.
fn in_plane(g: &Geometry, f: &Frame, share: (f64, f64)) -> (f64, f64) {
    let (w, h) = f.size;
    let shown = f.tag.turned(i32::from(f.turn % 4));
    let (sw, sh) = if swaps(shown) { (h, w) } else { (w, h) };
    let s = shown_point(shown, (share.0 * w, share.1 * h), w, h);
    let q = g.to_plane((s.0 as f32, s.1 as f32), sw as f32, sh as f32);
    (f64::from(q.0), f64::from(q.1))
}

#[test]
fn the_catalogs_crops_land_where_lightroom_drew_them_over_its_uprights() {
    let frames = guided();
    // Held upside down, four guides, the crop held square: a
    // correction of well under a degree each way, and hardly a
    // stretch or a shear.
    let (m, crop, held, f) = &frames[1];
    let p = place_through(crop, *held, f, m).unwrap();
    assert!(near(p.angle, 0.084, 0.001), "{p:?}");
    let (v, h) = tilts(&p);
    assert!(near(v, 0.438, 0.001) && near(h, -0.622, 0.001), "{p:?}");
    let (stretch, shear) = skew(&p);
    assert!(stretch == 0.0 && near(shear, -0.036, 0.001), "{p:?}");
    assert_eq!(
        (p.turns, p.aspect, p.portrait, p.drawn_in),
        (0, Aspect::Ratio { w: 1.0, h: 1.0 }, false, false)
    );
    // Lightroom's export of it is 4773 square, at the scale of its
    // corrected picture; ours is the same rectangle of the file at
    // our plane's scale, a hundredth smaller.
    let (_, _, cw, ch) = pixels(&p, (7728.0, 5152.0));
    assert!(near(cw, 4720.9, 0.2) && near(ch, 4720.9, 0.2), "{cw} {ch}");
    let apart = corners_apart(&p, crop, m, f);
    assert!(apart < 0.1, "{apart}");

    // Held level, two level guides and one plumb.
    let (m, crop, held, f) = &frames[2];
    let p = place_through(crop, *held, f, m).unwrap();
    assert!(near(p.angle, -1.125, 0.001), "{p:?}");
    let (v, h) = tilts(&p);
    assert!(near(v, 0.666, 0.001) && near(h, 0.966, 0.001), "{p:?}");
    let (stretch, shear) = skew(&p);
    assert!(stretch == 0.0 && near(shear, -0.124, 0.001), "{p:?}");
    assert_eq!((p.turns, p.aspect, p.drawn_in), (0, Aspect::Free, false));
    // Lightroom's is 7069 by 3766: the same shape.
    let (_, _, cw, ch) = pixels(&p, (7728.0, 5152.0));
    assert!(near(cw / ch, 7069.0 / 3766.0, 5e-4), "{cw} {ch}");
    let apart = corners_apart(&p, crop, m, f);
    assert!(apart < 0.1, "{apart}");

    // Held on its side, the strongest of the three: a tilt of
    // nearly seven on the slider, which stands as the vertical one
    // on a frame shown on its side, and a stretch of over a
    // percent. Lightroom's crop runs some seventy pixels past the
    // file's edge at one corner, so ours is drawn in, at
    // Lightroom's shape (3859 by 4856).
    let (m, crop, held, f) = &frames[0];
    let p = place_through(crop, *held, f, m).unwrap();
    assert!(near(p.angle, -2.299, 0.001), "{p:?}");
    let (v, h) = tilts(&p);
    assert!(near(v, 6.610, 0.001) && near(h, -0.266, 0.001), "{p:?}");
    let (stretch, shear) = skew(&p);
    assert!(
        near(stretch, -1.241, 0.001) && near(shear, 0.084, 0.001),
        "{p:?}"
    );
    assert_eq!((p.turns, p.aspect, p.drawn_in), (0, Aspect::Free, true));
    let (_, _, cw, ch) = pixels(&p, (4160.0, 6240.0));
    assert!(near(cw / ch, 3859.0 / 4856.0, 5e-4), "{cw} {ch}");
    // Before it is drawn in, the rectangle read off is Lightroom's
    // own, past the picture as Lightroom's is.
    let (g, c, _) = fit_through(crop, f, m).unwrap();
    let read = Placed {
        crop: c,
        ..p.clone()
    };
    assert!(!g.fits(&c, 4160.0, 6240.0));
    let apart = corners_apart(&read, crop, m, f);
    assert!(apart < 0.05, "{apart}");
}

#[test]
fn an_auto_uprights_crop_turned_besides_lands_to_the_pixel() {
    // The same catalog's Auto: Lightroom's analysis, kept as mode
    // 1's transform, and over it a square crop turned 4.76 degrees.
    // Auto is a turn of the camera and one scale, nearly all of it
    // a turn and tilts of ours: the stretch it leaves is a few
    // hundredths of a percent.
    let size = (7728.0, 5152.0);
    let m = matrix(
        "1.018988782,-0.007759423,-0.004934913,0.019090474,1.019980469,\
         -0.018844329,0.000124045,0.001367346,1.000000000",
    );
    let crop = Crop {
        left: 0.196395,
        top: 0.077289,
        right: 0.843322,
        bottom: 0.898495,
        angle: -4.76,
    };
    let f = frame(size, Orientation::Normal);
    let p = place_through(&crop, true, &f, &m).unwrap();
    assert!(near(p.angle, -5.473, 0.001), "{p:?}");
    let (v, h) = tilts(&p);
    assert!(near(v, 0.039, 0.001) && near(h, 0.002, 0.001), "{p:?}");
    let (stretch, shear) = skew(&p);
    assert!(near(stretch, -0.036, 0.001) && shear == 0.0, "{p:?}");
    assert_eq!(
        (p.aspect, p.drawn_in),
        (Aspect::Ratio { w: 1.0, h: 1.0 }, false)
    );
    // Lightroom's export is 4631 square.
    let (_, _, cw, ch) = pixels(&p, (7728.0, 5152.0));
    assert!(near(cw, 4548.1, 0.2) && near(ch, 4548.1, 0.2), "{cw} {ch}");
    let apart = corners_apart(&p, &crop, &m, &f);
    assert!(apart < 0.1, "{apart}");
    // Laid with no thought for the Upright, the crop's own angle
    // alone is carried and its corners stand tens of pixels off.
    let plain = place(&crop, true, &f).unwrap();
    assert_eq!((plain.angle, plain.perspective), (-4.76, None));
    assert!(corners_apart(&plain, &crop, &m, &f) > 40.0);
}

/// Lightroom's matrix for a picture whose plane is ours stretched
/// by `stretch` percent (negative: taller) and sheared by `shear`
/// degrees: the inverse of the geometry's own skew, about the
/// center of a frame `(w, h)`, in shares.
fn skewed_matrix(stretch: f64, shear: f64, (w, h): (f64, f64)) -> Matrix {
    let s = stretch / 100.0;
    let c = shear.to_radians().tan();
    let (ax, ay) = if s >= 0.0 {
        (1.0 / (1.0 + s), 1.0)
    } else {
        (1.0, 1.0 / (1.0 - s))
    };
    let det = ax * ay - c * c;
    let undone = [
        [ay / det, -c / det, 0.0],
        [-c / det, ax / det, 0.0],
        [0.0, 0.0, 1.0],
    ];
    let to = [[w, 0.0, -w / 2.0], [0.0, h, -h / 2.0], [0.0, 0.0, 1.0]];
    let back = [[1.0 / w, 0.0, 0.5], [0.0, 1.0 / h, 0.5], [0.0, 0.0, 1.0]];
    product(&back, &product(&undone, &to))
}

/// The level a sidecar of a frame with `g` is written at.
fn level_of(g: &Geometry) -> u32 {
    let edit = Edit {
        geometry: g.clone(),
        ..Edit::default()
    };
    greycard_edit::levels::write_floor([&edit])
}

#[test]
fn a_stretch_or_a_shear_under_half_a_pixel_of_a_corner_is_none() {
    // The rule's own edge, on a 45 MP frame: a stretch of the wide
    // way moves a corner by half the width times s / (1 + s), a
    // shear by half the diagonal times its tangent.
    let size = (8256.0, 5504.0);
    let moves = |s: f64| stretch_moves(s, size);
    assert_eq!(snapped(0.0121, moves), 0.0);
    assert_eq!(snapped(0.0122, moves), 0.0122);
    // Taller, the height's half is the one that moves.
    assert_eq!(snapped(-0.0181, moves), 0.0);
    assert_eq!(snapped(-0.0182, moves), -0.0182);
    let moves = |s: f64| shear_moves(s, size);
    assert_eq!(snapped(0.0057, moves), 0.0);
    assert_eq!(snapped(-0.0058, moves), -0.0058);
    // The sign never matters, and a frame's own size does.
    assert_eq!(snapped(-0.0057, moves), 0.0);
    assert_eq!(snapped(0.0057, |s| shear_moves(s, (4000.0, 3000.0))), 0.0);
    assert_eq!(snapped(0.0114, |s| shear_moves(s, (4000.0, 3000.0))), 0.0);
    assert_eq!(
        snapped(0.0116, |s| shear_moves(s, (4000.0, 3000.0))),
        0.0116
    );
}

#[test]
fn a_residue_of_the_read_is_none_and_leaves_the_sidecars_level_alone() {
    let size = (8256.0, 5504.0);
    let f = frame(size, Orientation::Normal);
    let crop = Crop {
        left: 0.1,
        top: 0.1,
        right: 0.9,
        bottom: 0.9,
        angle: 0.0,
    };
    let carried = |stretch: f64, shear: f64| {
        let m = skewed_matrix(stretch, shear, size);
        let p = place_through(&crop, false, &f, &m).unwrap();
        let apart = corners_apart(&p, &crop, &m, &f);
        let level = level_of(&p.applied(&Geometry::default()));
        // Whole, with no crop, it is the same numbers.
        let alone = place_transform(&f, &m).unwrap();
        assert_eq!(
            (alone.perspective.stretch, alone.perspective.shear),
            skew(&p)
        );
        (skew(&p), apart, level)
    };
    // The review's test frame had -0.0016 percent and -0.026
    // degrees: the stretch is a twentieth of a pixel at a corner of
    // this one, and the shear is nearly three.
    let ((stretch, shear), apart, level) = carried(-0.0016, 0.0);
    assert_eq!((stretch, shear, level), (0.0, 0.0, greycard_edit::VERSION));
    assert!(apart < 0.5, "{apart}");
    let ((stretch, shear), apart, level) = carried(0.0, 0.004);
    assert_eq!((stretch, shear, level), (0.0, 0.0, greycard_edit::VERSION));
    assert!(apart < 0.5, "{apart}");
    let ((stretch, shear), apart, level) = carried(0.01, -0.005);
    assert_eq!((stretch, shear, level), (0.0, 0.0, greycard_edit::VERSION));
    assert!(apart < 1.0, "{apart}");
    // Over the bound each is kept, as read, at the review's own
    // tolerance for the corners, and raises the level its field
    // holds.
    let ((stretch, shear), apart, level) = carried(-0.02, 0.0);
    assert!(
        near(stretch, -0.02, 2e-4) && shear == 0.0,
        "{stretch} {shear}"
    );
    assert_eq!(level, 15);
    assert!(apart < 0.05, "{apart}");
    let ((stretch, shear), apart, level) = carried(0.02, 0.0);
    assert!(
        near(stretch, 0.02, 2e-4) && shear == 0.0,
        "{stretch} {shear}"
    );
    assert_eq!(level, 15);
    assert!(apart < 0.05, "{apart}");
    let ((stretch, shear), apart, level) = carried(0.0, -0.026);
    assert!(
        stretch == 0.0 && near(shear, -0.026, 2e-4),
        "{stretch} {shear}"
    );
    assert_eq!(level, 16);
    assert!(apart < 0.05, "{apart}");
    // One kept and one not: the frame's own is not touched.
    let ((stretch, shear), apart, level) = carried(0.004, 0.026);
    assert!(
        stretch == 0.0 && near(shear, 0.026, 2e-4),
        "{stretch} {shear}"
    );
    assert_eq!(level, 16);
    assert!(apart < 0.5, "{apart}");
}

#[test]
fn a_crop_laid_past_the_planes_edge_by_a_stretch_can_be_dragged() {
    // Taller by a third, and the picture drawn a sixth smaller
    // (a Scale of 83): the crop Lightroom drew over the full
    // height of its picture is a fifth taller than our plane, and
    // lies past its top and bottom edges, on the source the
    // stretch draws out.
    let size = (6000.0, 4000.0);
    let f = frame(size, Orientation::Normal);
    let crop = Crop {
        left: 0.1,
        top: 0.0,
        right: 0.9,
        bottom: 1.0,
        angle: 0.0,
    };
    let k = 1.0 / 1.2;
    let smaller = [
        [k, 0.0, 0.5 * (1.0 - k)],
        [0.0, k, 0.5 * (1.0 - k)],
        [0.0, 0.0, 1.0],
    ];
    let m = product(&smaller, &skewed_matrix(-33.0, 0.0, size));
    let p = place_through(&crop, false, &f, &m).unwrap();
    assert!(near(skew(&p).0, -33.0, 0.01), "{p:?}");
    assert!(p.crop.y < -0.05 && p.crop.y + p.crop.h > 1.05, "{p:?}");
    assert!(!p.drawn_in, "{p:?}");
    let g = p.applied(&Geometry::default());
    let (sw, sh) = (size.0 as f32, size.1 as f32);
    assert!(g.fits(&p.crop, sw, sh));
    let (pw, ph) = g.plane_size(sw, sh);
    let edges = |c: &geometry::Crop| [c.x, c.y, c.x + c.w, c.y + c.h];
    for handle in [
        Handle::TopLeft,
        Handle::Top,
        Handle::TopRight,
        Handle::Right,
        Handle::BottomRight,
        Handle::Bottom,
        Handle::BottomLeft,
        Handle::Left,
        Handle::Move,
    ] {
        for ratio in [None, Some(p.crop.w * pw / (p.crop.h * ph))] {
            for (dx, dy) in [
                (0.0, 0.0),
                (0.02, 0.0),
                (-0.02, 0.0),
                (0.0, 0.05),
                (0.0, -0.05),
                (0.3, 0.3),
                (-0.3, -0.3),
                (0.3, -0.3),
                (-0.2, 0.4),
            ] {
                let said = format!("{handle:?} {ratio:?} {dx} {dy}");
                let got = g.drag_within(&p.crop, handle, dx, dy, ratio, (sw, sh));
                assert!(edges(&got).iter().all(|v| v.is_finite()), "{said}: {got:?}");
                assert!(got.w > 0.0 && got.h > 0.0, "{said}: {got:?}");
                // Never past the picture.
                assert!(g.fits(&got, sw, sh) || got == p.crop, "{said}: {got:?}");
                if ratio.is_some() {
                    continue;
                }
                // With no shape held, each edge lands between where
                // it was and where the drag put it, which a jump
                // would not.
                let asked = p.crop.dragged(handle, dx, dy, None, pw, ph);
                for ((was, want), now) in edges(&p.crop)
                    .into_iter()
                    .zip(edges(&asked))
                    .zip(edges(&got))
                {
                    let (lo, hi) = (was.min(want) - 1e-3, was.max(want) + 1e-3);
                    assert!((lo..=hi).contains(&now), "{said}: {got:?}");
                }
            }
        }
    }
}

#[test]
fn lightrooms_guides_stand_level_and_plumb_in_the_fitted_plane() {
    // What the Upright was for: the lines its guides were drawn
    // along. Through Lightroom's own matrix they are level and
    // plumb exactly; through the numbers of ours read off it, to a
    // thousandth of a degree, the plane's own arithmetic being in
    // f32, with a crop over it or with none.
    for (n, (m, crop, held, f)) in guided().iter().enumerate() {
        let placed = place_through(crop, *held, f, m)
            .unwrap()
            .applied(&Geometry::default());
        let alone = place_transform(f, m).unwrap().applied(&Geometry::default());
        let plain = Geometry::default();
        for guide in GUIDED[n].guides {
            let [a, b] = ends(guide);
            let off = |g: &Geometry| off_axis(in_plane(g, f, a), in_plane(g, f, b));
            assert!(off(&placed) < 0.001, "{n} {guide}: {}", off(&placed));
            assert!(off(&alone) < 0.001, "{n} {guide}: {}", off(&alone));
            assert!(off(&plain) > off(&placed), "{n} {guide}");
        }
    }
}

#[test]
fn an_upright_with_no_crop_sets_the_turn_and_the_tilts() {
    let frames = guided();
    let (m, _, _, f) = &frames[2];
    let l = place_transform(f, m).unwrap();
    assert_eq!(l.turns, 0);
    // The same numbers as under its crop: they are the
    // transform's, wherever the rectangle lies.
    let under = place_through(&frames[2].1, false, f, m).unwrap();
    assert_eq!(
        (l.angle, Some(l.perspective)),
        (under.angle, under.perspective)
    );
    assert!(near(l.angle, -1.125, 0.001), "{l:?}");
    assert!(
        near(l.perspective.vertical, 0.666, 0.001) && near(l.perspective.horizontal, 0.966, 0.001),
        "{l:?}"
    );
    assert!(
        l.perspective.stretch == 0.0 && near(l.perspective.shear, -0.124, 0.001),
        "{l:?}"
    );
    // This Upright's whole picture lies on ours, no blank beside
    // it: Lightroom's frame, and so the crop.
    let (c, aspect, portrait) = l.frame.unwrap();
    assert!(
        near(c.x, 0.0206, 0.001) && near(c.y, 0.0050, 0.001),
        "{c:?}"
    );
    assert!(
        near(c.w, 0.9658, 0.001) && near(c.h, 0.9658, 0.001),
        "{c:?}"
    );
    assert_eq!((aspect, portrait), (Aspect::Original, false));
    let had = Geometry {
        crop: Some(geometry::Crop::of([0.1, 0.1, 0.5, 0.5])),
        aspect: Aspect::Free,
        flip: true,
        ..Geometry::default()
    };
    let g = l.applied(&had);
    assert_eq!((g.crop, g.aspect, g.flip), (Some(c), aspect, true));
    assert_eq!(
        (g.angle, g.vertical, g.horizontal),
        (l.angle, l.perspective.vertical, l.perspective.horizontal)
    );
    assert_eq!(
        (g.stretch, g.shear),
        (l.perspective.stretch, l.perspective.shear)
    );
    // One that shows blank beside the picture (the first frame's,
    // which tilts it hard) leaves the crop and its shape as the
    // edit had them: the frame is ours to draw.
    let (m, _, _, f) = &frames[0];
    let l = place_transform(f, m).unwrap();
    assert_eq!(l.frame, None, "{l:?}");
    let g = l.applied(&had);
    assert_eq!((g.crop, g.aspect, g.flip), (had.crop, had.aspect, true));
    assert_eq!(g.horizontal, l.perspective.horizontal);
    assert_eq!(g.stretch, l.perspective.stretch);
}

/// Settings holding the Transform sliders `set`, each by its key's
/// last word, as the matrix a file `size` at `focal35` gives.
fn sliders(set: &[(&str, &str)], size: (f64, f64), focal35: Option<f64>) -> Matrix {
    let words = set
        .iter()
        .map(|(k, v)| (format!("Perspective{k}"), v.to_string()))
        .collect();
    match Transform::of(&words, size, focal35) {
        Transform::Matrix(m) => m,
        other => panic!("no matrix: {other:?}"),
    }
}

#[test]
fn a_turn_a_scale_and_an_offset_of_the_sliders_come_back_exactly() {
    // Rotate, Scale and the offsets are a turn and a rectangle of
    // our plane, so Lightroom's frame under them is a crop of ours
    // to the pixel, however the file stands.
    let size = (6000.0, 4000.0);
    for tag in [
        Orientation::Normal,
        Orientation::Rotate90,
        Orientation::Rotate180,
        Orientation::Rotate270,
    ] {
        let f = Frame {
            size,
            catalog: None,
            tag,
            turn: 0,
            lightroom: None,
        };
        let m = sliders(
            &[("Rotate", "4"), ("Scale", "130"), ("X", "3"), ("Y", "-2")],
            size,
            None,
        );
        let l = place_transform(&f, &m).unwrap();
        assert!(near(l.angle.abs(), 4.0, 1e-3), "{tag:?}: {l:?}");
        assert_eq!(
            (l.perspective.vertical, l.perspective.horizontal),
            (0.0, 0.0),
            "{tag:?}"
        );
        let (c, aspect, _) = l.frame.unwrap();
        assert_eq!(aspect, Aspect::Original, "{tag:?}");
        let g = l.applied(&Geometry::default());
        // Each corner of the crop is the file's point Lightroom's
        // frame has at that corner.
        let (sw, sh) = if swaps(tag) { (size.1, size.0) } else { size };
        let (pw, ph) = g.plane_size(sw as f32, sh as f32);
        let back = transform::inverse(&m).unwrap();
        let mut seen = 0;
        for (cx, cy) in [(0.0, 0.0), (1.0, 0.0), (1.0, 1.0), (0.0, 1.0)] {
            let share = transform::through(&back, (cx, cy)).unwrap();
            let want = shown_point(tag, (share.0 * size.0, share.1 * size.1), size.0, size.1);
            // The crop's corners in the picture as shown.
            let hit = [
                (c.x, c.y),
                (c.x + c.w, c.y),
                (c.x + c.w, c.y + c.h),
                (c.x, c.y + c.h),
            ]
            .iter()
            .any(|(x, y)| {
                let at = g.to_source((x * pw, y * ph), sw as f32, sh as f32);
                (f64::from(at.0) - want.0).hypot(f64::from(at.1) - want.1) < 1.0
            });
            seen += usize::from(hit);
        }
        assert_eq!(seen, 4, "{tag:?}: {c:?}");
    }
}

#[test]
fn the_sliders_tilt_is_carried_with_its_stretch_and_a_strong_one_is_not() {
    let size = (6000.0, 4000.0);
    let f = Frame {
        size,
        catalog: None,
        tag: Orientation::Normal,
        turn: 0,
        lightroom: None,
    };
    let at = |set: &[(&str, &str)], focal35: f64| {
        place_transform(&f, &sliders(set, size, Some(focal35))).map(|l| {
            assert_eq!((l.turns, l.angle), (0, 0.0), "{set:?}: {l:?}");
            l.perspective
        })
    };
    // A light tilt is a tilt of ours, with the little stretch
    // Lightroom gives the picture along it.
    let l = at(&[("Vertical", "-10")], 28.0).unwrap();
    assert!(near(l.vertical, 1.906, 0.001), "{l:?}");
    assert!(near(l.stretch, 0.021, 0.001), "{l:?}");
    assert_eq!((l.horizontal, l.shear), (0.0, 0.0), "{l:?}");
    // The two tilts are one, along a diagonal: both of ours move.
    // The stretch and the shear that go with it are under half a
    // pixel of the frame's corners here, and so none.
    let l = at(&[("Vertical", "-8"), ("Horizontal", "6")], 28.0).unwrap();
    assert!(
        near(l.vertical, 1.525, 0.001) && near(l.horizontal, 1.716, 0.001),
        "{l:?}"
    );
    assert_eq!((l.stretch, l.shear), (0.0, 0.0), "{l:?}");
    // A strong one stretches the picture by a quarter and more.
    let l = at(&[("Vertical", "60")], 41.0).unwrap();
    assert!(
        near(l.vertical, -11.293, 0.001) && near(l.stretch, -27.224, 0.001),
        "{l:?}"
    );
    assert_eq!((l.horizontal, l.shear), (0.0, 0.0), "{l:?}");
    // A tester's frame, which no turn and tilts alone came within
    // seven percent of.
    let l = at(
        &[("Horizontal", "-56"), ("Vertical", "16"), ("Scale", "114")],
        41.0,
    )
    .unwrap();
    assert!(
        near(l.vertical, -3.048, 0.001) && near(l.horizontal, -15.619, 0.001),
        "{l:?}"
    );
    assert!(
        near(l.stretch, 21.059, 0.001) && near(l.shear, 3.098, 0.001),
        "{l:?}"
    );
    // Aspect is a stretch and nothing else: one axis longer by the
    // square root of 1.2 and the other as much shorter, a fifth
    // between them.
    for (aspect, stretch) in [("100", -20.0), ("-100", 20.0), ("50", -10.0)] {
        let l = at(&[("Aspect", aspect)], 41.0).unwrap();
        assert!(near(l.stretch, stretch, 1e-4), "{aspect}: {l:?}");
        assert_eq!(
            (l.vertical, l.horizontal, l.shear),
            (0.0, 0.0, 0.0),
            "{aspect}: {l:?}"
        );
    }
    // One tilt at its end is within the stretch's reach on any
    // lens, a quarter on a wide one, where Lightroom's is nearly a
    // camera's turn, and most of the way to doubling on a normal
    // one.
    let l = at(&[("Vertical", "100")], 24.0).unwrap();
    assert!(
        near(l.vertical, -18.408, 0.001) && near(l.stretch, -24.253, 0.001),
        "{l:?}"
    );
    let l = at(&[("Vertical", "100")], 41.0).unwrap();
    assert!(near(l.stretch, -92.870, 0.001), "{l:?}");
    let l = at(&[("Horizontal", "100")], 50.0).unwrap();
    assert!(near(l.stretch, 130.926, 0.001), "{l:?}");
    // Both at their ends are past it.
    let both = [("Vertical", "100"), ("Horizontal", "100")];
    assert_eq!(at(&both, 50.0), Err(NotPlaced::PastSliders));
}

#[test]
fn sliders_that_tilt_nothing_are_read_with_no_tilt() {
    // Off center a tilt changes the aspect locally, and a fit of a
    // turn and tilts took an Aspect under an offset for a tilt
    // Lightroom never made. Read off whole it is a stretch, and no
    // tilt at all.
    let size = (6000.0, 4000.0);
    let f = frame(size, Orientation::Normal);
    let crop = Crop {
        left: 0.1,
        top: 0.1,
        right: 0.9,
        bottom: 0.9,
        angle: 0.0,
    };
    for set in [
        &[("Aspect", "-10"), ("X", "50")][..],
        &[("Aspect", "-5"), ("X", "100")],
        &[("Aspect", "-50"), ("X", "50")],
        &[("Aspect", "10"), ("Y", "-40"), ("Rotate", "3")],
    ] {
        let m = sliders(set, size, None);
        let l = place_transform(&f, &m).unwrap().perspective;
        assert_eq!((l.vertical, l.horizontal), (0.0, 0.0), "{set:?}");
        assert!(l.stretch != 0.0, "{set:?}");
        let p = place_through(&crop, false, &f, &m).unwrap();
        assert_eq!(tilts(&p), (0.0, 0.0), "{set:?}");
        assert!(skew(&p).0 != 0.0, "{set:?}");
    }
}

#[test]
fn a_crop_over_an_upright_frames_one_picture_however_the_file_stands() {
    let frames = guided();
    let (m, crop, _, f) = &frames[2];
    let level = place_through(crop, false, f, m).unwrap();
    // The same file tagged each way, shown as its tag says.
    for tag in [
        Orientation::Normal,
        Orientation::Rotate90,
        Orientation::Rotate180,
        Orientation::Rotate270,
    ] {
        let f = Frame {
            tag,
            lightroom: None,
            ..*f
        };
        let p = place_through(crop, false, &f, m).unwrap();
        assert_eq!((p.turns, p.drawn_in), (0, false), "{tag:?}");
        assert!(near(p.angle, level.angle, 1e-3), "{tag:?}: {p:?}");
        let apart = corners_apart(&p, crop, m, &f);
        assert!(apart < 0.1, "{tag:?}: {apart}");
    }
    // Turned in Lightroom, or turned here and not there: the edit's
    // quarter turns stand it as Lightroom does, and the tilts turn
    // with it.
    for (tag, turn, lightroom, turns) in [
        (Orientation::Normal, 0, Orientation::Rotate90, 3),
        (Orientation::Rotate270, 0, Orientation::Normal, 3),
        (Orientation::Normal, 1, Orientation::Normal, 1),
        (Orientation::Rotate90, 2, Orientation::Rotate180, 1),
    ] {
        let f = Frame {
            tag,
            turn,
            lightroom: Some(lightroom),
            ..*f
        };
        let p = place_through(crop, false, &f, m).unwrap();
        assert_eq!((p.turns, p.drawn_in), (turns, false), "{tag:?} {turn}");
        assert!(near(p.angle, level.angle, 1e-3), "{tag:?} {turn}: {p:?}");
        let apart = corners_apart(&p, crop, m, &f);
        assert!(apart < 0.1, "{tag:?} {turn}: {apart}");
    }
    // Mirrored by its tag and shown so in Lightroom too: the turn
    // goes the other way round.
    let f = Frame {
        tag: Orientation::FlipHorizontal,
        lightroom: Some(Orientation::FlipHorizontal),
        ..*f
    };
    let p = place_through(crop, false, &f, m).unwrap();
    assert!(near(p.angle, -level.angle, 1e-3), "{p:?}");
    assert!(corners_apart(&p, crop, m, &f) < 0.1);
    // Mirrored in Lightroom alone: not carried, as a crop is not.
    let f = Frame {
        tag: Orientation::Normal,
        lightroom: Some(Orientation::FlipHorizontal),
        ..f
    };
    assert_eq!(place_through(crop, false, &f, m), Err(NotPlaced::Mirrored));
    assert_eq!(place_transform(&f, m), Err(NotPlaced::Mirrored));
    // A frame of no size.
    let f = frame((0.0, 0.0), Orientation::Normal);
    assert_eq!(place_through(crop, false, &f, m), Err(NotPlaced::NoSize));
}

#[test]
fn an_upright_past_the_sliders_or_not_of_our_kind_is_refused() {
    let size = (6000.0, 4000.0);
    let f = frame(size, Orientation::Normal);
    let crop = Crop {
        left: 0.4,
        top: 0.4,
        right: 0.6,
        bottom: 0.6,
        angle: 0.0,
    };
    // A tilt of 43, three past the slider's end; a turn of 50.
    let m = as_lightroom_keeps(0.0, 43.0, 0.0, size);
    assert_eq!(
        place_through(&crop, false, &f, &m),
        Err(NotPlaced::PastSliders)
    );
    assert_eq!(place_transform(&f, &m), Err(NotPlaced::PastSliders));
    let m = as_lightroom_keeps(0.0, 0.0, -43.0, size);
    assert_eq!(
        place_through(&crop, false, &f, &m),
        Err(NotPlaced::PastSliders)
    );
    let m = as_lightroom_keeps(50.0, 0.0, 0.0, size);
    assert_eq!(
        place_through(&crop, false, &f, &m),
        Err(NotPlaced::PastSliders)
    );
    // At the sliders' ends it is carried.
    let m = as_lightroom_keeps(0.0, 39.5, 0.0, size);
    let p = place_through(&crop, false, &f, &m).unwrap();
    assert!(near(p.perspective.unwrap().vertical, 39.5, 1e-3), "{p:?}");
    // One axis stretched by three tenths is a stretch of thirty,
    // and Lightroom's frame, which shows the picture's left end,
    // the crop.
    let m = [[1.3, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
    let p = place_through(&crop, false, &f, &m).unwrap();
    assert_eq!((p.angle, tilts(&p)), (0.0, (0.0, 0.0)), "{p:?}");
    assert!(near(skew(&p).0, 30.0, 1e-4) && skew(&p).1 == 0.0, "{p:?}");
    let c = p.crop;
    assert!(near(c.x, 0.25, 1e-5) && near(c.w, 0.2, 1e-5), "{c:?}");
    assert!(near(c.y, 0.4, 1e-5) && near(c.h, 0.2, 1e-5), "{c:?}");
    let l = place_transform(&f, &m).unwrap();
    assert!(near(l.perspective.stretch, 30.0, 1e-4), "{l:?}");
    let (c, _, _) = l.frame.unwrap();
    assert!(near(c.x, -0.15, 1e-5) && near(c.w, 1.0, 1e-5), "{c:?}");
    // Drawn out to 2.6 times, either way, it is past the slider's
    // end, and so is each axis leaning toward the other by four
    // tenths.
    for m in [
        [[2.6, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
        [[1.0, 0.0, 0.0], [0.0, 2.6, 0.0], [0.0, 0.0, 1.0]],
        [[1.0, 0.4, -0.2], [0.4, 1.0, -0.2], [0.0, 0.0, 1.0]],
    ] {
        assert_eq!(
            place_through(&crop, false, &f, &m),
            Err(NotPlaced::PastSliders),
            "{m:?}"
        );
        assert_eq!(place_transform(&f, &m), Err(NotPlaced::PastSliders));
    }
    // One that mirrors the picture is none of ours.
    let m = [[-1.0, 0.0, 1.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
    assert_eq!(place_through(&crop, false, &f, &m), Err(NotPlaced::PoorFit));
    assert_eq!(place_transform(&f, &m), Err(NotPlaced::PoorFit));
}

#[test]
fn a_stretch_and_a_shear_stand_with_the_picture_however_the_file_stands() {
    // The tester's sliders, a fifth of a stretch and three degrees
    // of shear, under a crop of the middle: the same rectangle of
    // the file whichever way the file is tagged, turned here, or
    // turned in Lightroom. On a plane that stands a quarter turn
    // round from the file the stretch is the other way and the
    // shear leans the other way.
    let size = (6000.0, 4000.0);
    let m = sliders(
        &[("Horizontal", "-56"), ("Vertical", "16"), ("Scale", "114")],
        size,
        Some(41.0),
    );
    let crop = Crop {
        left: 0.3,
        top: 0.3,
        right: 0.7,
        bottom: 0.7,
        angle: 0.0,
    };
    let level = place_through(&crop, false, &frame(size, Orientation::Normal), &m).unwrap();
    let (stretch, shear) = skew(&level);
    assert!(near(stretch, 21.059, 0.001) && near(shear, 3.098, 0.001));
    for (tag, turn, lightroom, turns) in [
        (Orientation::Rotate90, 0, None, 0),
        (Orientation::Rotate180, 0, None, 0),
        (Orientation::Rotate270, 0, None, 0),
        (Orientation::Normal, 0, Some(Orientation::Rotate90), 3),
        (Orientation::Rotate270, 0, Some(Orientation::Normal), 3),
        (Orientation::Normal, 1, Some(Orientation::Normal), 1),
        (Orientation::Rotate90, 2, Some(Orientation::Rotate180), 1),
        (Orientation::Normal, 0, Some(Orientation::Rotate180), 2),
    ] {
        let f = Frame {
            size,
            catalog: None,
            tag,
            turn,
            lightroom,
        };
        let said = format!("{tag:?} {turn} {lightroom:?}");
        let p = place_through(&crop, false, &f, &m).unwrap();
        assert_eq!((p.turns, p.drawn_in), (turns, false), "{said}");
        let apart = corners_apart(&p, &crop, &m, &f);
        assert!(apart < 0.05, "{said}: {apart}");
        // The plane is the picture as shown, turned by the edit.
        let shown = tag.turned(i32::from(turn));
        let sign = if swaps(shown) != (turns % 2 == 1) {
            -1.0
        } else {
            1.0
        };
        let (s, c) = skew(&p);
        assert!(
            near(s, sign * stretch, 1e-3) && near(c, sign * shear, 1e-3),
            "{said}: {p:?}"
        );
    }
}

fn settings(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
    pairs
        .iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect()
}

/// Settings of the third Guided frame: its Upright, and the crop
/// Lightroom drew over it first.
fn guided_settings() -> [(&'static str, &'static str); 6] {
    [
        ("CropTop", "0.141567"),
        ("CropRight", "0.914771"),
        ("CropBottom", "0.872578"),
        ("PerspectiveUpright", "5"),
        ("UprightTransform_5", GUIDED[2].transform),
        ("PerspectiveScale", "100"),
    ]
}

/// `words` laid onto an edit already tilted 3 on a file of the
/// third Guided frame's size, or on one that says none: what became
/// of the crop and the Transform, and the geometry.
fn lay(words: &BTreeMap<String, String>, sized: bool) -> ((Cropped, Transformed), Geometry) {
    let stance = Stance {
        orientation: Orientation::Normal,
        size: Some((7728, 5152)),
        mosaic: None,
    };
    let mut edit = Edit::default();
    edit.geometry.vertical = 3.0;
    let did = crop_and_transform_onto(
        &mut edit,
        sized.then_some(&stance),
        words,
        Some((7728.0, 5152.0)),
        None,
        None,
        0,
    );
    (did, edit.geometry)
}

/// A crop past the turned picture stays held on it, and is said to
/// be drawn in, unless Lightroom's own Constrain Crop was off
/// (`CropConstrainToWarp` 0): then it is carried past the edge as
/// Lightroom had it. A crop on the picture is the same either way.
#[test]
fn a_crop_past_the_edge_is_let_past_only_where_lightroom_did() {
    let words = |angle: &str, warp: Option<&str>| {
        let mut w: BTreeMap<String, String> = [
            ("CropLeft", "0"),
            ("CropTop", "0"),
            ("CropRight", "1"),
            ("CropBottom", "1"),
            ("CropAngle", angle),
        ]
        .into_iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect();
        if let Some(v) = warp {
            w.insert("CropConstrainToWarp".into(), v.into());
        }
        w
    };
    let (sw, sh) = (7728.0, 5152.0);
    // Onto an edit with no perspective of its own.
    let lay = |words: &BTreeMap<String, String>| {
        let stance = Stance {
            orientation: Orientation::Normal,
            size: Some((7728, 5152)),
            mosaic: None,
        };
        let mut edit = Edit::default();
        let did = crop_and_transform_onto(&mut edit, Some(&stance), words, None, None, None, 0);
        (did, edit.geometry)
    };
    // Ticked, Lightroom held it: what is past the edge is drawn in.
    let ((cropped, _), g) = lay(&words("5", Some("1")));
    let held = Cropped::Carried {
        drawn_in: true,
        past_edge: false,
    };
    assert_eq!(cropped, held);
    assert!(!cropped.past_edge());
    assert!(!g.past_edge && g.fits(&g.crop.unwrap(), sw, sh));
    // Unticked is a 0 in a sidecar and no key in a catalog.
    for free in [None, Some("0")] {
        let ((cropped, _), g) = lay(&words("5", free));
        let past = Cropped::Carried {
            drawn_in: false,
            past_edge: true,
        };
        assert_eq!(cropped, past, "{free:?}");
        assert!(cropped.past_edge(), "{free:?}");
        let c = g.crop.unwrap();
        assert!(g.past_edge && !g.fits(&c, sw, sh) && g.holds(&c, sw, sh));
        assert!(c.x < 0.0 && c.w > 1.0, "{free:?} {c:?}");
    }
    // On the picture, the switch stays off whatever Lightroom's was.
    let mut on = words("0", Some("0"));
    on.insert("CropRight".into(), "0.5".into());
    let ((cropped, _), g) = lay(&on);
    assert_eq!(cropped, ON);
    assert!(!cropped.past_edge() && !g.past_edge);
}

/// The copies of the chart a32__Vp060 in the test catalogue, by the
/// settings the catalog keeps of them: Constrain Crop ticked, which
/// it writes as a 1, and unticked again with the crop left where the
/// tick had put it, which it writes as no key at all. Lightroom
/// exports the two alike, 1572 by 1048 of the 1800 by 1200.
#[test]
fn a_crop_the_catalog_holds_on_the_picture_comes_the_same_ticked_or_not() {
    let lay = |pairs: &[(&str, &str)]| {
        let stance = Stance {
            orientation: Orientation::Normal,
            size: Some((1800, 1200)),
            mosaic: None,
        };
        let mut edit = Edit::default();
        let did = crop_and_transform_onto(
            &mut edit,
            Some(&stance),
            &settings(pairs),
            Some((1800.0, 1200.0)),
            None,
            Some(35.0),
            0,
        );
        (did, edit.geometry)
    };
    let ticked = [
        ("PerspectiveVertical", "60"),
        ("CropLeft", "0.063344"),
        ("CropTop", "0.126687"),
        ("CropRight", "0.936656"),
        ("CropConstrainToWarp", "1"),
    ];
    // With no crop over it Lightroom exports the whole frame, blank
    // corners and all.
    let (did, g) = lay(&ticked[..1]);
    assert_eq!(did, (Cropped::WholePastEdge, Transformed::Carried));
    assert!(did.0.past_edge());
    let c = g.crop.unwrap();
    assert!(g.past_edge && !g.fits(&c, 1800.0, 1200.0), "{g:?}");
    assert!(
        near(c.w * 1800.0, 1800.0, 0.5) && near(c.h * 1200.0, 1200.0, 0.5),
        "{c:?}"
    );
    let (held, unticked) = (lay(&ticked), lay(&ticked[..4]));
    assert_eq!(held, unticked);
    let (did, g) = held;
    assert_eq!(did, (ON, Transformed::Carried));
    let c = g.crop.unwrap();
    assert!(!g.past_edge && g.fits(&c, 1800.0, 1200.0));
    assert!(
        near(c.w * 1800.0, 1572.0, 0.5) && near(c.h * 1200.0, 1048.0, 0.5),
        "{c:?}"
    );
}

#[test]
fn settings_with_a_transform_lay_their_crop_through_it() {
    let cropped = guided_settings();
    // Both carried: the crop, and the turn and the perspective it
    // stands in.
    let (did, g) = lay(&settings(&cropped), true);
    assert_eq!(did, (ON, Transformed::Carried));
    assert!(
        near(g.angle, -1.125, 0.001) && near(g.vertical, 0.666, 0.001),
        "{g:?}"
    );
    assert!(
        near(g.horizontal, 0.966, 0.001) && g.crop.is_some(),
        "{g:?}"
    );
    assert!(g.stretch == 0.0 && near(g.shear, -0.124, 0.001), "{g:?}");
    // The Upright alone: Lightroom's settings hold no crop, and
    // its whole frame, which lies on the picture, is ours.
    let (did, alone) = lay(&settings(&cropped[3..]), true);
    assert_eq!(did, (Cropped::None, Transformed::Carried));
    assert_eq!(
        (alone.angle, alone.vertical, alone.horizontal),
        (g.angle, g.vertical, g.horizontal)
    );
    assert_eq!((alone.stretch, alone.shear), (g.stretch, g.shear));
    assert!(alone.crop.is_some_and(|c| near(c.w, 0.9658, 0.001)));
    // A Transform slider over it: the two are one transform, the
    // frame under a Scale of 114 the smaller by as much, the turn
    // and the perspective the same.
    let mut words = settings(&cropped[3..]);
    words.insert("PerspectiveScale".into(), "114".into());
    let (did, g) = lay(&words, true);
    assert_eq!(did, (Cropped::None, Transformed::Carried));
    assert!(
        near(g.angle, alone.angle, 1e-4) && near(g.vertical, alone.vertical, 1e-4),
        "{g:?}"
    );
    assert!(
        near(g.stretch, alone.stretch, 1e-4) && near(g.shear, alone.shear, 1e-4),
        "{g:?}"
    );
    assert!(
        g.crop.is_some_and(|c| near(c.w, 0.9659 / 1.14, 0.0005)),
        "{g:?}"
    );
    // The sliders with no Upright under them are a Transform too.
    let mut words = settings(&cropped[..3]);
    words.insert("PerspectiveScale".into(), "114".into());
    assert_eq!(lay(&words, true).0, (ON, Transformed::Carried));
    // Settings with neither.
    assert_eq!(
        lay(&settings(&[("Exposure2012", "0.5")]), true).0,
        (Cropped::None, Transformed::None)
    );
}

#[test]
fn a_transform_not_carried_leaves_the_crop_laid_without_it() {
    let cropped = guided_settings();
    let carried = ON;
    // A slider that does not read holds the Upright back with it:
    // the crop is laid as with none, the edit's tilt as it was.
    let mut words = settings(&cropped);
    words.insert("PerspectiveScale".into(), "1140".into());
    let (did, g) = lay(&words, true);
    let unread = "its Transform sliders do not read";
    assert_eq!(did, (carried.clone(), Transformed::Not(unread.into())));
    assert_eq!((g.angle, g.vertical, g.horizontal), (0.0, 3.0, 0.0));
    // An Upright past the sliders is named for it, and one that
    // mirrors the picture.
    for (transform, why) in [
        (
            "2.6,0,0,0,1,0,0,0,1",
            "its Transform is past what the sliders reach",
        ),
        (
            "-1,0,1,0,1,0,0,0,1",
            "its Transform can't be made with the sliders",
        ),
    ] {
        let mut words = settings(&cropped);
        words.insert("UprightTransform_5".into(), transform.into());
        let (did, g) = lay(&words, true);
        assert_eq!(did, (carried.clone(), Transformed::Not(why.into())));
        assert_eq!((g.angle, g.vertical, g.stretch), (0.0, 3.0, 0.0));
    }
    // A file that says no size carries neither, with a crop or
    // with none.
    let no_size = "its file says no size";
    let (did, g) = lay(&settings(&cropped), false);
    assert_eq!(
        did,
        (
            Cropped::Not(no_size.into()),
            Transformed::Not(no_size.into())
        )
    );
    assert_eq!(g.vertical, 3.0);
    assert_eq!(
        lay(&settings(&cropped[3..]), false).0,
        (Cropped::None, Transformed::Not(no_size.into()))
    );
    // Nor does a crop that does not read.
    let mut words = settings(&cropped);
    words.insert("CropAngle".into(), "nan".into());
    let unread = "its crop does not read";
    assert_eq!(
        lay(&words, true).0,
        (Cropped::Not(unread.into()), Transformed::Not(unread.into()))
    );
}
