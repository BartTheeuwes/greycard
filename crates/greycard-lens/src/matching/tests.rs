use super::*;
use crate::db::SAMPLE;

fn db() -> Database {
    let mut db = Database::default();
    db.read_xml(SAMPLE).unwrap();
    db
}

#[test]
fn names_become_tokens_the_makers_way_and_the_cameras_way() {
    assert_eq!(
        tokens("RF24-105mm F4 L IS USM"),
        ["rf", "24", "105", "4", "l", "is", "usm"]
    );
    assert_eq!(
        tokens("Canon RF 24-105mm F4L IS USM"),
        ["canon", "rf", "24", "105", "4", "l", "is", "usm"]
    );
    assert_eq!(
        tokens("EF-S 10-18mm f/4.5-5.6 IS STM"),
        ["ef", "s", "10", "18", "4.5", "5.6", "is", "stm"]
    );
    assert_eq!(tokens("50mm."), ["50"]);
    assert!(same_maker("NIKON CORPORATION", "Nikon"));
    assert!(!same_maker("Canon", "Sigma"));
}

#[test]
fn the_camera_is_found_by_make_and_model() {
    let db = db();
    let r6 = db.camera("Canon", "EOS R6").unwrap();
    assert_eq!(r6.crop_factor, 1.0);
    assert_eq!(
        db.camera("Canon", "Canon EOS R6").unwrap().models[1],
        "EOS R6"
    );
    assert_eq!(db.camera("Canon", "EOS R7").unwrap().crop_factor, 1.6);
    assert!(db.camera("Canon", "EOS R6 Mark II").is_none());
    assert!(db.camera("Nikon", "EOS R6").is_none());
}

/// lensfun files Pentax's later bodies under "Ricoh Imaging Company,
/// Ltd." and names the maker "Pentax" in English; rawler calls them
/// "Pentax", their EXIF "RICOH IMAGING COMPANY, LTD.". Each finds
/// the body, a mark or a variant more is another body, and a
/// maker's other name lends no body to a third maker. The body then
/// decides the calibration: a full-frame K-1 takes the lens's
/// full-frame entry, a K-3 III its APS-C one.
#[test]
fn a_body_is_found_under_any_of_its_makers_names() {
    let body = |model: &str, lang: &str, mount: &str, crop: &str| {
        format!(
            "<camera><maker>Ricoh Imaging Company, Ltd.</maker>\
             <maker lang=\"en\">Pentax</maker><model>Pentax {model}</model>\
             <model lang=\"en\">{lang}</model><mount>{mount}</mount>\
             <cropfactor>{crop}</cropfactor></camera>"
        )
    };
    let macro_100 = |mount: &str, crop: &str| {
        format!(
            "<lens><maker>Pentax</maker>\
             <model>smc Pentax-D FA Macro 100mm f/2.8 WR</model>\
             <mount>{mount}</mount><cropfactor>{crop}</cropfactor><calibration>\
             <distortion model=\"poly3\" focal=\"100\" k1=\"0.001\"/>\
             </calibration></lens>"
        )
    };
    let mut db = Database::default();
    db.read_xml(&format!(
        "<lensdatabase version=\"2\">\
         <mount><name>Pentax KAF2</name><compat>Pentax KAF</compat>\
         <compat>Pentax KAF4</compat></mount>\
         <mount><name>Pentax KAF4</name><compat>Pentax KAF</compat>\
         <compat>Pentax KAF2</compat></mount>\
         {}{}{}\
         <camera><maker>Ricoh Imaging Company, Ltd.</maker>\
         <maker lang=\"en\">Ricoh</maker><model>GR III</model>\
         <mount>ricohGRIII</mount><cropfactor>1.52</cropfactor></camera>\
         {}{}</lensdatabase>",
        body("K-3 Mark III", "K-3 III", "Pentax KAF2", "1.546"),
        body(
            "K-3 Mark III Monochrome",
            "K-3 III Monochrome",
            "Pentax KAF2",
            "1.546"
        ),
        body("K-1", "K-1", "Pentax KAF4", "1"),
        macro_100("Pentax KAF2", "1.53"),
        macro_100("Pentax KAF", "1"),
    ))
    .unwrap();
    let k3 = &db.cameras[0];
    assert_eq!(k3.maker_aliases, ["Pentax"]);
    assert_eq!(
        k3.makers().collect::<Vec<_>>(),
        ["Ricoh Imaging Company, Ltd.", "Pentax"]
    );
    let found = |make: &str, model: &str| db.camera(make, model).map(|c| c.models[0].as_str());
    for (make, model, body) in [
        ("Pentax", "K-3 Mark III", "Pentax K-3 Mark III"),
        (
            "RICOH IMAGING COMPANY, LTD.",
            "PENTAX K-3 Mark III",
            "Pentax K-3 Mark III",
        ),
        (
            "Pentax",
            "K-3 Mark III Monochrome",
            "Pentax K-3 Mark III Monochrome",
        ),
        ("Pentax", "K-1", "Pentax K-1"),
        ("RICOH IMAGING COMPANY, LTD.", "PENTAX K-1", "Pentax K-1"),
        ("Ricoh", "GR III", "GR III"),
    ] {
        assert_eq!(found(make, model), Some(body), "{make} {model}");
    }
    assert_eq!(found("Pentax", "K-1 Mark II"), None);
    assert_eq!(found("Pentax", "GR III"), None);
    assert_eq!(found("Nikon", "K-1"), None);

    let name = "smc PENTAX-D FA Macro 100mm F2.8 WR";
    let on = |model: &str| {
        let camera = db.camera("Pentax", model);
        db.lens(camera, Some("Pentax"), name, Some(100.0))
            .map(|l| l.crop_factor)
    };
    assert_eq!(on("K-1"), Some(1.0));
    assert_eq!(on("K-3 Mark III"), Some(1.53));
}

#[test]
fn the_lens_is_found_by_its_name_and_told_from_its_siblings() {
    let db = db();
    let r6 = db.camera("Canon", "EOS R6");
    let l = db
        .lens(r6, None, "RF24-105mm F4 L IS USM", Some(50.0))
        .unwrap();
    assert_eq!(l.name(), "Canon RF 24-105mm F4L IS USM");
    // The slower zoom has more numbers in its name; the file's
    // name has none of them.
    let l = db
        .lens(r6, Some("Canon"), "RF24-105mm F4-7.1 IS STM", Some(24.0))
        .unwrap();
    assert_eq!(l.name(), "Canon RF 24-105mm F4-7.1 IS STM");
    let l = db.lens(r6, None, "RF50mm F1.8 STM", Some(50.0)).unwrap();
    assert_eq!(l.name(), "Canon RF 50mm F1.8 STM");
    // A focal length the lens does not reach rules it out.
    assert!(db.lens(r6, None, "RF50mm F1.8 STM", Some(85.0)).is_none());
    // A lens whose listed mounts the body does not take is still
    // found by name when nothing else is; a fisheye never.
    assert_eq!(
        db.lens(r6, None, "EF-S10-18mm f/4.5-5.6 IS STM", Some(10.0))
            .unwrap()
            .name(),
        "Canon EF-S 10-18mm f/4.5-5.6 IS STM"
    );
    // Sigma's year code in the name a Canon body writes is not a
    // number the database has to match, and the Sigma's mounts
    // (as calibrated: Sony, Nikon, L) are not the body's.
    let sigma = db
        .lens(r6, None, "28mm F1.4 DG HSM | Art 019", Some(28.0))
        .unwrap();
    assert_eq!(sigma.name(), "Sigma 28mm F1.4 DG HSM | A");
    assert_eq!(
        db.lens(r6, Some("SIGMA"), "SIGMA 28mm F1.4 DG HSM | Art 019", None)
            .unwrap()
            .name(),
        "Sigma 28mm F1.4 DG HSM | A"
    );
    assert!(
        db.lens(None, None, "8mm f/3.5 Fish-eye", Some(8.0))
            .is_none()
    );
    // With no camera the mount is not checked.
    assert!(
        db.lens(None, None, "EF-S10-18mm f/4.5-5.6 IS STM", None)
            .is_some()
    );
    // Nothing alike is nothing.
    assert!(
        db.lens(r6, None, "RF100mm F2.8 L MACRO IS USM", Some(100.0))
            .is_none()
    );
}

/// Two Sony E bodies, full frame and crop, and a Sigma calibrated
/// on Canon EF (full frame) and Nikon F (on a crop body), for a
/// lens on an adapter. (The R7 would not do for the crop case: it
/// takes Canon EF, so the Sigma is on its mount.)
const ADAPTED: &str = r#"<lensdatabase version="2">
        <camera>
            <maker>Sony</maker>
            <model>Sony ILCE-7M4</model>
            <mount>Sony E</mount>
            <cropfactor>1</cropfactor>
        </camera>
        <camera>
            <maker>Sony</maker>
            <model>Sony ILCE-6400</model>
            <mount>Sony E</mount>
            <cropfactor>1.5</cropfactor>
        </camera>
        <lens>
            <maker>Sigma</maker>
            <model>Sigma 35mm f/1.4 DG HSM | A</model>
            <mount>Nikon F AF</mount>
            <cropfactor>1.5</cropfactor>
            <calibration><distortion model="poly3" focal="35" k1="-0.01"/></calibration>
        </lens>
        <lens>
            <maker>Sigma</maker>
            <model>Sigma 35mm f/1.4 DG HSM | A</model>
            <mount>Canon EF</mount>
            <mount>Nikon F AF</mount>
            <cropfactor>1</cropfactor>
            <calibration><distortion model="poly3" focal="35" k1="-0.02"/></calibration>
        </lens>
    </lensdatabase>"#;

#[test]
fn a_lens_off_the_bodys_mount_is_offered_apart_and_named_back() {
    let mut db = db();
    db.read_xml(ADAPTED).unwrap();
    let sony = db.camera("Sony", "ILCE-7M4").unwrap();
    let name = "Sigma 35mm f/1.4 DG HSM | A";
    let names = |v: Vec<&Lens>| v.iter().map(|l| l.name().to_string()).collect::<Vec<_>>();
    let on = names(db.lenses_for(sony));
    assert_eq!(on, ["Sigma 28mm F1.4 DG HSM | A"]);
    let off = db.lenses_off_mount(sony);
    // One a name, the full-frame entry for a full-frame body, and
    // never a fisheye or a lens the body already takes.
    let sigma: Vec<&&Lens> = off.iter().filter(|l| l.name() == name).collect();
    assert_eq!(sigma.len(), 1);
    assert_eq!(sigma[0].crop_factor, 1.0);
    assert!(!off.iter().any(|l| l.kind != LensType::Rectilinear));
    assert!(!off.iter().any(|l| on.contains(&l.name().to_string())));
    let off = names(off);
    let mut sorted = off.clone();
    sorted.sort_by_key(|n| n.to_lowercase());
    assert_eq!(off, sorted);
    // Picked by name, it holds; a name on the mount is the mount's.
    let picked = db.lens_named(Some(sony), name).unwrap();
    assert_eq!(picked.crop_factor, 1.0);
    assert_eq!(picked.mounts, ["Canon EF", "Nikon F AF"]);
    let own = db
        .lens_named(Some(sony), "Sigma 28mm F1.4 DG HSM | A")
        .unwrap();
    assert!(own.mounts.iter().any(|m| m == "Sony E"));
    let r6 = db.camera("Canon", "EOS R6").unwrap();
    let fifty = db.lens_named(Some(r6), "Canon RF 50mm F1.8 STM").unwrap();
    assert_eq!(fifty.mounts, ["Canon RF"]);
    // A crop body takes the entry calibrated nearest its size,
    // in the list and by name.
    let crop = db.camera("Sony", "ILCE-6400").unwrap();
    let listed = db.lenses_off_mount(crop);
    let listed = listed.iter().find(|l| l.name() == name).unwrap();
    assert_eq!(listed.crop_factor, 1.5);
    assert_eq!(db.lens_named(Some(crop), name).unwrap().crop_factor, 1.5);
    // A fisheye is not picked by name off the mount either.
    assert!(
        db.lens_named(Some(sony), "Samyang 8mm f/3.5 Fish-eye")
            .is_none()
    );
}

/// A Leica M body and an L-mount APS-C lens of its name but not its
/// glass, a medium-format and an APS-C body for adapted full-frame
/// glass, and two lines of Sony's and Nikon's that share numbers.
const FORMATS: &str = r#"<lensdatabase version="2">
        <mount><name>Leica M</name><compat>Generic</compat></mount>
        <mount><name>Leica L</name><compat>Leica M</compat></mount>
        <mount><name>Nikon Z</name><compat>Nikon F AF</compat></mount>
        <camera>
            <maker>Leica Camera AG</maker>
            <model>Leica M11</model>
            <mount>Leica M</mount>
            <cropfactor>1</cropfactor>
        </camera>
        <camera>
            <maker>Leica Camera AG</maker>
            <model>Leica CL</model>
            <mount>Leica L</mount>
            <cropfactor>1.53</cropfactor>
        </camera>
        <camera>
            <maker>Fujifilm</maker>
            <model>GFX 100S</model>
            <mount>Fujifilm G</mount>
            <cropfactor>0.79</cropfactor>
        </camera>
        <camera>
            <maker>Fujifilm</maker>
            <model>X-T5</model>
            <mount>Fujifilm X</mount>
            <cropfactor>1.53</cropfactor>
        </camera>
        <camera>
            <maker>Nikon</maker>
            <model>Nikon Z 6</model>
            <mount>Nikon Z</mount>
            <cropfactor>1</cropfactor>
        </camera>
        <lens>
            <maker>Leica</maker>
            <model>Summilux-TL 1:1.4/35 Asph.</model>
            <mount>Leica L</mount>
            <cropfactor>1.53</cropfactor>
            <calibration><distortion model="ptlens" focal="35" a="0.006" b="-0.017" c="0.003"/></calibration>
        </lens>
        <lens>
            <maker>Leica</maker>
            <model>Summicron-TL 1:2/23 Asph.</model>
            <mount>Leica L</mount>
            <cropfactor>1.53</cropfactor>
            <calibration><distortion model="poly3" focal="23" k1="-0.01"/></calibration>
        </lens>
        <lens>
            <maker>Sigma</maker>
            <model>Sigma 50mm f/1.4 DG HSM [A]</model>
            <mount>Canon EF</mount>
            <cropfactor>1.005</cropfactor>
            <calibration><distortion model="poly3" focal="50" k1="-0.01"/></calibration>
        </lens>
        <lens>
            <maker>Sony</maker>
            <model>E 50mm f/1.8 OSS</model>
            <mount>Sony E</mount>
            <cropfactor>1.534</cropfactor>
            <calibration><distortion model="poly3" focal="50" k1="-0.01"/></calibration>
        </lens>
        <lens>
            <maker>Nikon</maker>
            <model>Nikon AF-S Nikkor 35mm f/1.8G ED</model>
            <mount>Nikon F AF</mount>
            <cropfactor>1</cropfactor>
            <calibration><distortion model="poly3" focal="35" k1="-0.01"/></calibration>
        </lens>
        <lens>
            <maker>Nikon</maker>
            <model>Nikkor Z 50mm f/1.8 S</model>
            <mount>Nikon Z</mount>
            <cropfactor>1</cropfactor>
            <calibration><distortion model="poly3" focal="50" k1="-0.01"/></calibration>
        </lens>
    </lensdatabase>"#;

fn formats() -> Database {
    let mut db = db();
    db.read_xml(ADAPTED).unwrap();
    db.read_xml(FORMATS).unwrap();
    db
}

#[test]
fn an_m_lens_is_not_the_tl_lens_of_its_name() {
    let db = formats();
    let m11 = db.camera("Leica Camera AG", "LEICA M11");
    assert!(m11.is_some());
    // The M lens the database lacks is not the TL lens of its
    // name: no profile, not the TL's, with the lens make or not.
    for make in [Some("Leica Camera AG"), None] {
        assert!(
            db.lens(m11, make, "Summilux-M 1:1.4/35 ASPH.", Some(35.0))
                .is_none()
        );
    }
    // A name with no line's word says nothing against the TL: it is
    // taken, as it was before the lines were read.
    assert_eq!(
        db.lens(m11, None, "Summilux 1:1.4/35 ASPH.", Some(35.0))
            .unwrap()
            .name(),
        "Summilux-TL 1:1.4/35 Asph."
    );
    // On an APS-C L body the TL lens is its own.
    let cl = db.camera("Leica Camera AG", "LEICA CL");
    assert_eq!(
        db.lens(cl, None, "Summilux-TL 1:1.4/35 ASPH.", Some(35.0))
            .unwrap()
            .name(),
        "Summilux-TL 1:1.4/35 Asph."
    );
}

/// The X-T100's tokens are the X100T's moved: as a bag they were
/// the same, and the X100T, a compact listed first, took the
/// interchangeable body and gave it its fixed lens. In order, a
/// repeat still takes the match before it: lensfun's "Stylus1,1s"
/// is `stylus 1 1 s`, and the Stylus 1s writes "Stylus1s".
#[test]
fn a_body_is_not_another_of_its_tokens_in_another_order() {
    let mut db = Database::default();
    db.read_xml(
        r#"<lensdatabase version="2">
            <camera><maker>Fujifilm</maker><model>X100T</model>
                <mount>fujix100</mount><cropfactor>1.53</cropfactor></camera>
            <camera><maker>Fujifilm</maker><model>X-T100</model>
                <mount>Fujifilm X</mount><cropfactor>1.529</cropfactor></camera>
            <camera><maker>Olympus Imaging Corp.</maker><maker lang="en">Olympus</maker>
                <model>Stylus1</model><model lang="en">Stylus 1</model>
                <mount>olympusStylus1</mount><cropfactor>4.67</cropfactor></camera>
            <camera><maker>Olympus Imaging Corp.</maker><maker lang="en">Olympus</maker>
                <model>Stylus1,1s</model><model lang="en">Stylus 1, 1s</model>
                <mount>olympusStylus1</mount><cropfactor>4.67</cropfactor></camera>
            </lensdatabase>"#,
    )
    .unwrap();
    let mount = |model| db.camera("FUJIFILM", model).map(|c| c.mount.as_str());
    assert_eq!(mount("X-T100"), Some("Fujifilm X"));
    assert_eq!(mount("X100T"), Some("fujix100"));
    let olympus = |model| {
        db.camera("OLYMPUS IMAGING CORP.", model)
            .map(|c| c.models[0].as_str())
    };
    assert_eq!(olympus("Stylus1s"), Some("Stylus1,1s"));
    assert_eq!(olympus("Stylus1"), Some("Stylus1"));
    assert!(in_order(&tokens("EOS R6"), &tokens("Canon EOS R6")));
    assert!(!in_order(&tokens("X100T"), &tokens("X-T100")));
    assert!(in_order(&tokens("Stylus1,1s"), &tokens("Stylus1s")));
}

#[test]
fn full_frame_glass_on_an_adapter_is_still_found() {
    let db = formats();
    let name = "SIGMA 50mm F1.4 DG HSM A014";
    // On medium format, as §142 holds its vignetting at the edge.
    let gfx = db.camera("Fujifilm", "GFX 100S");
    assert_eq!(
        db.lens(gfx, Some("SIGMA"), name, Some(50.0))
            .unwrap()
            .crop_factor,
        1.005
    );
    // On APS-C: a larger image circle covers a smaller sensor.
    let xt5 = db.camera("Fujifilm", "X-T5");
    assert!(db.lens(xt5, Some("SIGMA"), name, Some(50.0)).is_some());
}

#[test]
fn of_one_name_on_two_mounts_the_calibration_that_covers_is_taken() {
    let db = formats();
    let name = "35mm F1.4 DG HSM | Art 012";
    // The database lists the Nikon F entry at 1.5 first; a
    // full-frame body off both mounts takes the full-frame one.
    let a7 = db.camera("Sony", "ILCE-7M4");
    let l = db.lens(a7, Some("SIGMA"), name, Some(35.0)).unwrap();
    assert_eq!((l.crop_factor, &l.mounts[0][..]), (1.0, "Canon EF"));
    // An APS-C body takes the entry nearest its own sensor.
    let a6400 = db.camera("Sony", "ILCE-6400");
    let l = db.lens(a6400, Some("SIGMA"), name, Some(35.0)).unwrap();
    assert_eq!(l.crop_factor, 1.5);
}

/// An APS-H body, a Sigma calibrated on APS-C (listed first) and on
/// full frame, and an F lens a Z body takes beside its own.
const TIES: &str = r#"<lensdatabase version="2">
        <camera>
            <maker>Canon</maker>
            <model>Canon EOS-1D Mark II</model>
            <mount>Canon EF</mount>
            <cropfactor>1.255</cropfactor>
        </camera>
        <camera>
            <maker>Nikon</maker>
            <model>Nikon Z 30</model>
            <mount>Nikon Z</mount>
            <cropfactor>1.531</cropfactor>
        </camera>
        <lens>
            <maker>Sigma</maker>
            <model>Sigma 24mm F1.4 DG HSM | A</model>
            <mount>Canon EF</mount>
            <cropfactor>1.534</cropfactor>
            <calibration><distortion model="poly3" focal="24" k1="-0.03"/></calibration>
        </lens>
        <lens>
            <maker>Sigma</maker>
            <model>Sigma 24mm F1.4 DG HSM | A</model>
            <mount>Canon EF</mount>
            <cropfactor>1.0</cropfactor>
            <calibration><distortion model="poly3" focal="24" k1="-0.02"/></calibration>
        </lens>
        <lens>
            <maker>Nikon</maker>
            <model>Nikon AF Nikkor 50mm f/1.8D</model>
            <mount>Nikon F AF</mount>
            <cropfactor>1.528</cropfactor>
            <calibration><distortion model="poly3" focal="50" k1="-0.01"/></calibration>
        </lens>
    </lensdatabase>"#;

#[test]
fn of_one_name_the_calibration_that_covers_the_body_is_taken() {
    let mut db = formats();
    db.read_xml(TIES).unwrap();
    // Nearer by ratio is the APS-C entry, listed first, whose
    // corners stop short of the APS-H frame's; the full-frame
    // entry covers it.
    let one_d = db.camera("Canon", "EOS-1D Mark II");
    let l = db
        .lens(
            one_d,
            Some("SIGMA"),
            "24mm F1.4 DG HSM | Art 015",
            Some(24.0),
        )
        .unwrap();
    assert_eq!(l.crop_factor, 1.0);
    // Two names that tie keep the database's order, whatever their
    // calibrations.
    let z30 = db.camera("Nikon", "NIKON Z 30");
    assert_eq!(
        db.lens(z30, Some("VILTROX"), "Viltrox AF 50mm f/1.8 Z", Some(50.0))
            .unwrap()
            .name(),
        "Nikkor Z 50mm f/1.8 S"
    );
}

/// Lenses of other makers that share a first-party lens's numbers:
/// what a file naming one the database lacks must not take.
const STRANGERS: &str = r#"<lensdatabase version="2">
        <mount><name>Canon RF</name><compat>M42</compat></mount>
        <camera>
            <maker>Canon</maker>
            <model>Canon EOS R</model>
            <mount>Canon RF</mount>
            <cropfactor>1</cropfactor>
        </camera>
        <camera>
            <maker>Nikon</maker>
            <model>Nikon Z 5</model>
            <mount>Nikon Z</mount>
            <cropfactor>1</cropfactor>
        </camera>
        <camera>
            <maker>Leica Camera AG</maker>
            <model>Leica T</model>
            <mount>Leica L</mount>
            <cropfactor>1.53</cropfactor>
        </camera>
        <lens>
            <maker>Pentacon</maker>
            <model>Pentacon 50mm f/1.8</model>
            <mount>M42</mount>
            <cropfactor>1</cropfactor>
            <calibration><distortion model="poly3" focal="50" k1="-0.01"/></calibration>
        </lens>
        <lens>
            <maker>Sigma</maker>
            <model>70-200mm F2.8 DG OS HSM | Sports 018</model>
            <mount>Canon EF</mount>
            <mount>Nikon F AF</mount>
            <cropfactor>1</cropfactor>
            <calibration><distortion model="poly3" focal="70" k1="-0.01"/><distortion model="poly3" focal="200" k1="0.01"/></calibration>
        </lens>
        <lens>
            <maker>Pentax</maker>
            <model>smc Pentax-M 35mm 1:2</model>
            <mount>Pentax K</mount>
            <cropfactor>1.538</cropfactor>
            <calibration><distortion model="poly3" focal="35" k1="-0.01"/></calibration>
        </lens>
        <lens>
            <maker>Fujifilm</maker>
            <model>XF35mmF2 R WR</model>
            <mount>Fujifilm X</mount>
            <cropfactor>1.528</cropfactor>
            <calibration><distortion model="poly3" focal="35" k1="-0.01"/></calibration>
        </lens>
        <lens>
            <maker>Voigtländer</maker>
            <model>35mm f/2</model>
            <mount>Nikon Z</mount>
            <cropfactor>1</cropfactor>
            <calibration><distortion model="poly3" focal="35" k1="-0.01"/></calibration>
        </lens>
        <lens>
            <maker>Cosina</maker>
            <model>Cosina Cosinon-S 50mm 1:2</model>
            <mount>Pentax K</mount>
            <cropfactor>1.538</cropfactor>
            <calibration><distortion model="poly3" focal="50" k1="-0.01"/></calibration>
        </lens>
    </lensdatabase>"#;

#[test]
fn a_first_party_lens_the_database_lacks_is_no_strangers() {
    let mut db = Database::default();
    db.read_xml(FORMATS).unwrap();
    db.read_xml(STRANGERS).unwrap();
    let canon = db.camera("Canon", "Canon EOS R");
    assert!(
        db.lens(canon, Some("Canon"), "RF50mm F1.8 STM", Some(50.0))
            .is_none()
    );
    assert!(
        db.lens(canon, None, "Canon RF 50mm F1.8 STM", Some(50.0))
            .is_none()
    );
    let z5 = db.camera("Nikon", "NIKON Z 5");
    assert!(
        db.lens(z5, None, "NIKKOR Z 70-200mm f/2.8 VR S", Some(70.0))
            .is_none()
    );
    let t = db.camera("Leica Camera AG", "LEICA T");
    assert!(
        db.lens(t, Some("Leica Camera AG"), "Summicron-M 1:2/50", Some(50.0))
            .is_none()
    );
    // Pentax's "M" is not Leica's.
    assert!(
        db.lens(
            t,
            Some("Leica Camera AG"),
            "Summicron-M 1:2/35 ASPH.",
            Some(35.0)
        )
        .is_none()
    );
    // A stranger off the mount sharing a few words does not displace
    // a lens on it sharing a few too.
    let xt5 = db.camera("Fujifilm", "X-T5");
    assert_eq!(
        db.lens(xt5, Some("FUJIFILM"), "XC35mmF2", Some(35.0))
            .unwrap()
            .name(),
        "XF35mmF2 R WR"
    );
    // A third party's own name still finds its lens on any body.
    assert_eq!(
        db.lens(z5, Some("SIGMA"), "70-200mm F2.8 DG OS HSM | S", Some(70.0))
            .unwrap()
            .name(),
        "70-200mm F2.8 DG OS HSM | Sports 018"
    );
}

#[test]
fn a_name_of_another_line_is_not_taken_on_the_mount() {
    let db = formats();
    // Sony's FE and E share the mount; an FE lens the database
    // lacks is not the APS-C E lens of its numbers, nor Canon's RF
    // lens of them off the mount.
    let a7 = db.camera("Sony", "ILCE-7M4");
    assert!(db.lens(a7, None, "FE 50mm F1.8", Some(50.0)).is_none());
    let a6400 = db.camera("Sony", "ILCE-6400");
    assert_eq!(
        db.lens(a6400, None, "E 50mm F1.8 OSS", Some(50.0))
            .unwrap()
            .name(),
        "E 50mm f/1.8 OSS"
    );
    // A Z lens is not an F lens the Z body takes on its adapter,
    // and a Z lens the database has is found.
    let z6 = db.camera("Nikon", "NIKON Z 6");
    assert!(
        db.lens(z6, Some("Nikon"), "NIKKOR Z 35mm f/1.8 S", Some(35.0))
            .is_none()
    );
    assert_eq!(
        db.lens(z6, Some("Nikon"), "NIKKOR Z 50mm f/1.8 S", Some(50.0))
            .unwrap()
            .name(),
        "Nikkor Z 50mm f/1.8 S"
    );
    assert_eq!(
        db.lens(z6, Some("Nikon"), "AF-S NIKKOR 35mm f/1.8G ED", Some(35.0))
            .unwrap()
            .name(),
        "Nikon AF-S Nikkor 35mm f/1.8G ED"
    );
}

#[test]
fn mount_words_contradict_only_across_lines() {
    let c = |file: &str, db: &str, maker: &str| {
        contradicts(
            &without_maker(tokens(file), maker),
            &without_maker(tokens(db), maker),
            maker,
        )
    };
    assert!(c(
        "Summilux-M 1:1.4/35 ASPH.",
        "Summilux-TL 1:1.4/35 Asph.",
        "Leica"
    ));
    // T is what Leica called the TL line first.
    assert!(!c(
        "Summicron-T 1:2/23 ASPH.",
        "Summicron-TL 1:2/23 Asph.",
        "Leica"
    ));
    assert!(!c(
        "Summilux 1:1.4/35",
        "Summilux-TL 1:1.4/35 Asph.",
        "Leica"
    ));
    assert!(c(
        "RF24-105mm F4 L IS USM",
        "Canon EF 24-105mm f/4L IS USM",
        "Canon"
    ));
    assert!(!c(
        "EF-S10-18mm f/4.5-5.6 IS STM",
        "Canon EF-S 10-18mm f/4.5-5.6 IS STM",
        "Canon"
    ));
    assert!(c("FE 50mm F1.8", "E 50mm f/1.8 OSS", "Sony"));
    assert!(c("FE 50mm F1.8", "Canon RF 50mm F1.8 STM", "Canon"));
    assert!(c("EF28mm f/2.8", "Canon FDn 28mm f/2.8", "Canon"));
    // Another maker's word the candidate shares is no contradiction.
    assert!(!c(
        "AF DT 50mm F1.8 SAM",
        "Sony AF DT 50mm F1.8 SAM",
        "Sony"
    ));
    // A maker with no lines, and Canon's L, are left alone.
    assert!(!c(
        "28mm F1.4 DG HSM | Art 019",
        "Sigma 28mm F1.4 DG HSM | A",
        "Sigma"
    ));
    assert!(!c("RF50mm F1.2 L USM", "Canon RF 50mm F1.2 L USM", "Canon"));
}

#[test]
fn a_star_and_a_line_letter_are_tokens() {
    assert_eq!(
        tokens("HD PENTAX-D FA* 50mm F1.4 SDM AW"),
        ["hd", "pentax", "d", "fa*", "50", "1.4", "sdm", "aw"]
    );
    assert_eq!(
        tokens("smc Pentax-F 28mm f/2.8"),
        ["smc", "pentax", "f", "28", "2.8"]
    );
    assert_eq!(
        tokens("Distagon T* 2/35 ZF.2"),
        ["distagon", "t*", "2", "35", "zf", "2"]
    );
    // A star before letters is a separator, as it was.
    assert_eq!(tokens("PENTAX *ist DS"), ["pentax", "ist", "ds"]);
}

/// Lenses of one maker's whose names differ in a line only: each
/// against the other, a maker whose lenses another's file would
/// otherwise take, and two Ricoh files the right lens is filed under.
const LINE_PAIRS: &str = r#"<lensdatabase version="2">
        <mount><name>Pentax KAF4</name><compat>Pentax KAF</compat></mount>
        <camera>
            <maker>Ricoh Imaging Company, Ltd.</maker>
            <maker lang="en">Pentax</maker>
            <model>Pentax K-1</model>
            <mount>Pentax KAF4</mount>
            <cropfactor>1</cropfactor>
        </camera>
        <camera>
            <maker>Ricoh Imaging Company, Ltd.</maker>
            <maker lang="en">Pentax</maker>
            <model>Pentax K-3 Mark III</model>
            <mount>Pentax KAF4</mount>
            <cropfactor>1.546</cropfactor>
        </camera>
        <lens><maker>Pentax</maker><model>smc Pentax-FA 50mm f/1.4</model>
            <mount>Pentax KAF</mount><cropfactor>1</cropfactor>
            <calibration><distortion model="poly3" focal="50" k1="-0.01"/></calibration></lens>
        <lens><maker>Pentax</maker><model>smc Pentax-M 200mm f/4</model>
            <mount>Pentax KAF</mount><cropfactor>1</cropfactor>
            <calibration><distortion model="poly3" focal="200" k1="-0.01"/></calibration></lens>
        <lens><maker>Pentax</maker><model>smc Pentax-D FA Macro 100mm f/2.8 WR</model>
            <mount>Pentax KAF</mount><cropfactor>1</cropfactor>
            <calibration><distortion model="poly3" focal="100" k1="-0.01"/></calibration></lens>
        <lens><maker>Pentax</maker><model>smc Pentax-F 35-80mm f/4-5.6</model>
            <mount>Pentax KAF</mount><cropfactor>1</cropfactor>
            <calibration><distortion model="poly3" focal="35" k1="-0.01"/></calibration></lens>
        <lens><maker>Ricoh Imaging Company, Ltd.</maker><maker lang="en">Pentax</maker>
            <model>HD Pentax-DA 20-40mm f/2.8-4 ED Limited DC WR</model>
            <mount>Pentax KAF4</mount><cropfactor>1.53</cropfactor>
            <calibration><distortion model="poly3" focal="20" k1="-0.01"/></calibration></lens>
        <lens><maker>Ricoh Imaging Company</maker><maker lang="en">Pentax</maker>
            <model>HD PENTAX-D FA 21mm F2.4 ED Limited DC WR</model>
            <mount>Pentax KAF4</mount><cropfactor>1</cropfactor>
            <calibration><distortion model="poly3" focal="21" k1="-0.01"/></calibration></lens>
        <lens><maker>Canon</maker><model>Canon EF 28-80mm f/3.5-5.6 USM</model>
            <mount>Canon EF</mount><cropfactor>1</cropfactor>
            <calibration><distortion model="poly3" focal="28" k1="-0.01"/></calibration></lens>
        <lens><maker>Canon</maker><model>Canon EF 24mm f/2.8</model>
            <mount>Canon EF</mount><cropfactor>1</cropfactor>
            <calibration><distortion model="poly3" focal="24" k1="-0.01"/></calibration></lens>
        <lens><maker>Canon</maker><model>Canon EF-S 18-55mm f/3.5-5.6 IS STM</model>
            <mount>Canon EF-S</mount><cropfactor>1.6</cropfactor>
            <calibration><distortion model="poly3" focal="18" k1="-0.01"/></calibration></lens>
        <lens><maker>Pentax</maker><model>smc Pentax-DA 50-200mm f/4-5.6 DA ED</model>
            <mount>Pentax KAF</mount><cropfactor>1.53</cropfactor>
            <calibration><distortion model="poly3" focal="50" k1="-0.01"/></calibration></lens>
        <lens><maker>Pentax</maker><model>smc Pentax-DA 12-24mm f/4 ED AL IF</model>
            <mount>Pentax KAF</mount><cropfactor>1.53</cropfactor>
            <calibration><distortion model="poly3" focal="12" k1="-0.01"/></calibration></lens>
        <lens><maker>Minolta</maker><model>Minolta/Sony AF 100mm F2.8 Macro (D)</model>
            <mount>Sony Alpha</mount><cropfactor>1.53</cropfactor>
            <calibration><distortion model="poly3" focal="100" k1="-0.01"/></calibration></lens>
        <lens><maker>Samsung</maker><model>Samsung NX 50-200mm f/4-5.6</model>
            <mount>Samsung NX</mount><cropfactor>1.53</cropfactor>
            <calibration><distortion model="poly3" focal="50" k1="-0.01"/></calibration></lens>
        <lens><maker>Sigma</maker><model>Sigma 18-35mm f/1.8 DC HSM [A]</model>
            <mount>Pentax KAF</mount><cropfactor>1.53</cropfactor>
            <calibration><distortion model="poly3" focal="18" k1="-0.01"/></calibration></lens>
        <lens><maker>Tamron</maker><model>Tamron AF 17-50mm f/2.8 XR Di-II LD (Model A16)</model>
            <mount>Pentax KAF</mount><cropfactor>1.53</cropfactor>
            <calibration><distortion model="poly3" focal="17" k1="-0.01"/></calibration></lens>
        <lens><maker>Nikon</maker><model>Nikkor Z 28mm f/2.8</model>
            <mount>Nikon Z</mount><cropfactor>1</cropfactor>
            <calibration><distortion model="poly3" focal="28" k1="-0.01"/></calibration></lens>
    </lensdatabase>"#;

/// A wrong lens's distortion, CA, and vignetting are worse than none:
/// a name the file gives of one line does not take the database's
/// lens of another that shares its numbers, and the right one is
/// still found when the database has it, filed under Ricoh.
#[test]
fn a_lens_of_another_line_is_no_profile() {
    let mut db = Database::default();
    db.read_xml(LINE_PAIRS).unwrap();
    let k1 = db.camera("Pentax", "K-1");
    assert!(k1.is_some());
    let pentax = |name: &str, focal: f32| {
        db.lens(k1, Some("Pentax"), name, Some(focal))
            .map(|l| l.name().to_string())
    };
    for (name, focal) in [
        // A 2018 design, not the 1991 FA 50mm f/1.4.
        ("HD PENTAX-D FA* 50mm F1.4 SDM AW", 50.0),
        ("smc PENTAX-FA* Macro 200mm F4 ED[IF]", 200.0),
        ("smc PENTAX-FA Macro 100mm F2.8", 100.0),
        ("smc PENTAX-F Macro 100mm F2.8", 100.0),
        // Nor another maker's lens of its numbers.
        ("smc PENTAX-FA 28-80mm F3.5-5.6", 28.0),
    ] {
        assert_eq!(pentax(name, focal), None, "{name}");
    }
    // F and FA are one line, mostly the same glass in a new barrel;
    // Samsung's D-XENON is Pentax's DA under another name; and a
    // third party's one-letter word is no Pentax line.
    for (name, focal, found) in [
        ("smc PENTAX-F 50mm F1.4", 50.0, "smc Pentax-FA 50mm f/1.4"),
        // The DA's and the D FA's twins, not Samsung's NX 50-200
        // nor Minolta's 100 Macro (D) off the mount.
        (
            "Samsung/Schneider D-XENON 50-200mm F4-5.6 ED",
            50.0,
            "smc Pentax-DA 50-200mm f/4-5.6 DA ED",
        ),
        (
            "Samsung/Schneider D-XENON 100mm F2.8 Macro",
            100.0,
            "smc Pentax-D FA Macro 100mm f/2.8 WR",
        ),
        (
            "smc PENTAX-FA 35-80mm F4-5.6",
            35.0,
            "smc Pentax-F 35-80mm f/4-5.6",
        ),
        (
            "Samsung/Schneider D-XENON 12-24mm F4 ED AL [IF]",
            12.0,
            "smc Pentax-DA 12-24mm f/4 ED AL IF",
        ),
        (
            "Sigma 18-35mm F1.8 DC HSM | A",
            18.0,
            "Sigma 18-35mm f/1.8 DC HSM [A]",
        ),
        (
            "Tamron AF 17-50mm F2.8 XR Di-II LD (Model A16)",
            17.0,
            "Tamron AF 17-50mm f/2.8 XR Di-II LD (Model A16)",
        ),
    ] {
        assert_eq!(pentax(name, focal).as_deref(), Some(found), "{name}");
    }
    assert_eq!(
        pentax("HD PENTAX-D FA 21mm F2.4 ED Limited DC WR", 21.0).as_deref(),
        Some("HD PENTAX-D FA 21mm F2.4 ED Limited DC WR")
    );
    let k3 = db.camera("Pentax", "K-3 Mark III");
    assert_eq!(
        db.lens(
            k3,
            Some("Pentax"),
            "HD PENTAX-DA 20-40mm F2.8-4 ED Limited DC WR",
            Some(20.0)
        )
        .map(Lens::name),
        Some("HD Pentax-DA 20-40mm f/2.8-4 ED Limited DC WR")
    );
    let any = |make: &str, name: &str, focal: f32| {
        db.lens(None, Some(make), name, Some(focal))
            .map(|l| l.name().to_string())
    };
    assert_eq!(any("Canon", "EF-S24mm f/2.8 STM", 24.0), None);
    assert_eq!(any("Canon", "EF-M18-55mm f/3.5-5.6 IS STM", 18.0), None);
    assert_eq!(
        any("Canon", "EF-S18-55mm f/3.5-5.6 IS STM", 18.0).as_deref(),
        Some("Canon EF-S 18-55mm f/3.5-5.6 IS STM")
    );
    assert_eq!(any("Nikon", "Nikkor 28mm f/2.8 AiS", 28.0), None);
}

/// Sigma's two 24-70 DG DN, their year codes in the database's
/// names, and a 24 mm prime; Tamron's two 70-180 by model code; an
/// L body, and Sigma's two 85 mm f/1.4 on and off its mount.
const YEARS: &str = r#"<lensdatabase version="2">
        <lens>
            <maker>Sigma</maker>
            <model>24-70mm F2.8 DG DN | Art 019</model>
            <mount>Sony E</mount>
            <cropfactor>1.0</cropfactor>
            <calibration><distortion model="ptlens" focal="24" a="0.04" b="-0.12" c="0.064"/><distortion model="ptlens" focal="70" a="0" b="0" c="0"/></calibration>
        </lens>
        <lens>
            <maker>Sigma</maker>
            <model>24-70mm F2.8 DG DN II | Art 024</model>
            <mount>Sony E</mount>
            <cropfactor>1.0</cropfactor>
            <calibration><distortion model="ptlens" focal="24" a="0.026" b="-0.066" c="0.007"/><distortion model="ptlens" focal="70" a="0" b="0" c="0"/></calibration>
        </lens>
        <lens>
            <maker>Sony</maker>
            <model>FE 24mm f/1.4 GM</model>
            <mount>Sony E</mount>
            <cropfactor>1.0</cropfactor>
            <calibration><distortion model="poly3" focal="24" k1="-0.01"/></calibration>
        </lens>
        <camera>
            <maker>Leica Camera AG</maker>
            <model>Leica SL (Typ 601)</model>
            <mount>Leica L</mount>
            <cropfactor>1</cropfactor>
        </camera>
        <lens>
            <maker>Sigma</maker>
            <model>85mm F1.4 DG DN | Art 020</model>
            <mount>Sony E</mount>
            <mount>Leica L</mount>
            <cropfactor>1</cropfactor>
            <calibration><distortion model="poly3" focal="85" k1="0.01"/></calibration>
        </lens>
        <lens>
            <maker>Sigma</maker>
            <model>Sigma 85mm f/1.4 EX DG HSM</model>
            <mount>Canon EF</mount>
            <cropfactor>1.534</cropfactor>
            <calibration><distortion model="poly3" focal="85" k1="0.02"/></calibration>
        </lens>
        <lens>
            <maker>Tamron</maker>
            <model>E 70-180mm F2.8 A056</model>
            <mount>Sony E</mount>
            <cropfactor>1.0</cropfactor>
            <calibration><distortion model="ptlens" focal="70" a="0.001" b="-0.008" c="0.002"/><distortion model="ptlens" focal="180" a="0" b="0" c="0"/></calibration>
        </lens>
        <lens>
            <maker>Tamron</maker>
            <model>E 70-180mm F2.8 A065</model>
            <mount>Sony E</mount>
            <cropfactor>1.534</cropfactor>
            <calibration><distortion model="ptlens" focal="70" a="0.002" b="-0.006" c="0.001"/><distortion model="ptlens" focal="180" a="0" b="0" c="0"/></calibration>
        </lens>
    </lensdatabase>"#;

#[test]
fn a_year_code_in_the_databases_name_is_no_focal_length() {
    let mut db = formats();
    db.read_xml(YEARS).unwrap();
    let a7 = db.camera("Sony", "ILCE-7M4");
    let name = |file: &str, focal: f32| db.lens(a7, None, file, Some(focal)).map(Lens::name);
    // The Mark I's "019" is not held against a file that leaves it
    // out, and the Mark II's "024" is not the 24 of the zoom.
    assert_eq!(
        name("24-70mm F2.8 DG DN | A", 35.0),
        Some("24-70mm F2.8 DG DN | Art 019")
    );
    assert_eq!(
        name("24-70mm F2.8 DG DN II | Art 024", 35.0),
        Some("24-70mm F2.8 DG DN II | Art 024")
    );
    // A file's code the database's name lacks is not held against it
    // either; one it has must agree.
    assert_eq!(
        name("24-70mm F2.8 DG DN | Art 019", 35.0),
        Some("24-70mm F2.8 DG DN | Art 019")
    );
    // A 24 that is a focal length is still one.
    assert_eq!(name("FE 24mm F1.4 GM", 24.0), Some("FE 24mm f/1.4 GM"));
}

/// The Art's code no longer lets a name sharing only its numbers
/// and three words through: the L mount has nothing for the EX, so
/// the EX is found off it.
#[test]
fn a_lens_of_its_own_name_off_the_mount_beats_a_sibling_on_it() {
    let mut db = formats();
    db.read_xml(YEARS).unwrap();
    // On an L body through an adapter, the EF lens the file names,
    // not the L-mount Art that shares its numbers and three words.
    let sl = db.camera("Leica Camera AG", "LEICA SL (Typ 601)");
    assert_eq!(
        db.lens(sl, Some("SIGMA"), "85mm F1.4 EX DG HSM", Some(85.0))
            .unwrap()
            .name(),
        "Sigma 85mm f/1.4 EX DG HSM"
    );
    // The Art itself is still the Art.
    assert_eq!(
        db.lens(sl, Some("SIGMA"), "85mm F1.4 DG DN | A", Some(85.0))
            .unwrap()
            .name(),
        "85mm F1.4 DG DN | Art 020"
    );
}

#[test]
fn another_design_sharing_a_lens_numbers_is_none() {
    let mut db = formats();
    db.read_xml(YEARS).unwrap();
    // Without the EX in the database, the Art's 0.43 is not enough
    // once its code is left out: no profile.
    db.lenses
        .retain(|l| l.name() != "Sigma 85mm f/1.4 EX DG HSM");
    let sl = db.camera("Leica Camera AG", "LEICA SL (Typ 601)");
    assert!(
        db.lens(sl, Some("SIGMA"), "85mm F1.4 EX DG HSM", Some(85.0))
            .is_none()
    );
    // "| A" still finds the Art of its numbers.
    let a7 = db.camera("Sony", "ILCE-7M4");
    assert_eq!(
        db.lens(a7, Some("SIGMA"), "24-70mm F2.8 DG DN | A", Some(35.0))
            .unwrap()
            .name(),
        "24-70mm F2.8 DG DN | Art 019"
    );
}

/// A Micro Four Thirds body with its own 14-42 and the Four Thirds
/// one of the same words but another design, and a Z body with a
/// third party's 35 mm f/1.7 on its mount and a C-mount one off it.
const NATIVE: &str = r#"<lensdatabase version="2">
        <camera>
            <maker>Olympus</maker>
            <model>Olympus E-M10</model>
            <mount>Micro 4/3 System</mount>
            <cropfactor>2</cropfactor>
        </camera>
        <lens>
            <maker>Olympus</maker>
            <model>Olympus M.Zuiko Digital ED 14-42mm f/3.5-5.6</model>
            <mount>Micro 4/3 System</mount>
            <cropfactor>2</cropfactor>
            <calibration><distortion model="poly3" focal="14" k1="-0.03"/><distortion model="poly3" focal="42" k1="0.01"/></calibration>
        </lens>
        <lens>
            <maker>Olympus</maker>
            <model>Olympus Zuiko Digital ED 14-42mm f/3.5-5.6</model>
            <mount>4/3 System</mount>
            <cropfactor>2</cropfactor>
            <calibration><distortion model="poly3" focal="14" k1="-0.02"/><distortion model="poly3" focal="42" k1="0.01"/></calibration>
        </lens>
        <lens>
            <maker>Viltrox</maker>
            <model>Viltrox 35mm F1.7 E</model>
            <mount>Sony E</mount>
            <mount>Nikon Z</mount>
            <cropfactor>1.534</cropfactor>
            <calibration><distortion model="poly3" focal="35" k1="-0.01"/></calibration>
        </lens>
        <lens>
            <maker>7Artisans</maker>
            <model>35mm f/1.7</model>
            <mount>C</mount>
            <cropfactor>2</cropfactor>
            <calibration><distortion model="poly3" focal="35" k1="-0.02"/></calibration>
        </lens>
    </lensdatabase>"#;

#[test]
fn a_native_lens_spelled_otherwise_is_not_left_for_one_off_the_mount() {
    let mut db = formats();
    db.read_xml(NATIVE).unwrap();
    let em10 = db.camera("OLYMPUS IMAGING CORP.", "E-M10");
    assert_eq!(
        db.lens(
            em10,
            None,
            "Olympus Zuiko Digital ED 14-42 3.5-5.6",
            Some(14.0)
        )
        .unwrap()
        .name(),
        "Olympus M.Zuiko Digital ED 14-42mm f/3.5-5.6"
    );
    let z6 = db.camera("Nikon", "NIKON Z 6");
    assert_eq!(
        db.lens(z6, None, "35mm f/1.7", Some(35.0)).unwrap().name(),
        "Viltrox 35mm F1.7 E"
    );
}

/// Sigma's 17-70 of 2010, whose second name the database gave the
/// 2013 lens's words and code, and the 2013 lens.
const TWO_SEVENTIES: &str = r#"<lensdatabase version="2">
        <lens>
            <maker>Sigma</maker>
            <model>Sigma 17-70mm f/2.8-4 DC Macro OS HSM</model>
            <model lang="en">Sigma 17-70mm f/2.8-4 DC Macro OS HSM | Contemporary 013</model>
            <mount>Canon EF</mount>
            <cropfactor>1.523</cropfactor>
            <calibration><distortion model="poly3" focal="17" k1="-0.03"/><distortion model="poly3" focal="70" k1="0.01"/></calibration>
        </lens>
        <lens>
            <maker>Sigma</maker>
            <model>Sigma 17-70mm f/2.8-4 DC MACRO OS HSM Contemporary</model>
            <mount>Canon EF</mount>
            <cropfactor>1.53</cropfactor>
            <calibration><distortion model="poly3" focal="17" k1="-0.02"/><distortion model="poly3" focal="70" k1="0.01"/></calibration>
        </lens>
    </lensdatabase>"#;

#[test]
fn a_name_the_same_outright_beats_one_the_same_but_for_a_code() {
    let mut db = db();
    db.read_xml(TWO_SEVENTIES).unwrap();
    let r7 = db.camera("Canon", "EOS R7");
    let name = "Sigma 17-70mm f/2.8-4 DC MACRO OS HSM Contemporary";
    assert_eq!(
        db.lens(r7, Some("SIGMA"), name, Some(17.0)).unwrap().name(),
        name
    );
}

#[test]
fn a_model_code_both_names_carry_must_agree() {
    let mut db = formats();
    db.read_xml(YEARS).unwrap();
    let name = |body: &str, file: &str| {
        let c = db.camera("Sony", body);
        db.lens(c, Some("TAMRON"), file, Some(100.0))
            .map(Lens::name)
    };
    // Tamron's G2, calibrated on APS-C, and the first, on full
    // frame: each body takes the one its file names.
    assert_eq!(
        name("ILCE-7M4", "E 70-180mm F2.8 A065"),
        Some("E 70-180mm F2.8 A065")
    );
    assert_eq!(
        name("ILCE-6400", "E 70-180mm F2.8 A056"),
        Some("E 70-180mm F2.8 A056")
    );
}

#[test]
fn a_lens_refused_automatically_is_still_offered_by_hand() {
    let db = formats();
    let m11 = db.camera("Leica Camera AG", "LEICA M11").unwrap();
    let tl = "Summilux-TL 1:1.4/35 Asph.";
    assert!(db.lenses_off_mount(m11).iter().any(|l| l.name() == tl));
    assert_eq!(db.lens_named(Some(m11), tl).unwrap().name(), tl);
}
