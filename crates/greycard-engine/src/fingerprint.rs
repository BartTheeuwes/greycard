//! An export's fingerprint: everything the file it writes is made of,
//! so that under Overwrite if changed a file is passed over only when
//! its record's fingerprint is this export's and its bytes are still
//! the record's (`queue::resolve`).
//!
//! The one mistake it must never make is to say two exports are the
//! same when the files would differ: the user then takes a folder for
//! current when it is not. Saying they differ when they would not only
//! writes a file again. So whatever may change the file goes in, read
//! from what the worker was sent and what it reads, never from a list
//! kept beside them: the edit as the file's XMP carries it, the frame's
//! words and stars as `export::said_of` gave them (the label, the
//! rating, and the rest), its turn and its clock's shift, the sheet's
//! settings field by field, the source by its length and time, the
//! files the edit names by their contents (`greycard_edit_io::key`,
//! the develop key's own reading), the lens database the worker holds
//! as the develop key names it, the ICC profile, the watermark's
//! picture, and the faces its text is drawn in by their bytes, and the
//! build by its commit ([`set_build`]): another may make the same edit
//! otherwise, and the file says which wrote it.
//!
//! What the fingerprint is not made of: the learned models. Their files
//! are the build's registry's, each fetched against its hash, so the
//! build stands for them; one that stood in for another, or was not
//! there, is in the export's `left_out`, and an export that left
//! anything out is recorded with no fingerprint at all.

use crate::queue::{Frame, Set};
use greycard_core::exif::Rights;
use greycard_render::border::Border;
use greycard_render::export::{Output, Settings};
use greycard_render::watermark::{self, Kind, Mark};
use std::path::Path;
use std::sync::OnceLock;

/// Raise when the fingerprint is made of other things or another way,
/// so no record made the old way is taken for one made the new.
const MADE: &str = "greycard export fingerprint 3";

/// The build the binary says it is: set once by the editor and the CLI
/// as they start ([`set_build`]).
static BUILD: OnceLock<String> = OnceLock::new();

/// The binary's version and commit, `greycard_version::KEY`: two builds
/// of one version at other commits may render an edit otherwise, so a
/// file one wrote is never passed over by the other. Unset, the version
/// stands for it.
pub fn set_build(key: &str) {
    let _ = BUILD.set(key.to_string());
}

/// The fingerprint of `frame` exported under `set` by a worker holding
/// the lens database `lenses` names
/// ([`crate::edited_pictures::lens_database`]), in hex. The database is
/// the frame's, not the set's: a fetch may load another between frames.
pub fn of(set: &Set, frame: &Frame, lenses: Option<&str>) -> String {
    let mut h = Fields::new();
    let build = BUILD
        .get()
        .map_or(greycard_render::export::SOFTWARE, String::as_str);
    h.text(
        "set",
        set.print.get_or_init(|| of_set(&set.settings, build)),
    );
    h.text("lenses", lenses.unwrap_or_default());
    h.text("edit", &frame.edit.without_quick_brushes().to_json());
    h.flag("seed", frame.seed_blend);
    let stores = crate::stages::stores();
    for read in greycard_edit_io::key::read_in(
        &frame.edit,
        stores.looks.as_deref(),
        stores.profiles.as_deref(),
    ) {
        h.text("read", &read.name);
        h.bytes("contents", read.contents.as_ref().map_or(&[][..], |c| c));
    }
    h.text("source", &frame.source.to_string_lossy());
    h.stat(&frame.source);
    h.num("turn", u64::from(frame.turn % 4));
    h.text("shift", &frame.time_shift.to_string());
    rights(&mut h, "said", &frame.said);
    h.finish()
}

/// What every frame of a set shares: the build and the sheet's
/// settings, the files they name by their bytes, read once a set.
fn of_set(settings: &Settings, build: &str) -> String {
    let mut h = Fields::new();
    h.text("made", MADE);
    h.text("software", greycard_render::export::SOFTWARE);
    h.text("build", build);
    h.num("process", u64::from(greycard_edit::PROCESS));
    // Every field by name: a field added to the settings does not
    // build until it is said here.
    let Settings {
        format,
        quality,
        long_edge,
        enlarge,
        space,
        // What is written, not what the switch says: off writes no
        // profile only in sRGB (`Settings::embeds_profile`).
        embed_profile: _,
        sharpen,
        metadata,
        border,
        watermark,
        rights: the_rights,
        dither,
    } = settings;
    h.text("format", format.name());
    h.num("quality", u64::from(*quality));
    h.num("long edge", long_edge.map_or(0, u64::from));
    // Only where it acts: a set exported before there was an Enlarge
    // keeps its fingerprints.
    if settings.enlarges() {
        h.text("enlarge", enlarge.name());
    }
    match space {
        Output::Space(space) => h.text("space", space.name()),
        Output::File(file) => {
            h.text("profile", &file.path().to_string_lossy());
            h.bytes("icc", blake3::hash(file.bytes()).as_bytes());
        }
        Output::Unusable { path, .. } => h.text("unusable", &path.to_string_lossy()),
    }
    h.flag("embed", settings.embeds_profile());
    h.text("sharpen", sharpen.name());
    h.text("metadata", metadata.name());
    match border {
        None => h.text("border", ""),
        Some(Border { width, color }) => {
            h.text("border", color.name());
            h.num("border width", u64::from(width.to_bits()));
        }
    }
    match watermark {
        None => h.text("mark", ""),
        Some(Mark {
            kind,
            position,
            size,
            margin,
            opacity,
        }) => {
            match kind {
                Kind::Text { text, white } => {
                    h.text("mark text", text);
                    h.flag("white", *white);
                    faces(&mut h, watermark::faces_for(text).map(|(faces, _)| faces));
                }
                Kind::Image { path } => {
                    h.text("mark image", &path.to_string_lossy());
                    let bytes = std::fs::read(path).unwrap_or_default();
                    h.bytes("mark bytes", blake3::hash(&bytes).as_bytes());
                }
            }
            h.text("position", position.name());
            for (name, v) in [("size", size), ("margin", margin), ("opacity", opacity)] {
                h.num(name, u64::from(v.to_bits()));
            }
        }
    }
    rights(&mut h, "rights", the_rights);
    h.flag("dither", *dither);
    h.finish()
}

/// The faces a text mark is drawn in, each by its family, its index in
/// its file, and the file's bytes: the system's sans-serif and any
/// script's fallback the text reaches for. Found once a process, as the
/// render finds them, and hashed once a set: a megabyte or two at
/// blake3's speed is under a millisecond, so the bytes, not a name a
/// font update keeps. No face is the error the export will fail with.
fn faces(h: &mut Fields, faces: anyhow::Result<Vec<std::sync::Arc<watermark::Face>>>) {
    match faces {
        Ok(faces) => {
            for face in faces {
                h.text("face", &face.family);
                h.num("face index", u64::from(face.index));
                h.bytes("face bytes", blake3::hash(&face.bytes).as_bytes());
            }
        }
        Err(e) => h.text("no face", &e.to_string()),
    }
}

/// Every field of `r`, by name, as the file's EXIF and XMP take them.
fn rights(h: &mut Fields, what: &str, r: &Rights) {
    let Rights {
        author,
        copyright,
        marked,
        usage_terms,
        web_statement,
        email,
        website,
        phone,
        address,
        contact_city,
        contact_region,
        contact_postcode,
        contact_country,
        data_mining,
        title,
        caption,
        keywords,
        hierarchy,
        sublocation,
        city,
        state,
        country,
        rating,
        label,
        position,
        position_withheld,
    } = r;
    h.text(what, "");
    for (name, v) in [
        ("author", author),
        ("copyright", copyright),
        ("title", title),
        ("caption", caption),
        ("sublocation", sublocation),
        ("city", city),
        ("state", state),
        ("country", country),
        ("label", label),
    ] {
        match v {
            None => h.text(name, "\0none"),
            Some(v) => h.text(name, v),
        }
    }
    h.num("rating", rating.map_or(u64::MAX, u64::from));
    // Only when there are any, so a frame with none keeps the
    // fingerprint it had before exports carried keywords.
    if !keywords.is_empty() {
        h.num("keywords", keywords.len() as u64);
        for k in keywords {
            h.text("keyword", k);
        }
    }
    // Only when there are any, as the keywords.
    if !hierarchy.is_empty() {
        h.num("keyword paths", hierarchy.len() as u64);
        for k in hierarchy {
            h.text("keyword path", k);
        }
    }
    // Only what is said, as the keywords.
    if let Some(marked) = marked {
        h.num("marked", u64::from(*marked));
    }
    for (name, v) in [
        ("usage terms", usage_terms),
        ("web statement", web_statement),
        ("email", email),
        ("website", website),
        ("phone", phone),
        ("address", address),
        ("contact city", contact_city),
        ("contact region", contact_region),
        ("contact postcode", contact_postcode),
        ("contact country", contact_country),
        ("data mining", data_mining),
    ] {
        if let Some(v) = v {
            h.text(name, v);
        }
    }
    // Only when there is one, as the keywords.
    if let Some(p) = position {
        h.num("latitude", p.latitude().to_bits());
        h.num("longitude", p.longitude().to_bits());
        h.num("altitude", p.altitude().map_or(u64::MAX, f64::to_bits));
    }
    // Withheld, the camera's directory is left out: a file of its own.
    if position.is_none() && *position_withheld {
        h.text("position", "\0withheld");
    }
}

/// Named fields hashed one after another, each name and value with its
/// length before it, so no two lists of fields hash alike.
struct Fields(blake3::Hasher);

impl Fields {
    fn new() -> Self {
        Self(blake3::Hasher::new())
    }

    fn bytes(&mut self, name: &str, value: &[u8]) {
        for part in [name.as_bytes(), value] {
            self.0.update(&(part.len() as u64).to_le_bytes());
            self.0.update(part);
        }
    }

    fn text(&mut self, name: &str, value: &str) {
        self.bytes(name, value.as_bytes());
    }

    fn num(&mut self, name: &str, value: u64) {
        self.bytes(name, &value.to_le_bytes());
    }

    fn flag(&mut self, name: &str, value: bool) {
        self.bytes(name, &[u8::from(value)]);
    }

    /// A file's length and modification time, as the develop's caches
    /// know a source by; nothing for one that is not there.
    fn stat(&mut self, path: &Path) {
        let meta = std::fs::metadata(path).ok();
        let when = meta
            .as_ref()
            .and_then(|m| m.modified().ok())
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map_or(0, |d| d.as_nanos());
        self.num("length", meta.map_or(u64::MAX, |m| m.len()));
        self.bytes("time", &when.to_le_bytes());
    }

    fn finish(self) -> String {
        self.0.finalize().to_hex().to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use greycard_edit::Meta;
    use greycard_edit::meta::{Flag, Label};
    use greycard_render::export::{Format, OnExists, said_of};
    use greycard_render::watermark::{Mark, Position};

    fn frame(source: &Path, meta: &Meta) -> Frame {
        Frame {
            source: source.to_path_buf(),
            edit: greycard_edit::Edit::default(),
            version: None,
            turn: 0,
            time_shift: 0,
            said: Box::new(said_of(meta)),
            read_position: false,
            seed_blend: false,
            ours: None,
            ours_beside: Vec::new(),
            out: source.with_extension("jpg"),
            moved_from: None,
        }
    }

    fn set(settings: Settings) -> Set {
        Set::new(1, None, settings, OnExists::OverwriteIfChanged)
    }

    /// The fingerprint by a worker with no lens database.
    fn of(set: &Set, frame: &Frame) -> String {
        super::of(set, frame, None)
    }

    /// The label and the stars are written into the file's XMP, so each
    /// changes the fingerprint; a reject is not written, so it does not.
    #[test]
    fn a_label_and_stars_change_the_fingerprint_and_a_reject_does_not() {
        let dir = crate::testing::scratch_dir("print-marks");
        let source = dir.join("IMG_0001.CR3");
        std::fs::write(&source, b"raw").unwrap();
        let s = set(Settings::default());
        let meta = Meta::default();
        let base = of(&s, &frame(&source, &meta));
        assert_eq!(of(&s, &frame(&source, &meta)), base, "made alike");
        let labeled = Meta {
            label: Label::Red,
            ..meta.clone()
        };
        assert_ne!(of(&s, &frame(&source, &labeled)), base, "the label");
        let mut rated = meta.clone();
        rated.set_rating(4);
        assert_ne!(of(&s, &frame(&source, &rated)), base, "the stars");
        let mut titled = meta.clone();
        titled.set_title("Dusk");
        assert_ne!(of(&s, &frame(&source, &titled)), base, "the title");
        let mut tagged = meta.clone();
        tagged.set_keywords(vec!["harbor".into()]);
        assert_ne!(of(&s, &frame(&source, &tagged)), base, "the keywords");
        // Each part of the credit is written, so each prints.
        let credits: [fn(&mut greycard_edit::meta::Credit); 14] = [
            |c| c.set_creator(vec!["A".into()]),
            |c| c.copyright = "A".into(),
            |c| c.status = greycard_edit::meta::CopyrightStatus::PublicDomain,
            |c| c.usage_terms = "A".into(),
            |c| c.rights_url = "A".into(),
            |c| c.email = "A".into(),
            |c| c.website = "A".into(),
            |c| c.phone = "A".into(),
            |c| c.address = "A".into(),
            |c| c.contact_city = "A".into(),
            |c| c.contact_region = "A".into(),
            |c| c.contact_postcode = "A".into(),
            |c| c.contact_country = "A".into(),
            |c| c.data_mining = "A".into(),
        ];
        let mut prints = std::collections::BTreeSet::from([base.clone()]);
        for set_one in credits {
            let mut credited = meta.clone();
            set_one(&mut credited.credit);
            prints.insert(of(&s, &frame(&source, &credited)));
        }
        assert_eq!(prints.len(), 15, "each its own");
        // The same flat words, one list a path: the paths are written
        // too, so they print.
        let mut flat = meta.clone();
        flat.set_keywords(vec!["Places".into(), "Skye".into()]);
        let mut path = meta.clone();
        path.set_keywords(vec!["Places/Skye".into()]);
        assert_eq!(said_of(&flat).keywords, said_of(&path).keywords);
        assert_ne!(
            of(&s, &frame(&source, &flat)),
            of(&s, &frame(&source, &path)),
            "the paths"
        );
        let rejected = Meta {
            flag: Flag::Reject,
            ..meta.clone()
        };
        assert_eq!(said_of(&rejected), said_of(&meta), "a reject is not said");
        assert_eq!(of(&s, &frame(&source, &rejected)), base, "nor printed");
        // A sidecar's position, and a move of it.
        let placed = |lat: f64| Frame {
            said: Box::new(
                said_of(&meta).with_position(greycard_core::exif::Position::new(lat, 5.0, None)),
            ),
            ..frame(&source, &meta)
        };
        let at = of(&s, &placed(60.0));
        assert_ne!(at, base, "the position");
        assert_ne!(of(&s, &placed(60.0001)), at, "a move of it");
        // Read beside the source by the frame itself, as the worker
        // reads it before the fingerprint: printed the same.
        std::fs::write(
            greycard_edit_io::xmp::long_path(&source),
            r#"<x:xmpmeta xmlns:x="adobe:ns:meta/"><rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#">
  <rdf:Description rdf:about="" xmlns:exif="http://ns.adobe.com/exif/1.0/"
   exif:GPSLatitude="60,0N" exif:GPSLongitude="5,0E"/></rdf:RDF></x:xmpmeta>"#,
        )
        .unwrap();
        let mut asks = Frame {
            read_position: true,
            ..frame(&source, &meta)
        };
        assert_eq!(of(&s, &asks), base, "not read until taken");
        asks.take_position();
        assert_eq!(of(&s, &asks), at, "the position beside it, printed");
        let mut not = frame(&source, &meta);
        not.take_position();
        assert_eq!(of(&s, &not), base, "a frame that does not ask");
        crate::testing::remove_dir_retry(&dir);
    }

    /// The edit, the frame's turn, shift, and source, and each of the
    /// sheet's settings change the fingerprint.
    #[test]
    fn the_edit_the_frame_and_each_setting_change_the_fingerprint() {
        let dir = crate::testing::scratch_dir("print-settings");
        let source = dir.join("IMG_0001.CR3");
        std::fs::write(&source, b"raw").unwrap();
        let meta = Meta::default();
        let plain = frame(&source, &meta);
        let d = Settings::default();
        let base = of(&set(d.clone()), &plain);
        let mut changed: Vec<(&str, String)> = Vec::new();
        let mut edited = plain.clone();
        edited.edit.light.exposure = 0.5;
        changed.push(("edit", of(&set(d.clone()), &edited)));
        // What a Quick Brush's next stroke is set to is in no file.
        let brushed = |radius: f32| {
            let mut f = plain.clone();
            f.edit.adjustments.push(greycard_edit::Adjustment {
                quick_brush: Some(greycard_edit::brush::QuickBrush {
                    radius,
                    ..Default::default()
                }),
                ..Default::default()
            });
            of(&set(d.clone()), &f)
        };
        assert_eq!(brushed(0.05), brushed(0.2), "the brush's size");
        let mut turned = plain.clone();
        turned.turn = 1;
        changed.push(("turn", of(&set(d.clone()), &turned)));
        let mut shifted = plain.clone();
        shifted.time_shift = 60;
        changed.push(("shift", of(&set(d.clone()), &shifted)));
        let mut seeded = plain.clone();
        seeded.seed_blend = true;
        changed.push(("seed", of(&set(d.clone()), &seeded)));
        let mut placed = plain.clone();
        placed.said.position = greycard_core::exif::Position::new(50.829612, -0.857104, None);
        changed.push(("position", of(&set(d.clone()), &placed)));
        let mut withheld = plain.clone();
        withheld.said.position_withheld = true;
        changed.push(("position withheld", of(&set(d.clone()), &withheld)));
        let mark = Mark {
            kind: Kind::Text {
                text: "mine".into(),
                white: true,
            },
            position: Position::BottomRight,
            size: 0.2,
            margin: 0.02,
            opacity: 0.5,
        };
        let settings: [(&str, Settings); 12] = [
            (
                "format",
                Settings {
                    format: Format::Png,
                    ..d.clone()
                },
            ),
            (
                "quality",
                Settings {
                    quality: 80,
                    ..d.clone()
                },
            ),
            (
                "long edge",
                Settings {
                    long_edge: Some(2048),
                    ..d.clone()
                },
            ),
            (
                "enlarge",
                Settings {
                    enlarge: greycard_render::export::Enlarge::X150,
                    ..d.clone()
                },
            ),
            (
                "space",
                Settings {
                    space: greycard_render::export::Space::DisplayP3.into(),
                    ..d.clone()
                },
            ),
            (
                "embed",
                Settings {
                    embed_profile: false,
                    ..d.clone()
                },
            ),
            (
                "sharpen",
                Settings {
                    sharpen: greycard_render::export::Sharpen::High,
                    ..d.clone()
                },
            ),
            (
                "metadata",
                Settings {
                    metadata: greycard_render::export::Metadata::None,
                    ..d.clone()
                },
            ),
            (
                "border",
                Settings {
                    border: Some(greycard_render::border::Border {
                        width: 0.02,
                        color: greycard_render::border::Color::Black,
                    }),
                    ..d.clone()
                },
            ),
            (
                "watermark",
                Settings {
                    watermark: Some(mark),
                    ..d.clone()
                },
            ),
            (
                "author",
                Settings {
                    rights: Rights {
                        author: Some("Someone".into()),
                        ..Rights::default()
                    },
                    ..d.clone()
                },
            ),
            (
                "dither",
                Settings {
                    dither: false,
                    ..d.clone()
                },
            ),
        ];
        for (what, settings) in settings {
            changed.push((what, of(&set(settings), &plain)));
        }
        let other = dir.join("IMG_0002.CR3");
        std::fs::write(&other, b"raw").unwrap();
        changed.push(("source", of(&set(d.clone()), &frame(&other, &meta))));
        std::fs::write(&source, b"raw, written again").unwrap();
        changed.push(("source's bytes", of(&set(d.clone()), &plain)));
        for (what, print) in &changed {
            assert_ne!(*print, base, "{what}");
        }
        crate::testing::remove_dir_retry(&dir);
    }

    /// The fingerprint holds the profile as written: in a space but
    /// sRGB the switch's off writes it all the same, so off and on are
    /// one file there (and a file written before without it is written
    /// again); in sRGB they are two.
    #[test]
    fn the_fingerprint_takes_the_profile_as_written() {
        let build = "0.12.0 (1111111)";
        let embed = |space: greycard_render::export::Space, on: bool| {
            of_set(
                &Settings {
                    space: space.into(),
                    embed_profile: on,
                    ..Settings::default()
                },
                build,
            )
        };
        use greycard_render::export::Space;
        // sRGB's prints as they were before the rule (94376f17e^), on
        // and off: no sRGB export is written again. They hold the
        // version (`SOFTWARE`) and the process, which a bump of either
        // changes for every print alike, so they are held at the ones
        // they were taken at: 9's before the rule, and each later
        // process's when it was raised.
        let pins = match greycard_edit::PROCESS {
            9 => Some((
                "1f19f0ffddb612c85f3c5c83b1096bd3e209a35ea5ea1db27855754738e2b373",
                "33817f1e5f9f3fae1b598b179c3ac3bb772bfbcbedbe46d64f78be767963b294",
            )),
            10 => Some((
                "34ad29bf435ba24f8fa4c08145db09234bd74c6457e0818285282ab4e68966ca",
                "eab6429e76e7566abc58775933a0fda61e28785e415d91ab153a1397eb707ae3",
            )),
            11 => Some((
                "a371bebc7e3934f26cf5a61116438ffa5051e360700285aaa6eaee57eabb0b28",
                "86597d3d74a5e2d3994fc6d75d28ffebff8a7661206a122242096b13b3b2dd0f",
            )),
            12 => Some((
                "d8622126ea3f1f14e5729b8943474bd5148a3d5dc610887c742b6fc34e4a4ccb",
                "ecb5fee01c77397911f8295f338f9cd94047ebd73e796e79ba0b11d12772ecbd",
            )),
            13 => Some((
                "887e63b79b8768d25e720585eaf791c8d3554ab443b0b8eef935e4a72252c099",
                "d2eda67374c5ac2c81f61a2ee6baad335d5b632b12197208177d82487296589d",
            )),
            14 => Some((
                "851b341fdbc8c75d12e91230f1d3d4b5d0f093bd3b23c5d5f79e964031864e51",
                "7e1f073fd8eab65898445f3f04df0ba1fa10ede12d51e607d95e93f0deaf5386",
            )),
            15 => Some((
                "5fa00ac9b453b7ed0056c26c24e3f9a84992a2727972af624d095358d248ff2e",
                "9f5c1d9bc3cac753b1d1e97ed2882dbf1b693a26c365f962179866581cacfcd7",
            )),
            16 => Some((
                "a4e3f8232992c67cdc34634e2e2416834ef0097ca5f99c40a5ee17a1b9f37d54",
                "98d2481e2e1c12aac8911b96df8b02604ca053261e5c964cea1482ece87e738d",
            )),
            _ => None,
        };
        if greycard_render::export::SOFTWARE == "greycard 0.14.1"
            && let Some((on, off)) = pins
        {
            assert_eq!(embed(Space::Srgb, true), on);
            assert_eq!(embed(Space::Srgb, false), off);
        }
        for space in Space::ALL.into_iter().chain(Space::GREY) {
            if space == Space::Srgb {
                assert_ne!(embed(space, false), embed(space, true));
            } else {
                assert_eq!(embed(space, false), embed(space, true), "{}", space.name());
            }
        }
    }

    /// Another commit of the same version, the lens database the worker
    /// holds, and the faces a text mark is drawn in each change the
    /// fingerprint: each may change the file.
    #[test]
    fn the_build_the_lenses_held_and_the_mark_s_faces_change_the_fingerprint() {
        let d = Settings::default();
        let build = |key| of_set(&d, key);
        assert_eq!(build("0.12.0 (1111111)"), build("0.12.0 (1111111)"));
        assert_ne!(build("0.12.0 (1111111)"), build("0.12.0 (2222222)"));

        let dir = crate::testing::scratch_dir("print-held");
        let source = dir.join("IMG_0001.CR3");
        std::fs::write(&source, b"raw").unwrap();
        let (s, f) = (set(d.clone()), frame(&source, &Meta::default()));
        let held = |name| super::of(&s, &f, name);
        assert_ne!(held(Some("lenses fetched Monday")), held(None));
        assert_ne!(
            held(Some("lenses fetched Monday")),
            held(Some("lenses fetched Tuesday"))
        );
        crate::testing::remove_dir_retry(&dir);

        let face = |family: &str, bytes: &[u8]| {
            std::sync::Arc::new(watermark::Face {
                bytes: bytes.to_vec(),
                index: 0,
                family: family.into(),
            })
        };
        let drawn = |list: anyhow::Result<Vec<_>>| {
            let mut h = Fields::new();
            faces(&mut h, list);
            h.finish()
        };
        let sans = drawn(Ok(vec![face("Sans", b"version 1")]));
        assert_eq!(sans, drawn(Ok(vec![face("Sans", b"version 1")])));
        assert_ne!(
            sans,
            drawn(Ok(vec![face("Sans", b"version 2")])),
            "the bytes"
        );
        assert_ne!(
            sans,
            drawn(Ok(vec![face("Other", b"version 1")])),
            "the family"
        );
        assert_ne!(
            sans,
            drawn(Ok(vec![face("Sans", b"version 1"), face("Kana", b"k")])),
            "a fallback"
        );
        assert_ne!(sans, drawn(Err(anyhow::anyhow!("no font"))), "none");
    }

    /// A look the edit names and the watermark's picture are in the
    /// fingerprint by their contents, not their names: a look refitted
    /// under its name, or another picture saved over the mark's, is
    /// another file.
    #[test]
    fn a_named_look_and_the_mark_s_picture_are_printed_by_their_contents() {
        let dir = crate::testing::scratch_dir("print-contents");
        let looks = dir.join("looks");
        std::fs::create_dir_all(&looks).unwrap();
        crate::stages::TEST_STORES.with(|s| {
            *s.borrow_mut() = Some(greycard_edit_io::Stores {
                profiles: None,
                looks: Some(looks.clone()),
            })
        });
        let source = dir.join("IMG_0001.CR3");
        std::fs::write(&source, b"raw").unwrap();
        let mut f = frame(&source, &Meta::default());
        f.edit.look_lut.lut = greycard_edit::look::LutChoice::Named("Warm".into());
        f.edit.look_lut.strength = 1.0;
        let table = looks.join("Warm.cube");
        std::fs::write(&table, "LUT_3D_SIZE 2\n0 0 0\n").unwrap();
        let first = of(&set(Settings::default()), &f);
        std::fs::write(&table, "LUT_3D_SIZE 2\n1 0 0\n").unwrap();
        assert_ne!(of(&set(Settings::default()), &f), first, "the look");

        let png = dir.join("mark.png");
        std::fs::write(&png, b"one picture").unwrap();
        let marked = || {
            set(Settings {
                watermark: Some(Mark {
                    kind: Kind::Image { path: png.clone() },
                    position: Position::BottomRight,
                    size: 0.2,
                    margin: 0.02,
                    opacity: 1.0,
                }),
                ..Settings::default()
            })
        };
        let before = of(&marked(), &f);
        std::fs::write(&png, b"two picture").unwrap();
        assert_ne!(of(&marked(), &f), before, "the mark's picture");
        crate::stages::TEST_STORES.with(|s| *s.borrow_mut() = None);
        crate::testing::remove_dir_retry(&dir);
    }
}
