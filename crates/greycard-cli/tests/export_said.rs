//! `greycard export` of a frame whose sidecar holds a title, a caption,
//! a location, a credit, stars, and a color label: what exiv2 reads of each
//! format's export, with no flag asked for them, what greycard's own
//! XMP reader takes back of the stars and the label, and that Metadata
//! None writes none of them. The source is a small TIFF of the test's
//! own writing.
//!
//! Wants `exiv2` on the path; without it it says SKIPPED and passes.
//! With `--nocapture` it prints what exiv2 read of each.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::time::{Duration, Instant};

use greycard_core::exif::{Tags, write_rgb16_tiff_tagged};
use greycard_edit::meta::{CopyrightStatus, Credit, Label, Text};

/// A folder of the test's own, gone when the test is, however it ends.
struct Scratch(PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        greycard_core::testing::remove_dir_retry(&self.0);
    }
}

/// What the frame says: XML's specials, quotes, scripts other than
/// Latin, and a long caption of three lines.
fn said() -> Vec<(Text, String)> {
    vec![
        (Text::Title, "Fish & <chips> \"to go\"".into()),
        (
            Text::Caption,
            format!(
                "Boats & nets at <dusk>;\nline two: 港の夕暮れ, Ελλάδα\n{}",
                "and the long tail of it. ".repeat(30).trim_end()
            ),
        ),
        (Text::Sublocation, "Bryggen & quay".into()),
        (Text::City, "Bergen".into()),
        (Text::State, "Vestland".into()),
        (Text::Country, "Norge \"NO\"".into()),
    ]
}

/// The frame's stars and label.
const STARS: u8 = 4;
const LABEL: Label = Label::Purple;

/// Who made the frame, its rights, and how to reach them.
fn credit() -> Credit {
    Credit {
        creator: vec!["Zoë <Z>".into(), "Jo Doe".into()],
        copyright: "© 2026 Zoë & Jo".into(),
        status: CopyrightStatus::Copyrighted,
        usage_terms: "Editorial use only".into(),
        rights_url: "https://example.com/terms?a=1&b=2".into(),
        email: "zoe@example.com".into(),
        website: "https://example.com".into(),
        phone: "+47 55 00 00 00".into(),
        address: "Quay & Co".into(),
        contact_city: "Bergenhus".into(),
        contact_region: "Vestlandet".into(),
        contact_postcode: "5003".into(),
        contact_country: "Norway".into(),
        data_mining: "http://ns.useplus.org/ldf/vocab/DMI-PROHIBITED".into(),
    }
}

/// A 32 by 24 TIFF beside its sidecar, which holds [`said`], [`credit`],
/// [`STARS`], and [`LABEL`].
fn source(path: &Path) {
    let (w, h) = (32u32, 24u32);
    let data: Vec<u16> = (0..w * h * 3)
        .map(|i| (i as u16).wrapping_mul(2654))
        .collect();
    let mut file = std::io::Cursor::new(Vec::new());
    write_rgb16_tiff_tagged(&mut file, w, h, &data, None, Tags::Nothing).unwrap();
    std::fs::write(path, file.into_inner()).unwrap();
    let mut sidecar = greycard_edit::Sidecar::default();
    for (field, text) in said() {
        sidecar.meta.set_text(field, &text);
    }
    sidecar.meta.set_rating(STARS);
    sidecar.meta.label = LABEL;
    sidecar.meta.credit = credit();
    sidecar.save(path).unwrap();
}

/// `greycard export` on `args`, its settings, caches and log in
/// `home`, waited on for at most two minutes.
fn export(home: &Path, args: &[&std::ffi::OsStr]) -> Output {
    let started = Instant::now();
    let child = Command::new(env!("CARGO_BIN_EXE_greycard"))
        .arg("export")
        .args(args)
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

/// What `exiv2 FLAG` prints of `file`.
fn exiv2(flag: &str, file: &Path) -> String {
    let out = Command::new("exiv2")
        .args(["-q", flag])
        .arg(file)
        .output()
        .expect("exiv2 runs");
    String::from_utf8_lossy(&out.stdout).into_owned()
}

/// The value exiv2 prints for `key`, the text after its key, type, and
/// count: what is left once those three words are taken off the first
/// line, and the lines a value with line breaks runs on to. Empty when
/// there is none.
fn value(printed: &str, key: &str) -> String {
    let mut lines = printed.lines();
    let Some(first) = lines.find(|l| l.split_whitespace().next() == Some(key)) else {
        return String::new();
    };
    let mut rest = first;
    for _ in 0..3 {
        rest = rest.trim_start();
        rest = &rest[rest.find(char::is_whitespace).unwrap_or(rest.len())..];
    }
    let mut out = rest.trim_start().to_string();
    // A value's further lines are printed as they are, up to the next
    // key.
    for l in lines {
        if l.starts_with("Exif.") || l.starts_with("Xmp.") || l.starts_with("Iptc.") {
            break;
        }
        out.push('\n');
        out.push_str(l);
    }
    out
}

/// The XMP packet in `bytes`, from its `xpacket` opening to its close.
fn packet(bytes: &[u8]) -> Option<String> {
    let find = |what: &[u8]| bytes.windows(what.len()).position(|w| w == what);
    let start = find(b"<?xpacket begin")?;
    let end = find(b"<?xpacket end=\"w\"?>")? + b"<?xpacket end=\"w\"?>".len();
    Some(String::from_utf8_lossy(&bytes[start..end]).into_owned())
}

/// The creator's e-mail and website as exiv2 names them in their struct.
const CI_EMAIL: &str = "Xmp.iptc.CreatorContactInfo/Iptc4xmpCore:CiEmailWork";
const CI_URL: &str = "Xmp.iptc.CreatorContactInfo/Iptc4xmpCore:CiUrlWork";
/// Their phone and address.
const CI_PHONE: &str = "Xmp.iptc.CreatorContactInfo/Iptc4xmpCore:CiTelWork";
const CI_ADDRESS: &str = "Xmp.iptc.CreatorContactInfo/Iptc4xmpCore:CiAdrExtadr";
const CI_CITY: &str = "Xmp.iptc.CreatorContactInfo/Iptc4xmpCore:CiAdrCity";
const CI_REGION: &str = "Xmp.iptc.CreatorContactInfo/Iptc4xmpCore:CiAdrRegion";
const CI_POSTCODE: &str = "Xmp.iptc.CreatorContactInfo/Iptc4xmpCore:CiAdrPcode";
const CI_COUNTRY: &str = "Xmp.iptc.CreatorContactInfo/Iptc4xmpCore:CiAdrCtry";

/// Every key in exiv2's lines that are for one of the frame's words.
const KEYS: [&str; 26] = [
    "Exif.Image.Artist",
    "Exif.Image.Copyright",
    "Xmp.dc.creator",
    "Xmp.dc.rights",
    "Xmp.xmpRights.Marked",
    "Xmp.xmpRights.UsageTerms",
    "Xmp.xmpRights.WebStatement",
    CI_EMAIL,
    CI_URL,
    CI_PHONE,
    CI_ADDRESS,
    CI_CITY,
    CI_REGION,
    CI_POSTCODE,
    CI_COUNTRY,
    "Xmp.plus.DataMining",
    "Exif.Image.ImageDescription",
    "Exif.Image.XPTitle",
    "Xmp.dc.title",
    "Xmp.dc.description",
    "Xmp.iptc.Location",
    "Xmp.photoshop.City",
    "Xmp.photoshop.State",
    "Xmp.photoshop.Country",
    "Xmp.xmp.Rating",
    "Xmp.xmp.Label",
];

#[test]
fn exiv2_reads_the_frames_words_stars_and_label_in_every_format() {
    if Command::new("exiv2").arg("--version").output().is_err() {
        println!("SKIPPED: the frame's words: exiv2 is not on the path");
        return;
    }
    let scratch = Scratch(
        Path::new(env!("CARGO_TARGET_TMPDIR"))
            .join(format!("greycard-cli-export-said-{}", std::process::id())),
    );
    let home = &scratch.0;
    greycard_core::testing::remove_dir_retry(home);
    std::fs::create_dir_all(home.join("config/greycard")).unwrap();
    let shot = home.join("shot.tif");
    source(&shot);
    let said = said();
    let of = |field: Text| said.iter().find(|(f, _)| *f == field).unwrap().1.clone();
    let default = |text: String| format!("lang=\"x-default\" {text}");

    for name in ["said.jpg", "said.png", "said.tif", "said.webp"] {
        let out = home.join(name);
        let done = export(home, &[shot.as_os_str(), out.as_os_str(), "--cpu".as_ref()]);
        assert!(
            done.status.success(),
            "{name}: {}",
            String::from_utf8_lossy(&done.stderr)
        );
        let (pa, px) = (exiv2("-pa", &out), exiv2("-px", &out));
        println!("exiv2 of {name}:");
        for key in KEYS {
            let shown = value(if key.starts_with("Xmp.") { &px } else { &pa }, key);
            println!("  {key} = {shown:?}");
        }
        assert_eq!(
            value(&pa, "Exif.Image.ImageDescription"),
            of(Text::Caption),
            "{name}: {pa}"
        );
        assert_eq!(value(&pa, "Exif.Image.XPTitle"), of(Text::Title), "{name}");
        assert_eq!(
            value(&px, "Xmp.dc.title"),
            default(of(Text::Title)),
            "{name}: {px}"
        );
        assert_eq!(
            value(&px, "Xmp.dc.description"),
            default(of(Text::Caption)),
            "{name}"
        );
        assert_eq!(
            value(&px, "Xmp.iptc.Location"),
            of(Text::Sublocation),
            "{name}"
        );
        assert_eq!(value(&px, "Xmp.photoshop.City"), of(Text::City), "{name}");
        assert_eq!(value(&px, "Xmp.photoshop.State"), of(Text::State), "{name}");
        assert_eq!(
            value(&px, "Xmp.photoshop.Country"),
            of(Text::Country),
            "{name}"
        );
        assert_eq!(value(&px, "Xmp.xmp.Rating"), STARS.to_string(), "{name}");
        assert_eq!(value(&px, "Xmp.xmp.Label"), LABEL.name(), "{name}");
        let credit = credit();
        for (printed, key, want) in [
            (&pa, "Exif.Image.Artist", "Zoë <Z>; Jo Doe".to_string()),
            (&pa, "Exif.Image.Copyright", credit.copyright.clone()),
            (&px, "Xmp.dc.creator", "Zoë <Z>, Jo Doe".into()),
            (&px, "Xmp.dc.rights", default(credit.copyright.clone())),
            (&px, "Xmp.xmpRights.Marked", "True".into()),
            (
                &px,
                "Xmp.xmpRights.UsageTerms",
                default(credit.usage_terms.clone()),
            ),
            (&px, "Xmp.xmpRights.WebStatement", credit.rights_url.clone()),
            (&px, CI_EMAIL, credit.email.clone()),
            (&px, CI_URL, credit.website.clone()),
            (&px, CI_PHONE, credit.phone.clone()),
            (&px, CI_ADDRESS, credit.address.clone()),
            (&px, CI_CITY, credit.contact_city.clone()),
            (&px, CI_REGION, credit.contact_region.clone()),
            (&px, CI_POSTCODE, credit.contact_postcode.clone()),
            (&px, CI_COUNTRY, credit.contact_country.clone()),
        ] {
            assert_eq!(value(printed, key), want, "{name}: {key}");
        }
        // An exiv2 that knows the PLUS vocabulary (0.28.9 does) prints
        // the statement's word, an older one its address.
        let mining = value(&px, "Xmp.plus.DataMining");
        assert!(
            mining == credit.data_mining || mining == "Prohibited",
            "{name}: Xmp.plus.DataMining: {mining}"
        );
        // greycard's own reading of the packet takes back what the
        // sidecar holds.
        let xml = packet(&std::fs::read(&out).unwrap()).expect("a packet");
        let back = greycard_edit_io::xmp::read(&xml).unwrap();
        assert_eq!(
            (back.meta.rating, back.meta.label),
            (STARS, LABEL),
            "{name}"
        );
        assert_eq!(back.meta.credit, credit, "{name}");
    }

    // A copyright typed for the run goes over the frame's own, whose
    // creator and terms stand.
    let out = home.join("typed.jpg");
    let args = [shot.as_os_str(), out.as_os_str(), "--cpu".as_ref()];
    let typed = ["--copyright".as_ref(), "© Typed".as_ref()];
    let done = export(home, &[&args[..], &typed[..]].concat());
    assert!(done.status.success());
    let px = exiv2("-px", &out);
    assert_eq!(value(&px, "Xmp.dc.rights"), default("© Typed".into()));
    assert_eq!(value(&px, "Xmp.dc.creator"), "Zoë <Z>, Jo Doe");
    assert_eq!(
        value(&px, "Xmp.xmpRights.UsageTerms"),
        default(credit().usage_terms)
    );

    // Metadata None: none of them, in any format.
    std::fs::write(
        home.join("config/greycard/settings.json"),
        r#"{"export_metadata": "None"}"#,
    )
    .unwrap();
    for name in ["none.jpg", "none.png", "none.tif", "none.webp"] {
        let out = home.join(name);
        let done = export(home, &[shot.as_os_str(), out.as_os_str(), "--cpu".as_ref()]);
        assert!(
            done.status.success(),
            "{name}: {}",
            String::from_utf8_lossy(&done.stderr)
        );
        let (pa, px) = (exiv2("-pa", &out), exiv2("-px", &out));
        for key in KEYS {
            let printed = if key.starts_with("Xmp.") { &px } else { &pa };
            assert_eq!(value(printed, key), "", "{name}: {key}");
        }
        let bytes = std::fs::read(&out).unwrap();
        for word in [
            "Fish",
            "Boats",
            "Bryggen",
            "Bergen",
            "Vestland",
            "Norge",
            "Rating",
            "Purple",
            "Jo Doe",
            "Editorial",
            "example.com",
            "Quay",
            "DMI-",
        ] {
            assert!(
                !bytes.windows(word.len()).any(|w| w == word.as_bytes()),
                "{name}: {word}"
            );
        }
    }
}
