//! A phone's DNG under its own render against the phone's own picture
//! of the same frame: local, ignored, and reading only a folder the
//! environment names, so nothing of the frames is in the repository.
//! The own render is the file's tone (its gain table map, its tone
//! curve, its `BaselineExposure`) and its profile's color where it
//! carries one: the `ProfileHueSatMap` and the `ProfileLookTable`
//! (`Profile::from_frame`) of a Pixel's DNG.
//!
//! `GREYCARD_OWN_RENDER_FRAMES` names a folder of DNGs, each beside
//! the phone's JPEG of the same frame, paired by name: the stem, less
//! any leading `NN-`, the same. Each DNG is exported as a new edit of it
//! opens (the file's own render on) and as before (off), and measured
//! against the JPEG as the issue's measurement does: both in linear
//! sRGB, the JPEG through Display P3 where its profile says so, reduced
//! to 512 pixels on the long edge, a 3% border left out; the brightness
//! the median log2 ratio of luminance where both are between black and
//! white, and the color the mean CIEDE2000 once that brightness is
//! taken out. The frames come from one camera's own two pictures, near
//! aligned already (the measurement's affine fit moved them a tenth of
//! a pixel at most), so no fit is made here.
//!
//! `cargo test -p greycard-engine --lib own_render -- --ignored --nocapture`

use std::path::{Path, PathBuf};

use greycard_edit::Edit;
use greycard_render::export;

use crate::worker::FrameDevelop;

const FRAMES: &str = "GREYCARD_OWN_RENDER_FRAMES";
const LONG: usize = 512;

/// A picture in linear sRGB, rows of RGB.
struct Lin {
    w: usize,
    h: usize,
    px: Vec<[f64; 3]>,
}

fn to_linear(v: f64) -> f64 {
    if v <= 0.04045 {
        v / 12.92
    } else {
        ((v + 0.055) / 1.055).powf(2.4)
    }
}

/// Rec. 2020 to sRGB, both linear and D65.
const REC2020_TO_SRGB: [[f64; 3]; 3] = [
    [1.660_491, -0.587_641, -0.072_850],
    [-0.124_550, 1.132_900, -0.008_349],
    [-0.018_151, -0.100_579, 1.118_730],
];

/// Display P3 to sRGB, both linear and D65.
const P3_TO_SRGB: [[f64; 3]; 3] = [
    [1.224_940_2, -0.224_940_2, 0.0],
    [-0.042_056_9, 1.042_056_9, 0.0],
    [-0.019_637_6, -0.078_636_1, 1.098_273_7],
];

fn mul(m: &[[f64; 3]; 3], c: [f64; 3]) -> [f64; 3] {
    m.map(|r| r[0] * c[0] + r[1] * c[1] + r[2] * c[2])
}

/// The phone's JPEG in linear sRGB: through Display P3 where its ICC
/// profile names it, as sRGB otherwise.
fn phone(path: &Path) -> Lin {
    use image::ImageDecoder;
    let reader = std::io::BufReader::new(std::fs::File::open(path).unwrap());
    let mut decoder = image::codecs::jpeg::JpegDecoder::new(reader).unwrap();
    let icc = decoder.icc_profile().ok().flatten().unwrap_or_default();
    let p3 = icc.windows(10).any(|w| w == b"Display P3");
    let rgb = image::DynamicImage::from_decoder(decoder)
        .unwrap()
        .into_rgb8();
    let (w, h) = (rgb.width() as usize, rgb.height() as usize);
    let px = rgb
        .pixels()
        .map(|p| {
            let c = p.0.map(|v| to_linear(f64::from(v) / 255.0));
            if p3 { mul(&P3_TO_SRGB, c) } else { c }
        })
        .collect();
    Lin { w, h, px }
}

/// An export of ours, 16-bit, in linear sRGB: through Display P3 for
/// an export into it.
fn ours(r: &export::Rendered, p3: bool) -> Lin {
    let export::Pixels::Sixteen(p) = &r.pixels else {
        panic!("a 16-bit export")
    };
    let px = p
        .as_chunks::<3>()
        .0
        .iter()
        .map(|c| {
            let c = [0, 1, 2].map(|k| to_linear(f64::from(c[k]) / 65535.0));
            if p3 { mul(&P3_TO_SRGB, c) } else { c }
        })
        .collect();
    Lin {
        w: r.width as usize,
        h: r.height as usize,
        px,
    }
}

/// `p` reduced to `w` by `h` by area, each source pixel weighed by how
/// much of it a target pixel covers: OpenCV's `INTER_AREA` for a
/// reduction, which the measurement resizes with.
fn reduced(p: &Lin, w: usize, h: usize) -> Lin {
    // One axis: for each target index, the source indices and weights.
    let spans = |from: usize, to: usize| -> Vec<Vec<(usize, f64)>> {
        let scale = from as f64 / to as f64;
        (0..to)
            .map(|t| {
                let (a, b) = (t as f64 * scale, (t + 1) as f64 * scale);
                (a.floor() as usize..(b.ceil() as usize).min(from))
                    .map(|s| {
                        let cover = (b.min(s as f64 + 1.0) - a.max(s as f64)).max(0.0);
                        (s, cover / scale)
                    })
                    .collect()
            })
            .collect()
    };
    let (xs, ys) = (spans(p.w, w), spans(p.h, h));
    let mut rows = vec![[0.0; 3]; w * p.h];
    for y in 0..p.h {
        for (tx, span) in xs.iter().enumerate() {
            let mut acc = [0.0; 3];
            for &(sx, k) in span {
                for c in 0..3 {
                    acc[c] += p.px[y * p.w + sx][c] * k;
                }
            }
            rows[y * w + tx] = acc;
        }
    }
    let mut px = vec![[0.0; 3]; w * h];
    for (ty, span) in ys.iter().enumerate() {
        for x in 0..w {
            let mut acc = [0.0; 3];
            for &(sy, k) in span {
                for c in 0..3 {
                    acc[c] += rows[sy * w + x][c] * k;
                }
            }
            px[ty * w + x] = acc;
        }
    }
    Lin { w, h, px }
}

fn luminance(c: [f64; 3]) -> f64 {
    0.212_639 * c[0] + 0.715_169 * c[1] + 0.072_192 * c[2]
}

fn lab(c: [f64; 3]) -> [f64; 3] {
    let c = c.map(|v| v.clamp(0.0, 1.0));
    let xyz = [
        0.412_391 * c[0] + 0.357_584 * c[1] + 0.180_481 * c[2],
        0.212_639 * c[0] + 0.715_169 * c[1] + 0.072_192 * c[2],
        0.019_331 * c[0] + 0.119_195 * c[1] + 0.950_532 * c[2],
    ];
    let white = [0.950_456, 1.0, 1.089_058];
    let f = |t: f64| {
        let d: f64 = 6.0 / 29.0;
        if t > d * d * d {
            t.cbrt()
        } else {
            t / (3.0 * d * d) + 4.0 / 29.0
        }
    };
    let [fx, fy, fz] = [0, 1, 2].map(|k| f(xyz[k] / white[k]));
    [116.0 * fy - 16.0, 500.0 * (fx - fy), 200.0 * (fy - fz)]
}

/// CIEDE2000, as the measurement script computes it.
fn de2000(l1: [f64; 3], l2: [f64; 3]) -> f64 {
    let (c1, c2) = (l1[1].hypot(l1[2]), l2[1].hypot(l2[2]));
    let cm = (c1 + c2) / 2.0;
    let g = 0.5 * (1.0 - (cm.powi(7) / (cm.powi(7) + 25f64.powi(7))).sqrt());
    let (a1, a2) = ((1.0 + g) * l1[1], (1.0 + g) * l2[1]);
    let (c1, c2) = (a1.hypot(l1[2]), a2.hypot(l2[2]));
    let hue = |b: f64, a: f64| l_deg(b.atan2(a)).rem_euclid(360.0);
    let (h1, h2) = (hue(l1[2], a1), hue(l2[2], a2));
    let dl = l2[0] - l1[0];
    let dc = c2 - c1;
    let mut dh = h2 - h1;
    if c1 * c2 == 0.0 {
        dh = 0.0;
    } else if dh > 180.0 {
        dh -= 360.0;
    } else if dh < -180.0 {
        dh += 360.0;
    }
    let dhh = 2.0 * (c1 * c2).sqrt() * (dh / 2.0).to_radians().sin();
    let lm = (l1[0] + l2[0]) / 2.0;
    let cmp = (c1 + c2) / 2.0;
    let hs = h1 + h2;
    let hm = if c1 * c2 == 0.0 {
        hs
    } else if (h1 - h2).abs() <= 180.0 {
        hs / 2.0
    } else if hs < 360.0 {
        (hs + 360.0) / 2.0
    } else {
        (hs - 360.0) / 2.0
    };
    let cos = |d: f64| d.to_radians().cos();
    let t = 1.0 - 0.17 * cos(hm - 30.0) + 0.24 * cos(2.0 * hm) + 0.32 * cos(3.0 * hm + 6.0)
        - 0.20 * cos(4.0 * hm - 63.0);
    let theta = 30.0 * (-((hm - 275.0) / 25.0).powi(2)).exp();
    let rc = 2.0 * (cmp.powi(7) / (cmp.powi(7) + 25f64.powi(7))).sqrt();
    let sl = 1.0 + 0.015 * (lm - 50.0).powi(2) / (20.0 + (lm - 50.0).powi(2)).sqrt();
    let sc = 1.0 + 0.045 * cmp;
    let sh = 1.0 + 0.015 * cmp * t;
    let rt = -(2.0 * theta).to_radians().sin() * rc;
    ((dl / sl).powi(2) + (dc / sc).powi(2) + (dhh / sh).powi(2) + rt * (dc / sc) * (dhh / sh))
        .sqrt()
}

fn l_deg(r: f64) -> f64 {
    r.to_degrees()
}

/// The brightness ours is off the phone's, stops, and the mean ΔE00
/// with that taken out.
fn measure(ours: &Lin, phone: &Lin) -> (f64, f64) {
    let (w, h) = (ours.w.min(phone.w), ours.h.min(phone.h));
    let m = (0.03 * w.max(h) as f64) as usize;
    let valid = |x: usize, y: usize| x >= m && y >= m && x < w - m && y < h - m;
    let at = |p: &Lin, x: usize, y: usize| p.px[y * p.w + x];
    let mut evs = Vec::new();
    for y in 0..h {
        for x in 0..w {
            let (yo, yp) = (luminance(at(ours, x, y)), luminance(at(phone, x, y)));
            if valid(x, y) && yo > 0.002 && yp > 0.002 && yo < 0.97 && yp < 0.97 {
                evs.push((yo / yp).log2());
            }
        }
    }
    evs.sort_by(f64::total_cmp);
    let ev = evs[evs.len() / 2];
    let scale = (-ev).exp2();
    let (mut sum, mut n) = (0.0, 0.0);
    for y in 0..h {
        for x in 0..w {
            if valid(x, y) {
                let o = at(ours, x, y).map(|v| v.max(0.0) * scale);
                sum += de2000(lab(o), lab(at(phone, x, y)));
                n += 1.0;
            }
        }
    }
    (ev, sum / n)
}

/// The JPEG beside `dng` of the same frame: the same stem less any
/// leading `NN-`.
fn pair(dir: &Path, dng: &Path) -> Option<PathBuf> {
    let bare = |p: &Path| {
        let stem = p.file_stem()?.to_str()?.to_string();
        Some(match stem.split_once('-') {
            Some((n, rest)) if n.chars().all(|c| c.is_ascii_digit()) => rest.to_string(),
            _ => stem,
        })
    };
    let want = bare(dng)?;
    std::fs::read_dir(dir)
        .ok()?
        .flatten()
        .map(|e| e.path())
        .find(|p| {
            p.extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| e.eq_ignore_ascii_case("jpeg") || e.eq_ignore_ascii_case("jpg"))
                && bare(p).as_deref() == Some(want.as_str())
        })
}

/// The issue's reference render of a phone's DNG, by the formula its
/// measurement script renders the file's tone with (`dng_render`): our
/// develop of the frame under the default edit (no map, the develop's
/// scale) in linear ProPhoto, exposed by the file's `BaselineExposure`
/// where that is over zero and held under that exposure's white, times
/// the map's gain at the pixel's middle, clipped at white, through the
/// file's tone curve with its points joined straight and the middle
/// channel kept between the other two, into linear sRGB clipped at
/// white. What the test holds our own render to.
fn reference_of(path: &Path, w: usize, h: usize) -> Lin {
    let (frame, _) = greycard_core::decode::RawlerDecoder
        .decode_path_with_metadata(path)
        .unwrap();
    let map = frame.dng.gain_table.clone().expect("a gain table map");
    let curve = frame.own_curve().expect("a tone curve");
    let exposure = frame.dng.baseline_exposure.unwrap_or(0.0).max(0.0).exp2();
    let points = curve.points();
    let straight = |x: f32| {
        let x = x.clamp(points[0][0], points[points.len() - 1][0]);
        let i = points
            .partition_point(|p| p[0] < x)
            .clamp(1, points.len() - 1);
        let ([x0, y0], [x1, y1]) = (points[i - 1], points[i]);
        if x1 > x0 {
            y0 + (y1 - y0) * (x - x0) / (x1 - x0)
        } else {
            y1
        }
    };
    let d = FrameDevelop::develop(path, &Edit::default(), None).unwrap();
    let image = d.image();
    let (iw, ih) = (image.width, image.height);
    let (to_pro, from_pro) = greycard_core::color::prophoto_matrices();
    let row = |m: &[[f32; 3]; 3], c: [f32; 3]| m.map(|r| r[0] * c[0] + r[1] * c[1] + r[2] * c[2]);
    let px = image
        .data
        .as_chunks::<3>()
        .0
        .iter()
        .enumerate()
        .map(|(i, c)| {
            let (x, y) = (i % iw, i / iw);
            let pro = row(&to_pro, *c).map(|v| (v * exposure).clamp(0.0, exposure));
            let gain = map.gain(
                pro,
                (x as f32 + 0.5) / iw as f32,
                (y as f32 + 0.5) / ih as f32,
            );
            let p = pro.map(|v| (v * gain).clamp(0.0, 1.0));
            let mut order = [0, 1, 2];
            order.sort_by(|&a, &b| p[b].total_cmp(&p[a]));
            let [hi, mid, lo] = order;
            let (fhi, flo) = (straight(p[hi]), straight(p[lo]));
            let mut t = [0.0; 3];
            t[hi] = fhi;
            t[lo] = flo;
            t[mid] = if p[hi] > p[lo] {
                flo + (fhi - flo) * (p[mid] - p[lo]) / (p[hi] - p[lo])
            } else {
                straight(p[mid])
            };
            let lin = row(&from_pro, t).map(f64::from);
            mul(&REC2020_TO_SRGB, lin).map(|v| v.clamp(0.0, 1.0))
        })
        .collect();
    reduced(&Lin { w: iw, h: ih, px }, w, h)
}

fn export_of(path: &Path, edit: &Edit, space: export::Space) -> Lin {
    let settings = export::Settings {
        format: export::Format::Tiff,
        space: space.into(),
        sharpen: export::Sharpen::Off,
        dither: false,
        long_edge: Some(2048),
        ..export::Settings::default()
    };
    let mut d = FrameDevelop::develop(path, edit, None).unwrap();
    ours(
        &d.finish(edit, &settings).unwrap(),
        space == export::Space::DisplayP3,
    )
}

/// Each phone's DNG, opened as a new edit opens it, at the phone's
/// brightness within 0.15 stops, and its color off the phone's picture
/// by no more than the issue's reference render of the file's tone
/// ([`reference_of`]) is, measured here the same way, and 0.05 over.
/// The bound is the reference and not a fixed ΔE: what is left between
/// the file's tone and the phone's picture (the phone's own color, its
/// own sharpening, the two pictures' small misregistration) is in both,
/// and the issue's script, aligning by an affine fit and decoding the
/// JPEG through lcms at 8 bits, measured its reference lower than the
/// same formula measures here.
#[test]
#[ignore = "reads the frames a local folder holds"]
fn a_phones_dng_opens_with_its_files_tone() {
    let dir = PathBuf::from(std::env::var_os(FRAMES).unwrap_or_else(|| panic!("set {FRAMES}")));
    let mut dngs: Vec<PathBuf> = std::fs::read_dir(&dir)
        .unwrap()
        .flatten()
        .map(|e| e.path())
        .filter(|p| greycard_core::decode::may_be_dng(p))
        .collect();
    dngs.sort();
    let mut failed = Vec::new();
    for (i, dng) in dngs.iter().enumerate() {
        let Some(jpeg) = pair(&dir, dng) else {
            continue;
        };
        let new = greycard_edit_io::on_disk::frame_start(dng).start(Edit::default());
        assert!(new.wants_own_render(), "frame {i}: no own render offered");
        assert!(
            greycard_core::decode::probe_ends_path(dng)
                .unwrap()
                .own_render,
            "frame {i}: the head's ends say none"
        );
        let phone = phone(&jpeg);
        let s = LONG as f64 / phone.w.max(phone.h) as f64;
        let (w, h) = (
            (phone.w as f64 * s).round() as usize,
            (phone.h as f64 * s).round() as usize,
        );
        let phone = reduced(&phone, w, h);
        let (_, bound) = measure(&reference_of(dng, w, h), &phone);
        let mut said = format!("frame {i}: reference ΔE00 {bound:.3};");
        // Into sRGB, the export's default; and into Display P3, the
        // phone's own picture's space, which only the measure clips.
        for (name, edit, space) in [
            ("before", Edit::default(), export::Space::Srgb),
            ("own render", new.clone(), export::Space::Srgb),
            ("own render in P3", new, export::Space::DisplayP3),
        ] {
            let (ev, de) = measure(&reduced(&export_of(dng, &edit, space), w, h), &phone);
            said += &format!(" {name} EV {ev:+.3} ΔE00 {de:.3};");
            if name != "before" && (ev.abs() > 0.15 || de > bound + 0.05) {
                failed.push((i, name));
            }
        }
        println!("{said}");
    }
    assert!(
        failed.is_empty(),
        "frames off the phone's picture: {failed:?}"
    );
}

/// The mean luminance of `edit`'s export of the DNG `bytes`, linear.
fn mean_of(bytes: &[u8], edit: &Edit) -> f64 {
    let dir = crate::testing::scratch_dir("linear-own");
    let path = dir.join("frame.dng");
    std::fs::write(&path, bytes).unwrap();
    let p = export_of(&path, edit, export::Space::Srgb);
    crate::testing::remove_dir_retry(&dir);
    p.px.iter().map(|c| luminance(*c)).sum::<f64>() / p.px.len() as f64
}

/// A new edit of `bytes`, as the frame starts it.
fn new_edit(bytes: &[u8]) -> Edit {
    let dir = crate::testing::scratch_dir("linear-start");
    let path = dir.join("frame.dng");
    std::fs::write(&path, bytes).unwrap();
    let edit = greycard_edit_io::on_disk::frame_start(&path).start(Edit::default());
    crate::testing::remove_dir_retry(&dir);
    edit
}

/// A linear DNG with a gain table map, no tone curve, and a
/// `BaselineExposure` of 3.75, as a Galaxy's Expert RAW is: a new edit
/// opens it with its own render, its grey exposed by the file's 3.75
/// stops and toned by the default curve, where an edit made before (the
/// render off, as every edit of it was until the render was offered)
/// leaves it about three stops darker. The grey sits at mid grey under
/// the file's exposure (877 of 65535, 2^-3.75 of 0.18), so under its
/// own render it lands on the default curve at 0.18.
#[test]
fn a_map_without_a_curve_opens_at_the_files_exposure() {
    use greycard_core::testing::own_render::{Linear, linear_dng};
    let galaxy = linear_dng(Linear {
        level: 877,
        gain: Some(1.0),
        curve: false,
        baseline: Some(3.75),
    });
    let new = new_edit(&galaxy);
    assert_eq!(new.own_render, Some(true));
    let before = mean_of(&galaxy, &Edit::default());
    let after = mean_of(&galaxy, &new);
    let want = f64::from(greycard_core::tone_curve::ToneCurve::default_render().at(0.18));
    let (lifted, off) = ((after / before).log2(), (after / want).log2());
    println!("before {before:.5}, after {after:.5}, want {want:.5}: +{lifted:.2} EV, {off:+.3}");
    assert!(
        lifted > 2.5,
        "only {lifted:.2} stops over the edit made before"
    );
    assert!(off.abs() < 0.1, "{off:+.3} stops off the file's exposure");
}

/// A Galaxy's own layout (the raw in IFD 0 with its map and a
/// `BaselineExposure` of 3, a same-size preview its SubIFD, four gain
/// maps of one in `OpcodeList2`) starts with its own render, and its
/// grey, at 2^-3 of mid grey, lands on the default curve at 0.18:
/// the gain maps neither darken nor brighten it a second time.
#[test]
fn a_galaxys_layout_opens_at_the_files_exposure() {
    let galaxy = greycard_core::testing::own_render::galaxy_dng(1474, 1.0, 3.0);
    let new = new_edit(&galaxy);
    assert_eq!(new.own_render, Some(true));
    let (before, after) = (mean_of(&galaxy, &Edit::default()), mean_of(&galaxy, &new));
    let want = f64::from(greycard_core::tone_curve::ToneCurve::default_render().at(0.18));
    let off = (after / want).log2();
    println!("before {before:.5}, after {after:.5}, want {want:.5}: {off:+.3}");
    assert!((after / before).log2() > 2.0);
    assert!(off.abs() < 0.1, "{off:+.3} stops off the file's exposure");
}

/// A Galaxy's gain maps are applied exactly once: at half the level
/// with a gain of 2, the file is as bright as at the whole level with a
/// gain of one. With a gain of one at half the level it is well darker,
/// so the first check can fail.
#[test]
fn a_galaxys_gain_maps_are_applied_once() {
    use greycard_core::testing::own_render::galaxy_dng_with_gain_map;
    let mean = |level: u16, last: f32| {
        let galaxy = galaxy_dng_with_gain_map(level, 1.0, 3.0, last);
        let new = new_edit(&galaxy);
        assert_eq!(new.own_render, Some(true));
        mean_of(&galaxy, &new)
    };
    let (whole, lifted, half) = (mean(1474, 1.0), mean(737, 2.0), mean(737, 1.0));
    let (off, darker) = ((lifted / whole).log2(), (half / whole).log2());
    println!("whole {whole:.5}, lifted {lifted:.5} ({off:+.5}), half {half:.5} ({darker:+.3})");
    assert!(off.abs() < 0.001, "{off:+.5} stops off the whole level");
    assert!(darker < -1.0, "only {darker:+.3} stops with no gain");
}

/// A file with a map and a curve, and one with neither, start as they
/// did: the first with its own render on its own curve (a map of gain
/// one, so the curve at the file's mid grey), the second with none and
/// as the edit made before.
#[test]
fn a_map_with_a_curve_and_a_file_with_neither_are_as_they_were() {
    use greycard_core::testing::own_render::{Linear, linear_dng};
    let with = Linear {
        level: 877,
        gain: Some(1.0),
        curve: true,
        baseline: Some(3.75),
    };
    let both = linear_dng(with);
    let new = new_edit(&both);
    assert_eq!(new.own_render, Some(true));
    let curve =
        greycard_core::tone_curve::ToneCurve::new(&[[0.0, 0.0], [0.3, 0.55], [1.0, 1.0]]).unwrap();
    let off = (mean_of(&both, &new) / f64::from(curve.at(0.18))).log2();
    assert!(off.abs() < 0.1, "{off:+.3} stops off the file's own curve");
    let neither = linear_dng(Linear {
        gain: None,
        curve: false,
        ..with
    });
    let new = new_edit(&neither);
    assert_eq!(new.own_render, None);
    let lift = greycard_edit::baseline::NEUTRAL + 3.75 - greycard_edit::baseline::DEFAULT;
    assert!((new.lift.unwrap() - lift).abs() < 0.006, "{:?}", new.lift);
    let none = linear_dng(Linear {
        gain: None,
        curve: false,
        baseline: None,
        ..with
    });
    assert_eq!(new_edit(&none), Edit::default());
}

/// A phone's DNG that brings a look table with its render, one that
/// halves every value: a new edit opens it with the table on, its grey
/// on the file's curve at half of mid grey. An edit made before the render was read
/// develops it as the same file without the table, to the bit.
#[test]
fn a_files_look_table_goes_on_with_its_own_render() {
    use greycard_core::testing::own_render::{Linear, linear_dng, linear_dng_with, table_tags};
    let l = Linear {
        level: 877,
        gain: Some(1.0),
        curve: true,
        baseline: Some(3.75),
    };
    let mut look = greycard_core::dcp::HueSatMap::identity(4, 2, 2);
    for e in &mut look.data {
        e[2] = 0.5;
    }
    let (with, without) = (
        linear_dng_with(l, table_tags(&[], Some(&look))),
        linear_dng(l),
    );
    let new = new_edit(&with);
    assert_eq!(new.own_render, Some(true));
    let curve =
        greycard_core::tone_curve::ToneCurve::new(&[[0.0, 0.0], [0.3, 0.55], [1.0, 1.0]]).unwrap();
    let off = (mean_of(&with, &new) / f64::from(curve.at(0.09))).log2();
    assert!(off.abs() < 0.1, "{off:+.3} stops off half of mid grey");
    let off = (mean_of(&without, &new) / f64::from(curve.at(0.18))).log2();
    assert!(off.abs() < 0.1, "{off:+.3} stops off mid grey");
    let old = Edit::default();
    assert_eq!(mean_of(&with, &old), mean_of(&without, &old));
}

/// A DNG carrying its maker's `BaselineExposure` of `t` and nothing
/// else of its own render: a new edit opens it at the neutral plus `t`,
/// the picture an edit pinned to that baseline makes, to the bit; an
/// edit made before (no lift) opens it at its body's, as before, to the
/// bit; and the new is brighter or darker than the old as `t` asks.
/// The stops printed are the output's, not the scene's: the mean
/// luminance is read after the default curve, whose slope at the
/// middle is about 1.57, so a tag of -0.5 (a scene shift of 0.44 less
/// 0.5 less 0.8, -0.86 stops) reads about -1.35.
#[test]
fn a_dngs_own_baseline_opens_a_new_edit_and_leaves_an_old_one() {
    use greycard_core::testing::own_render::{Linear, linear_dng};
    use greycard_edit::baseline::{DEFAULT, NEUTRAL};
    let dir = crate::testing::scratch_dir("dng-baseline");
    let export = |bytes: &[u8], edit: &Edit| {
        let path = dir.join("frame.dng");
        std::fs::write(&path, bytes).unwrap();
        export_of(&path, edit, export::Space::Srgb).px
    };
    let luma = |px: &[[f64; 3]]| px.iter().map(|c| luminance(*c)).sum::<f64>() / px.len() as f64;
    for t in [1.0_f32, -0.5] {
        let dng = linear_dng(Linear {
            level: 1500,
            gain: None,
            curve: false,
            baseline: Some(t),
        });
        let new = new_edit(&dng);
        assert_eq!(new.own_render, None);
        let mut pinned = Edit::default();
        pinned.light.baseline = Some(NEUTRAL + t);
        let mut body = Edit::default();
        body.light.baseline = Some(DEFAULT);
        let (new_px, old_px) = (export(&dng, &new), export(&dng, &Edit::default()));
        assert_eq!(
            new_px,
            export(&dng, &pinned),
            "{t}: the new edit at the neutral plus t"
        );
        assert_eq!(
            old_px,
            export(&dng, &body),
            "{t}: the old edit at the body's"
        );
        let moved = (luma(&new_px) / luma(&old_px)).log2();
        println!("{t}: {moved:+.3} stops");
        assert!(
            moved * f64::from(NEUTRAL + t - DEFAULT) > 0.0,
            "{t}: {moved:+.3}"
        );
    }
    crate::testing::remove_dir_retry(&dir);
}

/// Each DNG in the folder as a new edit opens it and as an edit made
/// before (the switch off), with what the file offers: for a look at a
/// frame with no JPEG beside it (an older phone's), not a measure.
#[test]
#[ignore = "reads the frames a local folder holds"]
fn each_dng_opens_and_says_what_it_offers() {
    let dir = PathBuf::from(std::env::var_os(FRAMES).unwrap_or_else(|| panic!("set {FRAMES}")));
    let mut dngs: Vec<PathBuf> = std::fs::read_dir(&dir)
        .unwrap()
        .flatten()
        .map(|e| e.path())
        .filter(|p| greycard_core::decode::may_be_dng(p))
        .collect();
    dngs.sort();
    for (i, dng) in dngs.iter().enumerate() {
        let new = greycard_edit_io::on_disk::frame_start(dng).start(Edit::default());
        let mean = |p: &Lin| p.px.iter().map(|c| luminance(*c)).sum::<f64>() / p.px.len() as f64;
        let before = export_of(dng, &Edit::default(), export::Space::Srgb);
        let after = export_of(dng, &new, export::Space::Srgb);
        println!(
            "frame {i}: own render {}; mean luminance {:.4} before, {:.4} new",
            new.wants_own_render(),
            mean(&before),
            mean(&after),
        );
    }
}
