//! `greycard info`: what a file says about itself and what the engine
//! makes of it.

use anyhow::{Context, Result};
use greycard_core::CalibrationIlluminant;
use greycard_core::color::{as_shot_temp_tint, profile_from_frame, temp_tint_of_gains};
use greycard_core::raw::{
    SensorLayout, Shot, aperture_text, camera_name, focal_text, shutter_text,
};

use crate::common::load;

pub(crate) fn info(file: &std::path::Path) -> Result<()> {
    let frame = load(file)?;
    println!("camera        {}", camera_name(&frame.make, &frame.model));
    print_style(file);
    print_exposure(&frame.shot);
    println!(
        "sensor        {}x{} x{} samples",
        frame.width, frame.height, frame.channels
    );
    match &frame.layout {
        SensorLayout::Cfa(p) => {
            println!("layout        CFA {}x{} {:?}", p.width, p.height, p.colors)
        }
        other => println!("layout        {other:?}"),
    }
    let b = &frame.levels.black;
    let w = &frame.levels.white;
    println!(
        "black         {}x{}x{} {:?}",
        b.width, b.height, b.cpp, b.values
    );
    println!(
        "white         {}x{}x{} {:?}",
        w.width, w.height, w.cpp, w.values
    );
    if let Some(d) = &frame.levels.black_deltas {
        println!(
            "black deltas  {} columns, {} rows, from ({}, {})",
            d.columns.len(),
            d.rows.len(),
            d.area.x,
            d.area.y
        );
    }
    let check = frame.white_check();
    println!(
        "brightest     {:.0}; {} of {} samples above the declared white ({:.3}%)",
        check.brightest,
        check.above,
        check.total,
        check.fraction_above() * 100.0
    );
    match frame.crop {
        Some(c) => println!(
            "crop          {}x{} at ({}, {})",
            c.width, c.height, c.x, c.y
        ),
        None => println!("crop          none"),
    }
    // What an edit with no crop is framed to: a frame the camera chose,
    // or the stitched area of a DNG with a transparency mask.
    if let Some(c) = frame.shot.camera_frame {
        let f = c.frame;
        println!(
            "camera frame  {}x{} at ({}, {})",
            f.width, f.height, f.x, f.y
        );
    }
    println!("orientation   {:?}", frame.orientation);
    let shot = &frame.shot;
    println!(
        "lens          {}{}{}{}",
        shot.lens_model.as_deref().unwrap_or("not recorded"),
        shot.focal_length
            .map_or(String::new(), |f| format!(", {}", focal_text(f))),
        shot.f_number
            .map_or(String::new(), |f| format!(", {}", aperture_text(f))),
        shot.focus_distance
            .map_or(String::new(), |d| format!(", {d:.1} m")),
    );
    match frame.as_shot_coefficients {
        Some(c) => println!("as-shot gains R {:.4}  G {:.4}  B {:.4}", c[0], c[1], c[2]),
        None => println!("as-shot gains none"),
    }
    for c in &frame.calibrations {
        let name = CalibrationIlluminant::from_exif_code(c.illuminant)
            .map(|i| format!("{i:?}"))
            .unwrap_or_else(|| format!("code {}", c.illuminant));
        println!("calibration   {name}: {:?}", c.color_matrix);
    }
    match profile_from_frame(&frame) {
        Ok(profile) => {
            println!(
                "profile       {:?}{}",
                profile.primary.illuminant,
                profile
                    .secondary
                    .as_ref()
                    .map(|s| format!(" + {:?}", s.illuminant))
                    .unwrap_or_default()
            );
            match as_shot_temp_tint(&frame, &profile) {
                Ok(tt) => println!("as-shot white {:.0} K, Duv {:+.4}", tt.cct, tt.duv),
                Err(e) => println!("as-shot white unavailable ({e})"),
            }
            let names = [
                "Daylight",
                "Cloudy",
                "Shade",
                "Tungsten",
                "Fluorescent",
                "Flash",
            ];
            for (name, gains) in names.into_iter().zip(frame.shot.camera_whites.each()) {
                let Some(gains) = gains else { continue };
                match temp_tint_of_gains(&profile, gains) {
                    Ok(tt) => println!(
                        "camera preset {name}: R {:.4}  B {:.4}, {:.0} K, Duv {:+.4}",
                        gains[0], gains[2], tt.cct, tt.duv
                    ),
                    Err(e) => println!("camera preset {name}: unavailable ({e})"),
                }
            }
        }
        Err(e) => println!("profile       unavailable ({e})"),
    }
    if greycard_core::decode::may_be_dng(file) {
        print_dng(file, &frame);
    }
    Ok(())
}

/// What the style reader makes of the file, the camera match's view of
/// it, in one line; under `GREYCARD_STYLE_DEBUG=1`, the maker note's
/// bytes it was read from too (a Ricoh GR's).
fn print_style(file: &std::path::Path) {
    match greycard_core::decode::CameraStyle::read(file) {
        Ok(Some(style)) => println!("style         {}", style.summary()),
        Ok(None) => println!("style         not read for this camera"),
        Err(e) => println!("style         unreadable ({e})"),
    }
    if std::env::var_os("GREYCARD_STYLE_DEBUG").is_some_and(|v| v == "1") {
        for line in greycard_core::decode::style_debug_path(file) {
            println!("{line}");
        }
    }
}

/// What decides a DNG's own render: each IFD's tags as the file holds
/// them, what the decoder the develop uses read of them, what the
/// probe a new edit starts from says, and whether the frame offers the
/// render, with the condition that failed when it does not.
fn print_dng(file: &std::path::Path, frame: &greycard_core::RawFrame) {
    let facts = std::fs::File::open(file)
        .map_err(greycard_core::Error::from)
        .and_then(|f| greycard_core::decode::dng_facts_stream(std::io::BufReader::new(f)));
    match facts {
        Ok(ifds) => {
            for i in &ifds {
                print_ifd(i);
            }
        }
        Err(e) => println!("dng tags      unread ({e})"),
    }
    let dng = &frame.dng;
    println!(
        "decoded       BaselineExposure {}; gain table {}; ProfileToneCurve {}",
        dng.baseline_exposure
            .map_or("none".into(), |v| format!("{v:+.3} EV")),
        dng.gain_table.as_ref().map_or("none".into(), |m| format!(
            "{} by {} by {}, {} gains",
            m.points_v,
            m.points_h,
            m.points_n,
            m.gains.len()
        )),
        dng.tone_curve
            .as_ref()
            .map_or("none".into(), |c| format!("{} points", c.points().len())),
    );
    println!(
        "probe         new edit starts with own render: {}",
        greycard_core::decode::own_render_path(file)
    );
    let refused = if dng.gain_table.is_none() {
        Some("the decoder read no gain table map")
    } else if dng.ours {
        Some("the file is one greycard wrote")
    } else if dng.merged.is_some() {
        Some("the file is a greycard merge")
    } else {
        None
    };
    match refused {
        None => println!(
            "own render    offered, toned by {}",
            if dng.tone_curve.is_some() {
                "the file's ProfileToneCurve"
            } else {
                "the default curve"
            }
        ),
        Some(why) => println!("own render    not offered: {why}"),
    }
}

fn print_ifd(i: &greycard_core::decode::IfdFacts) {
    let opt = |v: Option<i64>| v.map_or("none".into(), |v| v.to_string());
    println!(
        "{:<13} NewSubFileType {}, PhotometricInterpretation {}, {}",
        i.name,
        opt(i.new_subfile_type),
        opt(i.photometric),
        i.size.map_or("no size".into(), |(w, h)| format!("{w}x{h}"))
    );
    let pad = "";
    if let Some(v) = i.baseline_exposure {
        println!("{pad:<13}   BaselineExposure {v:+.3} EV");
    }
    if let Some(v) = i.baseline_exposure_offset {
        println!("{pad:<13}   BaselineExposureOffset {v:+.3} EV");
    }
    if let Some(v) = i.default_black_render {
        println!("{pad:<13}   DefaultBlackRender {v}");
    }
    if let Some((n, merge)) = i.private_data {
        println!(
            "{pad:<13}   DNGPrivateData {n} bytes, {}",
            if merge {
                "a greycard merge tag"
            } else {
                "not ours"
            }
        );
    }
    for (name, map) in [
        ("ProfileGainTableMap (0xCD2D)", &i.gain_table),
        ("ProfileGainTableMap2 (0xCD40)", &i.gain_table_2),
    ] {
        if let Some(m) = map {
            match &m.read {
                Ok((v, h, n, g)) => println!(
                    "{pad:<13}   {name}: {} bytes, {v} by {h} by {n} points, {g} gains",
                    m.bytes
                ),
                Err(e) => println!("{pad:<13}   {name}: {} bytes, unread ({e})", m.bytes),
            }
        }
    }
    if let Some(n) = i.tone_curve_points {
        println!("{pad:<13}   ProfileToneCurve {n} points");
    }
    for (k, list) in i.opcode_lists.iter().enumerate() {
        if let Some(ids) = list {
            let names: Vec<String> = ids
                .iter()
                .map(|&id| greycard_core::opcodes::opcode_name(id).to_string())
                .collect();
            println!("{pad:<13}   OpcodeList{}: {}", k + 1, names.join(", "));
        }
    }
}

/// What a picture that is not a raw says about itself.
pub(crate) fn info_picture(file: &std::path::Path) -> Result<()> {
    let p = greycard_core::picture::decode_picture_path_for(
        file,
        greycard_core::picture::Opened::ByHand,
    )
    .with_context(|| format!("decoding {}", file.display()))?;
    println!("picture       {}-bit, taken as {}", p.bits, p.space);
    println!("camera        {}", camera_name(&p.make, &p.model));
    print_exposure(&p.shot);
    println!(
        "size          {}x{}, upright",
        p.image.width, p.image.height
    );
    match &p.shot.lens_model {
        Some(l) => println!("lens          {l}"),
        None => println!("lens          not recorded"),
    }
    Ok(())
}

/// What the camera was set to, one tag a line, said the way the
/// editor's panel says it.
fn print_exposure(shot: &Shot) {
    match shot.iso {
        Some(iso) => println!("iso           {iso}"),
        None => println!("iso           not recorded"),
    }
    match shot.exposure_time.and_then(shutter_text) {
        Some(t) => println!("shutter       {t}"),
        None => println!("shutter       not recorded"),
    }
}
