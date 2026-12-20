//! The meta section in an XMP sidecar, for the tools that read one.
//!
//! The `.gcd` is still the truth (§72, §117): one file beside the
//! frame holding the edit, its history and the meta together. This
//! module is the interop layer over the meta half of it, so a folder
//! shared with Lightroom, Bridge, darktable, digiKam or exiftool
//! shows the same stars, the same label and the same keywords.
//!
//! **The fields.** `xmp:Rating` (0 to 5), `xmp:Label` (the color's
//! English name, capitalized, as Lightroom writes it), the keywords
//! (below), `dc:title` and `dc:description`
//! (`rdf:Alt` with an `x-default`), and the location in words, IPTC's
//! `Iptc4xmpCore:Location` (the sublocation) and `photoshop:City`,
//! `photoshop:State` and `photoshop:Country`. The pick flag has no standard
//! field — Adobe never gave the pick one, and Lightroom does not
//! export a pick to XMP at all — so it goes under greycard's own
//! namespace as `greycard:Flag`, which every other tool will ignore
//! and this one reads back.
//!
//! **The orientation.** `tiff:Orientation` is the EXIF tag by
//! another name, 1 to 8, and it is the one field here that is not
//! part of the meta: the `.gcd` keeps a frame's quarter turns
//! ([`greycard_edit::Sidecar::turn`]) as turns *on top of* the camera's own
//! tag, and the XMP has to carry what the frame shows as, which is
//! the two composed. So a write takes the camera's tag and steps it
//! along by the turn ([`greycard_core::raw::Orientation::turned`]),
//! and a read takes the value back apart: the quarter turns that
//! carry the camera's tag to the packet's, or none when no quarter
//! turn does, which is a packet claiming a mirror the frame has not
//! got. Storing the turn rather than the composed value is what
//! keeps an edit readable when a later build reads the file's tag
//! differently, and what makes a turn mean the same thing on the
//! frame's own JPEG, whose tag is the same one.
//!
//! The camera's tag is the caller's to supply, since only the
//! caller knows the frame: with none, the property is neither
//! written nor believed, and whatever the file says is left where
//! it is.
//!
//! **The reject.** Bridge, darktable and exiftool spell a reject
//! `xmp:Rating` of -1, and that convention is honored both ways: a
//! frame with no stars and a reject flag writes -1, and a -1 read
//! back is a reject. A frame that is *both* rejected and rated keeps
//! its stars in `xmp:Rating`, since they are the field's own
//! meaning, and its reject in `greycard:Flag`; nothing is lost
//! either way round.
//!
//! **The capture time.** A frame whose camera's clock was off carries
//! a shift in its meta ([`Meta::time_shift`]), and the raw is never
//! rewritten. The shift goes under greycard's namespace as
//! `greycard:TimeShift`, whole seconds, and is read back as the
//! frame's shift. The time it makes goes where every other tool looks
//! for one, as Lightroom's Edit Capture Time puts it: into
//! `exif:DateTimeOriginal`, `xmp:CreateDate` and
//! `photoshop:DateCreated`, as ISO 8601 with no zone (the XMP form of
//! all three; the EXIF tags' colons are for the EXIF block of an
//! export). Those three are written only by a caller that knows the
//! camera's own time ([`save_dated`]), only while the frame is
//! shifted or a shift of ours is being taken off, and never read: the
//! corrected time read back against the camera's would shift the
//! frame a second time. With no shift, another tool's dates are left
//! exactly as they are.
//!
//! **The position.** A position set here ([`Meta::position`]) goes
//! where every other tool looks for one, EXIF's GPS tags as XMP
//! spells them: `exif:GPSLatitude` and `exif:GPSLongitude` as
//! `DD,MM.mmmmmmk`, `exif:GPSAltitude` (metres, a rational) and
//! `exif:GPSAltitudeRef` (1 below the sea) when it has an altitude,
//! and `exif:GPSVersionID`. Beside them it goes under greycard's
//! namespace as `greycard:Position`, decimal degrees and metres, which
//! is what is read back as the frame's position, exactly as written.
//! The GPS tags are ours to rewrite or take out only while the frame
//! has a position here or the file carries a `greycard:Position` of a
//! place, so another tool's GPS (digiKam's, darktable's) stands until a
//! position is set here. A position withheld here (Clear position)
//! writes `greycard:Position` as `none`: ours go, another tool's stay in
//! the file for that tool, and greycard shows and exports none of them.
//! Another tool's that a place set here goes over are kept as written
//! in `greycard:OtherGPS`, and put back when the place goes, undone or
//! withheld, so that tool's word is never lost from the file.
//! Another tool's is read apart, to be shown as the frame's position
//! ([`Packet::gps`]) and, on the export's worker, exported
//! ([`position_beside`]), while none is set or withheld here; and never
//! into the meta: a frame geotagged elsewhere would otherwise write it
//! into its `.gcd` at the next save, and open read-only in a build that
//! does not know it. Being somebody else's properties, a rewrite
//! splices them through as it does the rest.
//!
//! **Everything else in the file is kept.** [`write`] does not
//! rebuild a packet: it finds the properties above, rewrites those
//! and splices the rest of the bytes through untouched, so
//! Lightroom's `crs:` block, darktable's history and an `xmpMM:`
//! chain survive a star pressed here. A property already in the
//! file keeps its form — an attribute stays an attribute, and only
//! its value moves — so changing a rating on a Lightroom sidecar is
//! a one-character diff.
//!
//! **The keywords.** The meta keeps a keyword path as one string,
//! `Places/Scotland/Skye` (§72), and the packet spells it three ways.
//! `dc:subject` gets the flat words, every part of every path once
//! ([`flat_words`]): what Lightroom writes with its parents included
//! on export, and what darktable, digiKam, and every tool that knows
//! no hierarchy read. `lr:hierarchicalSubject` gets, once any keyword
//! has a parent, every keyword in order, a path's parts joined with
//! `|` ([`lightroom_paths`]): the leaf paths, as Lightroom writes
//! them, and no ancestor that is not a keyword of its own. It is
//! written, replaced, or taken out to match the keywords, never left
//! stale. `digiKam:TagsList`, the paths joined with `/`, is rewritten
//! only in a file that already has one, so a stale copy cannot win in
//! digiKam; it is never added. A save whose keywords read back as the
//! meta's, or as a build before the paths read them (`dc:subject`
//! alone), touches none of the three, so a Lightroom sidecar whose
//! `dc:subject` holds only the leaf stays as it was. A frame such a
//! build adopted takes its keywords again, once, with their paths
//! ([`Adopted::paths`]).
//!
//! Reading takes the paths from `lr:hierarchicalSubject` (split on
//! `|`), or from `digiKam:TagsList` (split on `/`) in a file without
//! Lightroom's, then the flat words of `dc:subject`: a word that is a
//! part of a path already read is implied by it and dropped, and one
//! that is not stays a plain keyword. An empty `dc:subject` means no
//! keywords, whatever paths sit beside it. darktable's `darktable|...`
//! and digiKam's `_Digikam_Internal_Tags_` entries are the tools' own
//! bookkeeping: never read as keywords, never written as ours, and
//! kept, after ours, when we write the property again. Every keyword
//! is split only at its own property's separator, so Lightroom's
//! `Music|AC/DC` is two levels with the leaf `AC/DC`, kept as the meta
//! keeps a slash within a word (`AC\/DC`), and a `dc:subject` word is
//! never split. A path whose leaf `dc:subject` leaves out is read and
//! written back whole in a file Adobe's toolkit wrote last (Include on
//! Export off), and taken as removed in any other ([`keywords_read`]).
//! A packet of ours from before the paths were written,
//! `Places/Scotland/Skye` as one word in `dc:subject` and no path
//! property beside it, still reads as the path.
//!
//! **What a packet says, and what it is silent about, are different
//! things.** [`read`] reports which of the properties were there, so
//! taking a packet's word ([`Packet::over`]) moves only the fields
//! it carried and leaves the rest of the `.gcd`'s meta alone. A
//! property that is present and empty — an empty `rdf:Bag` — does
//! clear, since that is a statement rather than a silence.
//!
//! **Not written.** A file this build cannot parse is left alone:
//! the XMP is lost, never the `.gcd`, because a packet we cannot
//! read is one we cannot safely rewrite either. And a frame with
//! nothing to say never gets an XMP made for it.

use std::ops::Range;
use std::path::{Path, PathBuf};

use greycard_core::exif;
use greycard_core::raw::Orientation;

use greycard_edit::meta::{
    Flag, Label, Meta, Place, Position, STARS, flat_words, join_parts, keyword, lightroom_paths,
    literal, parts, same,
};
pub use greycard_edit::xmp::{Adopted, Culled};
use greycard_edit::{Error, Result};

/// The XMP basic namespace: `xmp:Rating` and `xmp:Label`.
const XMP: &str = "http://ns.adobe.com/xap/1.0/";
/// Dublin Core: `dc:subject`, `dc:title`, `dc:description`.
const DC: &str = "http://purl.org/dc/elements/1.1/";
const RDF: &str = "http://www.w3.org/1999/02/22-rdf-syntax-ns#";
/// Lightroom's own, for the keyword paths it keeps beside the flat
/// list (`lr:hierarchicalSubject`).
const LR: &str = "http://ns.adobe.com/lightroom/1.0/";
/// digiKam's, for its copy of the keyword paths (`digiKam:TagsList`).
const DIGIKAM: &str = "http://www.digikam.org/ns/1.0/";
/// The TIFF namespace, for `tiff:Orientation`: the EXIF tag as XMP
/// spells it, which is what Lightroom, Bridge and exiftool read.
const TIFF: &str = "http://ns.adobe.com/tiff/1.0/";
/// The EXIF namespace, for `exif:DateTimeOriginal`.
const EXIF: &str = "http://ns.adobe.com/exif/1.0/";
/// Photoshop's, for `photoshop:DateCreated`, the one of the three
/// dates IPTC readers look at.
const PHOTOSHOP: &str = "http://ns.adobe.com/photoshop/1.0/";
/// IPTC Core's, for the sublocation, `Iptc4xmpCore:Location`.
const IPTC_CORE: &str = "http://iptc.org/std/Iptc4xmpCore/1.0/xmlns/";
/// Greycard's own, shared with the packet an export carries (§51).
/// The pick flag lives here because standard XMP has nowhere for it.
pub const GREYCARD: &str = greycard_core::exif::NAMESPACE;

/// One property this module owns. Everything else in a packet is
/// somebody else's and is never touched.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Prop {
    Rating,
    Label,
    Flag,
    /// The flat words, `dc:subject`.
    Subject,
    /// Lightroom's paths, `lr:hierarchicalSubject`.
    Hierarchical,
    /// digiKam's paths, `digiKam:TagsList`: rewritten, never added.
    TagsList,
    Title,
    Description,
    Orientation,
    /// The capture time's shift, in seconds, under greycard's own
    /// namespace: the one statement about the time this module reads.
    TimeShift,
    /// The three dates the shifted capture time is written to. Never
    /// read: see the module's notes on the capture time.
    DateTimeOriginal,
    CreateDate,
    DateCreated,
    /// The location's four, each a text: `Iptc4xmpCore:Location`, and
    /// Photoshop's `City`, `State` and `Country`.
    Sublocation,
    City,
    State,
    Country,
    /// The position, under greycard's own namespace: what is read back
    /// as the frame's.
    Position,
    /// EXIF's GPS tags, what other tools read the position from.
    GpsVersionId,
    GpsLatitude,
    GpsLongitude,
    GpsAltitudeRef,
    GpsAltitude,
    /// Another tool's GPS tags as they were before a position set here
    /// was written over them, under greycard's own namespace: put back
    /// when the position goes.
    OtherGps,
}

impl Prop {
    const ALL: [Prop; 24] = [
        Prop::Rating,
        Prop::Label,
        Prop::Flag,
        Prop::Subject,
        Prop::Hierarchical,
        Prop::TagsList,
        Prop::Title,
        Prop::Description,
        Prop::Orientation,
        Prop::TimeShift,
        Prop::DateTimeOriginal,
        Prop::CreateDate,
        Prop::DateCreated,
        Prop::Sublocation,
        Prop::City,
        Prop::State,
        Prop::Country,
        Prop::Position,
        Prop::GpsVersionId,
        Prop::GpsLatitude,
        Prop::GpsLongitude,
        Prop::GpsAltitudeRef,
        Prop::GpsAltitude,
        Prop::OtherGps,
    ];

    /// The location's four.
    const PLACE: [Prop; 4] = [Prop::Sublocation, Prop::City, Prop::State, Prop::Country];

    fn ns(self) -> &'static str {
        match self {
            Prop::Rating | Prop::Label | Prop::CreateDate => XMP,
            Prop::Flag | Prop::TimeShift | Prop::Position | Prop::OtherGps => GREYCARD,
            Prop::Orientation => TIFF,
            Prop::DateTimeOriginal
            | Prop::GpsVersionId
            | Prop::GpsLatitude
            | Prop::GpsLongitude
            | Prop::GpsAltitudeRef
            | Prop::GpsAltitude => EXIF,
            Prop::DateCreated | Prop::City | Prop::State | Prop::Country => PHOTOSHOP,
            Prop::Sublocation => IPTC_CORE,
            Prop::Subject | Prop::Title | Prop::Description => DC,
            Prop::Hierarchical => LR,
            Prop::TagsList => DIGIKAM,
        }
    }

    /// The prefix to use when the file binds none for the namespace.
    fn prefix(self) -> &'static str {
        match self.ns() {
            XMP => "xmp",
            GREYCARD => "greycard",
            TIFF => "tiff",
            EXIF => "exif",
            PHOTOSHOP => "photoshop",
            IPTC_CORE => "Iptc4xmpCore",
            LR => "lr",
            DIGIKAM => "digiKam",
            _ => "dc",
        }
    }

    fn name(self) -> &'static str {
        match self {
            Prop::Rating => "Rating",
            Prop::Label => "Label",
            Prop::Flag => "Flag",
            Prop::Subject => "subject",
            Prop::Hierarchical => "hierarchicalSubject",
            Prop::TagsList => "TagsList",
            Prop::Title => "title",
            Prop::Description => "description",
            Prop::Orientation => "Orientation",
            Prop::TimeShift => "TimeShift",
            Prop::DateTimeOriginal => "DateTimeOriginal",
            Prop::CreateDate => "CreateDate",
            Prop::DateCreated => "DateCreated",
            Prop::Sublocation => "Location",
            Prop::City => "City",
            Prop::State => "State",
            Prop::Country => "Country",
            Prop::Position => "Position",
            Prop::GpsVersionId => "GPSVersionID",
            Prop::GpsLatitude => "GPSLatitude",
            Prop::GpsLongitude => "GPSLongitude",
            Prop::GpsAltitudeRef => "GPSAltitudeRef",
            Prop::GpsAltitude => "GPSAltitude",
            Prop::OtherGps => "OtherGPS",
        }
    }

    /// The meta's field a location property is, when it is one.
    fn place(self) -> Option<greycard_edit::meta::Text> {
        use greycard_edit::meta::Text;
        Some(match self {
            Prop::Sublocation => Text::Sublocation,
            Prop::City => Text::City,
            Prop::State => Text::State,
            Prop::Country => Text::Country,
            _ => return None,
        })
    }

    /// Whether the value is one word, so it can sit in an attribute.
    /// The others are `rdf:Bag`s and `rdf:Alt`s and cannot.
    fn scalar(self) -> bool {
        !matches!(self, Prop::Title | Prop::Description) && !self.is_keywords()
    }

    /// One of the three the keywords are written to.
    fn is_keywords(self) -> bool {
        matches!(self, Prop::Subject | Prop::Hierarchical | Prop::TagsList)
    }

    /// One of the three dates the capture time is written to.
    fn is_date(self) -> bool {
        matches!(
            self,
            Prop::DateTimeOriginal | Prop::CreateDate | Prop::DateCreated
        )
    }

    /// One of EXIF's GPS tags, or greycard's keeping of another tool's:
    /// written only while the position is ours ([`GpsWrite::of`]).
    fn is_gps(self) -> bool {
        matches!(
            self,
            Prop::GpsVersionId
                | Prop::GpsLatitude
                | Prop::GpsLongitude
                | Prop::GpsAltitudeRef
                | Prop::GpsAltitude
                | Prop::OtherGps
        )
    }

    fn index(self) -> usize {
        Prop::ALL.iter().position(|p| *p == self).unwrap_or(0)
    }

    fn bit(self) -> u32 {
        1 << self.index()
    }
}

/// How a frame stands: the tag the camera wrote, and the quarter
/// turns clockwise this build has put on top of it (§117's rule, on
/// the sidecar beside the edit).
///
/// `tiff:Orientation` is the two composed, which is the value every
/// other tool expects to read.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Turn {
    pub camera: Orientation,
    /// 0 to 3.
    pub quarters: u8,
}

impl Turn {
    pub fn new(camera: Orientation, quarters: u8) -> Self {
        Self {
            camera,
            quarters: quarters % 4,
        }
    }

    /// What the frame shows as: the tag a camera that had held the
    /// body this way up would have written.
    pub fn shown(self) -> Orientation {
        self.camera.turned(i32::from(self.quarters))
    }
}

/// Which property a namespace and a name are, if either is ours.
fn prop_of(ns: Option<&str>, name: &str) -> Option<Prop> {
    Prop::ALL
        .into_iter()
        .find(|p| ns == Some(p.ns()) && p.name() == name)
}

/// The scalar a property should be written as, or None when the meta
/// says nothing under it. `when` is the capture time to write to the
/// three dates, in EXIF's form, when they are to be written at all
/// ([`dates_for`]); `gps` what the GPS tags say, when they are ours
/// to write ([`GpsWrite::of`]).
fn scalar_value(
    prop: Prop,
    meta: &Meta,
    turn: Option<Turn>,
    when: Option<&str>,
    gps: &GpsWrite,
) -> Option<String> {
    match prop {
        Prop::TimeShift => (meta.time_shift != 0).then(|| meta.time_shift.to_string()),
        Prop::DateTimeOriginal | Prop::CreateDate | Prop::DateCreated => {
            when.map(greycard_core::exif::iso_8601)
        }
        // Always written when the caller knows the frame's tag, turn
        // or no turn: it is the field's own meaning rather than
        // something this build has to say, and leaving a stale one
        // behind after a turn is taken back would be worse than
        // writing the plain truth every time.
        Prop::Orientation => turn.map(|t| t.shown().to_exif().to_string()),
        // The stars when there are stars; -1, the reject every other
        // tool knows, when there are none and the frame is rejected.
        Prop::Rating => match (meta.rating, meta.flag) {
            (0, Flag::Reject) => Some("-1".into()),
            (0, _) => None,
            (stars, _) => Some(stars.to_string()),
        },
        Prop::Label => (meta.label != Label::None).then(|| meta.label.name().to_string()),
        Prop::Sublocation | Prop::City | Prop::State | Prop::Country => prop
            .place()
            .map(|t| meta.text(t))
            .filter(|t| !t.is_empty())
            .map(str::to_string),
        Prop::Flag => match meta.flag {
            Flag::None => None,
            Flag::Pick => Some("pick".into()),
            Flag::Reject => Some("reject".into()),
        },
        Prop::Position => meta.position.map(|p| match p {
            Place::At(p) => position_text(p),
            Place::Withheld => WITHHELD.into(),
        }),
        Prop::GpsVersionId => gps.tags.version.clone(),
        Prop::GpsLatitude => gps.tags.lat.clone(),
        Prop::GpsLongitude => gps.tags.lon.clone(),
        Prop::GpsAltitudeRef => gps.tags.alt_ref.clone(),
        Prop::GpsAltitude => gps.tags.alt.clone(),
        Prop::OtherGps => gps.kept.as_ref().map(GpsTags::text),
        _ => None,
    }
}

/// What a write puts in the GPS tags, while they are ours, and what it
/// keeps of another tool's in `greycard:OtherGPS`.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
struct GpsWrite {
    tags: GpsTags,
    kept: Option<GpsTags>,
}

impl GpsWrite {
    /// The GPS tags written for `meta` over the packet `file` (none for
    /// a new file), or None where they are another tool's and are left
    /// as they are: while no place is set here and the file holds none
    /// of ours. A place set here goes in the tags, and another tool's
    /// that it goes over are kept, so they come back as they were when
    /// the place goes again (undone, or cleared, which leaves another
    /// tool's in the file as it always has); with nothing of theirs to
    /// put back, the tags go with ours.
    fn of(meta: &Meta, file: Option<&Packet>) -> Option<GpsWrite> {
        let ours_on_file = file.is_some_and(|p| matches!(p.meta.position, Some(Place::At(_))));
        let theirs = match file {
            Some(p) if ours_on_file => p.gps_kept.clone(),
            Some(p) => Some(p.gps_said.clone()).filter(|t| *t != GpsTags::default()),
            None => None,
        };
        match set_here(meta) {
            Some(p) => Some(GpsWrite {
                tags: GpsTags::of(p),
                kept: theirs,
            }),
            None if ours_on_file => Some(GpsWrite {
                tags: theirs.unwrap_or_default(),
                kept: None,
            }),
            None => None,
        }
    }
}

/// The GPS tags' version written beside them: EXIF 2.3's.
const GPS_VERSION: &str = "2.3.0.0";

/// What `greycard:Position` says of a position withheld here.
const WITHHELD: &str = "none";

/// The place set here, when the frame has one: what the GPS tags say.
fn set_here(meta: &Meta) -> Option<Position> {
    meta.position.and_then(Place::at)
}

/// A position as `greycard:Position` holds it: `lat,lon` in decimal
/// degrees, and `,alt` in metres when it has one.
fn position_text(p: Position) -> String {
    match p.alt() {
        Some(alt) => format!("{},{},{alt}", p.lat(), p.lon()),
        None => format!("{},{}", p.lat(), p.lon()),
    }
}

/// [`position_text`] read back; none when it is not a position.
fn position_of(text: &str) -> Option<Position> {
    let parts: Vec<f64> = text
        .split(',')
        .map(|p| p.trim().parse::<f64>().ok())
        .collect::<Option<_>>()?;
    match parts[..] {
        [lat, lon] => Position::new(lat, lon, None),
        [lat, lon, alt] => Position::new(lat, lon, Some(alt)),
        _ => None,
    }
}

/// A latitude or longitude as XMP's GPS coordinate: whole degrees, the
/// minutes to six places, and `pos` or `neg` for the side of the
/// equator or the meridian.
fn degrees_minutes(value: f64, pos: char, neg: char) -> String {
    let a = value.abs();
    let degrees = a.trunc();
    let side = if value < 0.0 { neg } else { pos };
    format!("{},{:.6}{side}", degrees as u32, (a - degrees) * 60.0)
}

// -- reading ---------------------------------------------------------

/// What a packet said, and which of the six properties it said
/// anything about at all.
///
/// The difference matters: a tool that adds one property of its own
/// to a sidecar has not thereby cleared the five it never mentions.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Packet {
    /// The fields as the packet gives them; the ones it was silent
    /// about are at their defaults and mean nothing.
    pub meta: Meta,
    /// What `tiff:Orientation` said, when it said anything: the
    /// frame's whole orientation, camera tag and turn together.
    /// [`Packet::turn_over`] takes the turn back out of it.
    orientation: Orientation,
    present: u32,
    /// EXIF's GPS tags as the packet gives them, each as written: what
    /// [`Packet::gps`] makes a position of.
    gps_said: GpsTags,
    /// Another tool's GPS tags that a position set here went over
    /// (`greycard:OtherGPS`), to be put back when it goes.
    gps_kept: Option<GpsTags>,
    /// The number `xmp:Rating` gave, rounded and before it was held to
    /// the stars or read as a reject, when it gave one.
    rating_said: Option<i64>,
    /// The three keyword properties as the packet gave them, settled
    /// into the meta's keywords once the whole packet is read
    /// ([`keywords_read`]).
    said: Said,
}

/// The keyword properties' items as a packet gives them, each None
/// when the packet has none of that property.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
struct Said {
    flat: Option<Vec<String>>,
    lightroom: Option<Vec<String>>,
    digikam: Option<Vec<String>>,
    /// The packet is one greycard made (`x:xmptk="greycard"`), whose
    /// `dc:subject` a build before the paths wrote slash paths into.
    greycard: bool,
    /// The packet was last written by Adobe's toolkit (`x:xmptk`
    /// begins `Adobe XMP Core`: Lightroom, Bridge, Camera Raw), which
    /// keeps the two lists together itself and leaves out of
    /// `dc:subject` a keyword whose Include on Export is off. Its paths
    /// are the whole truth ([`keywords_read`]).
    adobe: bool,
}

impl Said {
    fn take(&mut self, prop: Prop, items: Vec<String>) {
        let into = match prop {
            Prop::Hierarchical => &mut self.lightroom,
            Prop::TagsList => &mut self.digikam,
            _ => &mut self.flat,
        };
        // The last one said has the last word, as for any field.
        *into = Some(items);
    }

    /// The paths that say the keywords, each as the meta keeps a
    /// keyword: Lightroom's split at its `|` alone ([`lightroom_parts`]),
    /// and digiKam's, at its `/`, only in a file with none of
    /// Lightroom's, since a tool that writes both may have left one of
    /// them stale. Another tool's own tags ([`internal`]) are not among
    /// them. A `/` in a part of Lightroom's (`Music|AC/DC`) is a slash
    /// within the part.
    fn paths(&self) -> impl Iterator<Item = String> + '_ {
        let index = self.index();
        let lightroom = self
            .lightroom
            .iter()
            .flatten()
            .filter(|e| !internal(e, '|'))
            .map(move |e| join_parts(lightroom_parts(e, &index)));
        let digikam = self
            .digikam
            .iter()
            .filter(|_| self.lightroom.is_none())
            .flatten()
            .filter(|e| !internal(e, '/'))
            .map(|e| join_parts(e.split('/')));
        lightroom.chain(digikam).filter(|k| !k.is_empty())
    }

    /// The flat words indexed for reading the Lightroom entries.
    fn index(&self) -> FlatIndex {
        FlatIndex::new(
            self.flat.as_deref().unwrap_or_default(),
            self.lightroom.iter().flatten(),
        )
    }

    /// `dc:subject`'s words as [`word_key`] compares them, under the
    /// keywords' case rule and whatever the spaces around a `|`.
    fn flat_keys(&self) -> std::collections::HashSet<String> {
        self.flat.iter().flatten().map(|w| word_key(w)).collect()
    }

    /// The keywords an Adobe tool keeps out of the flat list (Include
    /// on Export off): its paths whose leaf `dc:subject` does not
    /// hold. Read as keywords all the same ([`keywords_read`]), and
    /// kept out of `dc:subject` again when we write the file
    /// ([`keyword_items`]). With no `dc:subject` at all, every path:
    /// none is exported. None in another tool's packet.
    fn held(&self) -> Vec<String> {
        if !self.adobe {
            return Vec::new();
        }
        let flat = self.flat_keys();
        self.paths()
            .filter(|p| {
                !parts(p)
                    .last()
                    .is_some_and(|leaf| flat.contains(&word_key(leaf)))
            })
            .collect()
    }

    /// The keywords as a build before the paths read them: the flat
    /// words of `dc:subject` alone, normalized as the meta keeps them.
    /// None when the packet has no `dc:subject`.
    fn flat_only(&self) -> Option<Vec<String>> {
        let mut meta = Meta::default();
        meta.set_keywords(self.flat.clone()?);
        Some(meta.keywords)
    }
}

/// A keyword or a piece of one as the reader matches it: lowercased
/// ([`same`]'s rule) and trimmed around each `|`, so the flat word
/// `A | B`, the path part `A|B`, and the run of pieces `A`, `B` are one
/// word to [`lightroom_parts`], [`Said::flat_keys`], and
/// [`keywords_read`] alike.
fn word_key(word: &str) -> String {
    word.split('|')
        .map(|p| p.trim().to_lowercase())
        .collect::<Vec<_>>()
        .join("|")
}

/// A packet's flat words as [`lightroom_parts`] matches runs of an
/// entry's pieces against them: each piece lowercased and trimmed once
/// ([`word_key`]) and named by a number, and the words a trie of those
/// numbers. Built once for the packet's entries, with one budget of
/// trie steps for all of them ([`Steps`]).
struct FlatIndex {
    ids: std::collections::HashMap<String, u32>,
    /// Per node, its children by piece number, sorted; node 0 the root.
    children: Vec<Vec<(u32, u32)>>,
    /// Whether a word ends at the node.
    ends: Vec<bool>,
    steps: Steps,
}

/// The trie steps [`lightroom_parts`] may still take over one packet:
/// a few per byte of the words and entries, and a floor no real
/// keyword list reaches, so a crafted packet costs the reader time in
/// proportion to its size. Past it an entry is split at every `|`.
struct Steps {
    left: std::cell::Cell<usize>,
    #[cfg(test)]
    taken: std::cell::Cell<usize>,
}

impl Steps {
    fn new(bytes: usize) -> Self {
        Self {
            left: std::cell::Cell::new(bytes.saturating_mul(4).saturating_add(1 << 16)),
            #[cfg(test)]
            taken: std::cell::Cell::new(0),
        }
    }

    /// Takes one step; false when none is left.
    fn take(&self) -> bool {
        let left = self.left.get();
        if left == 0 {
            return false;
        }
        self.left.set(left - 1);
        #[cfg(test)]
        self.taken.set(self.taken.get() + 1);
        true
    }
}

/// The number of a piece no flat word holds.
const NO_PIECE: u32 = u32::MAX;

impl FlatIndex {
    /// The index of `flat`, with a budget for `entries` read against it.
    fn new<'a>(flat: &[String], entries: impl IntoIterator<Item = &'a String>) -> Self {
        let mut index = Self {
            ids: std::collections::HashMap::new(),
            children: vec![Vec::new()],
            ends: vec![false],
            steps: Steps::new(0),
        };
        let mut bytes: usize = entries.into_iter().map(String::len).sum();
        for word in flat {
            bytes += word.len();
            let mut node = 0;
            for piece in word.split('|') {
                let key = piece.trim().to_lowercase();
                let next = index.ids.len() as u32;
                let id = *index.ids.entry(key).or_insert(next);
                node = match index.children[node].binary_search_by_key(&id, |&(p, _)| p) {
                    Ok(at) => index.children[node][at].1 as usize,
                    Err(at) => {
                        let child = index.children.len();
                        index.children[node].insert(at, (id, child as u32));
                        index.children.push(Vec::new());
                        index.ends.push(false);
                        child
                    }
                };
            }
            index.ends[node] = true;
        }
        index.steps = Steps::new(bytes);
        index
    }

    fn id(&self, piece: &str) -> u32 {
        self.ids
            .get(&piece.to_lowercase())
            .copied()
            .unwrap_or(NO_PIECE)
    }

    fn child(&self, node: usize, id: u32) -> Option<usize> {
        let children = &self.children[node];
        children
            .binary_search_by_key(&id, |&(p, _)| p)
            .ok()
            .map(|at| children[at].1 as usize)
    }

    /// Whether a single piece is a flat word.
    fn is_word(&self, id: u32) -> bool {
        self.child(0, id).is_some_and(|node| self.ends[node])
    }
}

/// A Lightroom entry's parts: split at its `|`, and where a piece is
/// not one of the flat words, the pieces joined back where that makes
/// every part one of them, fewest parts first, so a keyword with a `|`
/// of its own (`Music|A|B` beside the flat word `A|B`) reads back
/// whole. Split at every `|` when that leaves every part a flat word,
/// or when no joining does (a part kept out of the flat list). A run
/// matches a word whatever the spaces around its `|` ([`word_key`]),
/// and is kept as the entry spells it, so `Music|A | B` beside `A | B`
/// reads back as `Music/A | B`. Where two cuts make as few parts, the
/// one whose last part is shortest wins: `A|B|C` beside `A`, `C`,
/// `A|B`, and `B|C` reads `A|B`, `C` (a build before 2026-12-20 took
/// the longest, `A`, `B|C`). Either way the keywords written back from
/// a read read the same again.
///
/// The runs are walked in a trie of the words ([`FlatIndex`]) from
/// each place a part can start, so the cost is the trie steps taken,
/// one for each piece a run reaches that still begins some word: a
/// part with many `|` of its own reads back whole like one with a few.
/// Once the packet's [`Steps`] are spent, an entry is split at every
/// `|`.
fn lightroom_parts(entry: &str, index: &FlatIndex) -> Vec<String> {
    let raw: Vec<&str> = entry.split('|').collect();
    let pieces: Vec<&str> = raw.iter().map(|p| p.trim()).collect();
    let split = |pieces: Vec<&str>| pieces.into_iter().map(str::to_string).collect();
    let ids: Vec<u32> = pieces.iter().map(|p| index.id(p)).collect();
    if ids.iter().all(|&id| index.is_word(id)) {
        return split(pieces);
    }
    let n = pieces.len();
    // best[i]: the fewest parts the first i pieces make, and where the
    // last of them starts. Every run into `end` starts before it, so
    // best[start] is settled when its runs are walked; a tie replaces
    // the best so far, so the latest start, the shortest last part,
    // wins.
    let mut best: Vec<Option<(usize, usize)>> = vec![None; n + 1];
    best[0] = Some((0, 0));
    for start in 0..n {
        let Some((count, _)) = best[start] else {
            continue;
        };
        let mut node = 0;
        for end in start + 1..=n {
            if !index.steps.take() {
                return split(pieces);
            }
            let Some(next) = index.child(node, ids[end - 1]) else {
                break;
            };
            node = next;
            if index.ends[node] && best[end].is_none_or(|(c, _)| count < c) {
                best[end] = Some((count + 1, start));
            }
        }
    }
    if best[n].is_none() {
        return split(pieces);
    }
    let mut out = Vec::new();
    let mut end = n;
    while end > 0 {
        let (_, start) = best[end].unwrap_or((0, 0));
        out.push(raw[start..end].join("|").trim().to_string());
        end = start;
    }
    out.reverse();
    out
}

/// Whether a path, its parts split at `sep`, is another tool's
/// bookkeeping rather than a keyword: darktable's `darktable|...` tags
/// and digiKam's `_Digikam_Internal_Tags_/...`. Never read as keywords,
/// never written as ours, and left in a file that has them.
fn internal(entry: &str, sep: char) -> bool {
    let first = entry.split(sep).next().unwrap_or_default().trim();
    same(first, "darktable") || same(first, "_Digikam_Internal_Tags_")
}

/// Whether a word in `dc:subject` reads as a path a build before the
/// paths wrote there: slashes between parts none of which is empty, so
/// `Places/Skye` does and `https://example.com` and `/` do not.
fn legacy_path(word: &str) -> bool {
    word.contains('/') && word.split('/').all(|p| !p.trim().is_empty())
}

/// The keywords three properties say together: the paths first, in
/// their order ([`Said::paths`]), and then `dc:subject`'s flat words,
/// but a word that is a part of a path, which is implied by it. What
/// [`lightroom_paths`] writes is every keyword in order once one has a
/// parent, so a packet written here reads back as the list it was
/// written from. An empty `dc:subject` is a tool saying there are no
/// keywords, whatever paths sit beside it.
///
/// A path whose leaf `dc:subject` does not hold means one of two
/// things, and the packet's last writer tells them apart. Adobe's
/// toolkit ([`Said::adobe`]) leaves out a keyword whose Include on
/// Export is off and keeps the paths whole, so there every path stands
/// ([`Said::held`]). Every other writer of paths we know (darktable,
/// digiKam, ours) puts every leaf in `dc:subject`, so there the missing
/// leaf is a keyword a tool that knows only the flat list took out,
/// and the stale path does not bring it back. A packet that names no
/// toolkit is read the second way. With no `dc:subject` at all, the
/// paths stand.
///
/// A word of `dc:subject` is one keyword, never split: `AC/DC`,
/// `f/2.8`, and a URL each stay a word ([`literal`]). The one
/// exception is our own earlier writer's: in a packet greycard made
/// with no paths beside its flat words, a word that reads as a path
/// ([`legacy_path`]) is the path a build before the paths wrote there
/// whole.
fn keywords_read(said: &Said) -> Vec<String> {
    let flat: &[String] = said.flat.as_deref().unwrap_or_default();
    if said.flat.is_some() && flat.is_empty() {
        return Vec::new();
    }
    let legacy = said.greycard && said.lightroom.is_none() && said.digikam.is_none();
    let words: Vec<String> = flat
        .iter()
        .map(|w| {
            if legacy && legacy_path(w) {
                keyword(w)
            } else {
                literal(w)
            }
        })
        .filter(|w| !w.is_empty())
        .collect();
    // Each set is built once, so a packet of many keywords reads in
    // time in proportion to its size. `same` is equality after
    // lowercasing.
    let flat_keys = said.flat_keys();
    let mut out: Vec<String> = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for path in said.paths() {
        let leaf = parts(&path).pop().unwrap_or_default();
        let stands = said.flat.is_none() || said.adobe || flat_keys.contains(&word_key(&leaf));
        if stands && seen.insert(path.to_lowercase()) {
            out.push(path);
        }
    }
    // Whether a flat word is a part of a path, or a run of its parts
    // (a word with a `|` of its own, which Lightroom's form split).
    // Compared as `lightroom_parts` matches ([`word_key`]).
    let path_keys: Vec<Vec<String>> = out
        .iter()
        .map(|p| parts(p).iter().map(|part| word_key(part)).collect())
        .collect();
    let part_keys: std::collections::HashSet<&String> = path_keys.iter().flatten().collect();
    // A word with a `|` that is not a whole part is a run of parts
    // only if one path holds its pieces in a row: those words are
    // asked together ([`runs_held`]), and only when there is one.
    // Each word is implied, not, or the run it asks about.
    let words: Vec<(String, std::result::Result<bool, Vec<String>>)> = words
        .into_iter()
        .map(|word| {
            let asks = match parts(&word).as_slice() {
                [one] if part_keys.contains(&word_key(one)) => Ok(true),
                [one] if one.contains('|') => Err(one.split('|').map(word_key).collect()),
                _ => Ok(false),
            };
            (word, asks)
        })
        .collect();
    let runs: Vec<&[String]> = words
        .iter()
        .filter_map(|(_, asks)| asks.as_ref().err().map(Vec::as_slice))
        .collect();
    let mut held = if runs.is_empty() {
        Vec::new()
    } else {
        runs_held(&path_keys, &runs)
    }
    .into_iter();
    for (word, asks) in words {
        let implied = asks.unwrap_or_else(|_| held.next().unwrap_or(false));
        if !implied && !seen.contains(&word.to_lowercase()) {
            out.push(word);
        }
    }
    out
}

#[cfg(test)]
thread_local! {
    /// How many times [`runs_held`] built its automaton on this thread.
    static RUNS_BUILT: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// For each word, a list of keys ([`word_key`]), whether some path
/// holds its keys in a row. An Aho–Corasick automaton over the words,
/// which the paths are run through once, so the time is in proportion
/// to the words' and the paths' total length and the memory to the
/// words' alone: a packet's paths and flat words are untrusted, and
/// comparing each word with every path took seconds for half a
/// megabyte. The moves are one map for the whole automaton, and each
/// state is a few numbers.
fn runs_held(paths: &[Vec<String>], words: &[&[String]]) -> Vec<bool> {
    use std::collections::HashMap;
    #[cfg(test)]
    RUNS_BUILT.with(|n| n.set(n.get() + 1));
    // The trie of the words: each state's parent, the key that leads
    // to it, and its depth; the root is state 0.
    let mut ids: HashMap<&str, u32> = HashMap::new();
    let mut moves: HashMap<(u32, u32), u32> = HashMap::new();
    let (mut parent, mut key, mut depth) = (vec![0u32], vec![0u32], vec![0u32]);
    let mut ends = Vec::with_capacity(words.len());
    for word in words {
        let mut at = 0u32;
        for k in *word {
            let next = ids.len() as u32;
            let id = *ids.entry(k.as_str()).or_insert(next);
            at = *moves.entry((at, id)).or_insert_with(|| {
                parent.push(at);
                key.push(id);
                depth.push(depth[at as usize] + 1);
                parent.len() as u32 - 1
            });
        }
        ends.push(at);
    }
    // The states shallowest first, and each one's failure link: the
    // longest proper suffix of its keys that is a state too.
    let mut order: Vec<u32> = (1..parent.len() as u32).collect();
    order.sort_by_key(|&s| depth[s as usize]);
    let mut fail = vec![0u32; parent.len()];
    let step = |fail: &[u32], mut at: u32, id: u32| loop {
        if let Some(&to) = moves.get(&(at, id)) {
            break to;
        }
        if at == 0 {
            break 0;
        }
        at = fail[at as usize];
    };
    for &s in &order {
        let p = parent[s as usize];
        if p != 0 {
            fail[s as usize] = step(&fail, fail[p as usize], key[s as usize]);
        }
    }
    // Each path run through it; a state reached means every state on
    // its failure chain was matched there too, which is carried down
    // the chain deepest first.
    let mut hit = vec![false; parent.len()];
    for path in paths {
        let mut at = 0u32;
        for k in path {
            at = match ids.get(k.as_str()) {
                Some(&id) => step(&fail, at, id),
                None => 0,
            };
            hit[at as usize] = true;
        }
    }
    for &s in order.iter().rev() {
        if hit[s as usize] {
            hit[fail[s as usize] as usize] = true;
        }
    }
    ends.iter().map(|&e| e != 0 && hit[e as usize]).collect()
}

impl Packet {
    fn has(&self, prop: Prop) -> bool {
        self.present & prop.bit() != 0
    }

    /// The quarter turns this packet asks for on a frame whose
    /// camera tag is `camera`, when it said anything about the
    /// orientation at all and a quarter turn can get there.
    ///
    /// None when the packet was silent, and none when the value it
    /// carries is the frame mirrored: a mirror is not a turn, and
    /// this build would rather leave the sidecar's turn where it is
    /// than pretend a flip is a quarter of one.
    pub fn turn_over(&self, camera: Orientation) -> Option<u8> {
        self.has(Prop::Orientation)
            .then(|| self.orientation.turns_from(camera))
            .flatten()
    }

    /// What `tiff:Orientation` said, when it said anything: the
    /// orientation the frame is shown at in the tool that wrote it.
    pub fn orientation(&self) -> Option<Orientation> {
        self.has(Prop::Orientation).then_some(self.orientation)
    }

    fn mark(&mut self, prop: Prop) {
        self.present |= prop.bit();
    }

    /// Whether the packet carried any of the six at all.
    pub fn says_anything(&self) -> bool {
        self.present != 0
    }

    /// The stars `xmp:Rating` gave as a camera means them: 1 to 5, and
    /// none for 0, for a reject's -1, and for a number past five, which
    /// is no rating a camera gives. None when the packet gave none.
    fn camera_stars(&self) -> Option<Option<u8>> {
        self.rating_said.map(stars_of)
    }

    /// Whether the packet carried `xmp:Rating` at all, 0 included.
    pub(crate) fn rates(&self) -> bool {
        self.has(Prop::Rating)
    }

    /// Whether the packet says what the keywords are.
    pub(crate) fn says_keywords(&self) -> bool {
        self.has(Prop::Subject)
    }

    /// The keywords as Lightroom keeps them, whatever toolkit wrote the
    /// packet last: every path, a leaf left out of `dc:subject` (Include
    /// on Export off) included. For a packet known to be Lightroom's,
    /// its develop taken over ([`crate::lightroom::beside`]).
    pub(crate) fn lightroom_keywords(&self) -> Vec<String> {
        let said = Said {
            adobe: true,
            ..self.said.clone()
        };
        keywords_read(&said)
    }

    /// This packet's word laid over `base`: the fields it carried
    /// replace `base`'s, and the ones it was silent about keep
    /// theirs.
    pub fn over(&self, base: &Meta) -> Meta {
        let mut out = base.clone();
        if self.has(Prop::Rating) {
            out.rating = self.meta.rating;
        }
        if self.has(Prop::Label) {
            out.label = self.meta.label;
        }
        if self.has(Prop::Flag) {
            out.flag = self.meta.flag;
        }
        if self.has(Prop::Subject) {
            out.keywords.clone_from(&self.meta.keywords);
        }
        if self.has(Prop::Title) {
            out.title.clone_from(&self.meta.title);
        }
        if self.has(Prop::Description) {
            out.caption.clone_from(&self.meta.caption);
        }
        if self.has(Prop::TimeShift) {
            out.time_shift = self.meta.time_shift;
        }
        if self.has(Prop::Position) {
            out.position = self.meta.position;
        }
        for prop in Prop::PLACE {
            if self.has(prop)
                && let Some(field) = prop.place()
            {
                out.put_text(field, self.meta.text(field));
            }
        }
        out
    }
}

/// The GPS tags a packet carried, each as written: another tool's word
/// on the position, or ours beside `greycard:Position`.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
struct GpsTags {
    version: Option<String>,
    lat: Option<String>,
    lon: Option<String>,
    alt: Option<String>,
    alt_ref: Option<String>,
}

impl GpsTags {
    /// The tags greycard writes for `p`: EXIF 2.3's version, and an
    /// altitude's two only when it has one.
    fn of(p: Position) -> GpsTags {
        GpsTags {
            version: Some(GPS_VERSION.into()),
            lat: Some(degrees_minutes(p.lat(), 'N', 'S')),
            lon: Some(degrees_minutes(p.lon(), 'E', 'W')),
            alt: p
                .alt()
                .map(|a| format!("{}/1000", (a.abs() * 1e3).round() as i64)),
            alt_ref: p.alt().map(|a| if a < 0.0 { "1" } else { "0" }.into()),
        }
    }

    /// Each tag and its text, by the tag's name.
    fn named(&self) -> [(Prop, &Option<String>); 5] {
        [
            (Prop::GpsVersionId, &self.version),
            (Prop::GpsLatitude, &self.lat),
            (Prop::GpsLongitude, &self.lon),
            (Prop::GpsAltitude, &self.alt),
            (Prop::GpsAltitudeRef, &self.alt_ref),
        ]
    }

    /// As `greycard:OtherGPS` keeps them: `GPSLatitude=50,49.7N`, one
    /// a tag, split by `;`, in the order of [`GpsTags::named`].
    fn text(&self) -> String {
        self.named()
            .into_iter()
            .filter_map(|(prop, text)| Some(format!("{}={}", prop.name(), text.as_deref()?)))
            .collect::<Vec<_>>()
            .join(";")
    }

    /// [`GpsTags::text`] read back; none where it names no tag.
    fn read(text: &str) -> Option<GpsTags> {
        let mut tags = GpsTags::default();
        for (name, value) in text.split(';').filter_map(|part| part.split_once('=')) {
            let value = Some(value.to_string());
            match prop_of(Some(EXIF), name.trim()) {
                Some(Prop::GpsVersionId) => tags.version = value,
                Some(Prop::GpsLatitude) => tags.lat = value,
                Some(Prop::GpsLongitude) => tags.lon = value,
                Some(Prop::GpsAltitude) => tags.alt = value,
                Some(Prop::GpsAltitudeRef) => tags.alt_ref = value,
                _ => {}
            }
        }
        (tags != GpsTags::default()).then_some(tags)
    }
}

impl Packet {
    /// The position EXIF's GPS tags give, read as an export reads them
    /// ([`exif::Position::from_xmp`]), when they give a latitude and a
    /// longitude that are a place on the globe: another tool's, to be
    /// shown as the frame's while none is set here, and never taken
    /// into the meta. An altitude that will not read is none, the place
    /// kept.
    pub fn gps(&self) -> Option<Position> {
        let said = &self.gps_said;
        exif::Position::from_xmp(
            said.lat.as_deref(),
            said.lon.as_deref(),
            said.alt.as_deref(),
            said.alt_ref.as_deref(),
        )
        .map(Position::from)
    }
}

/// 1 to 5 as stars, and anything else as none.
fn stars_of(n: i64) -> Option<u8> {
    (1..=i64::from(STARS)).contains(&n).then_some(n as u8)
}

/// The stars a camera wrote into its raw ([`greycard_core::decode::CameraRating`]):
/// the embedded packet's `xmp:Rating` when it gives one, and the EXIF
/// `Rating` tag when it does not, each as [`Packet::camera_stars`] reads
/// it, so 1 to 5 and nothing else. A packet that will not parse gives
/// nothing, and the tag stands.
pub fn camera_stars(found: &greycard_core::decode::CameraRating) -> Option<u8> {
    let said = found.packet.as_deref().and_then(|bytes| {
        let text = String::from_utf8_lossy(bytes);
        read(text.trim_end_matches(['\0', ' ', '\t', '\r', '\n']))
            .ok()?
            .camera_stars()
    });
    said.unwrap_or_else(|| found.tag.and_then(|t| stars_of(i64::from(t))))
}

/// What a file says of itself in the packet it embeds
/// ([`greycard_core::decode::CameraRating`]): a camera's stars
/// ([`camera_stars`]), and the words another program wrote into it (a
/// JPEG or a DNG Lightroom saved its metadata into).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Inside {
    /// The stars, 1 to 5, as [`camera_stars`] reads them.
    pub stars: Option<u8>,
    /// The packet's title, caption, keywords, and label, and nothing
    /// else of its meta: its rating is [`Self::stars`], and the rest is
    /// not taken from inside a file.
    pub words: Meta,
    /// The file is an export of ours: the name of the frame it was made
    /// from, as its packet's `greycard:Source` says ([`made_from`]).
    /// None for any other file.
    pub made_from: Option<String>,
}

/// [`Inside`] of what a file embeds: the packet parsed once for all
/// three, a packet that will not parse giving no words, no mark, and
/// the tag's stars.
pub fn inside(found: &greycard_core::decode::CameraRating) -> Inside {
    let text = found.packet.as_deref().map(String::from_utf8_lossy);
    let doc = text.as_deref().and_then(|text| {
        roxmltree::Document::parse(text.trim_end_matches(['\0', ' ', '\t', '\r', '\n'])).ok()
    });
    let packet = doc.as_ref().map(read_doc);
    let stars = packet
        .as_ref()
        .and_then(Packet::camera_stars)
        .unwrap_or_else(|| found.tag.and_then(|t| stars_of(i64::from(t))));
    let mut words = Meta::default();
    if let Some(packet) = &packet {
        words.fill_words(&packet.meta);
    }
    Inside {
        stars,
        words,
        made_from: doc.as_ref().and_then(made_from),
    }
}

/// The frame an export of ours was made from, by the packet it embeds:
/// `greycard:Source`, which the export writes under every metadata
/// setting but None (`greycard_core::exif::xmp`), as an element of a
/// top-level description or, rewritten by another program, an attribute
/// of one. What tells a picture we made from the camera's JPEG of the
/// same name: the pairs never take it for one. None for a packet with
/// no such property.
pub fn made_from(doc: &roxmltree::Document<'_>) -> Option<String> {
    descriptions(doc).find_map(|desc| {
        let attribute = desc
            .attributes()
            .find(|a| a.namespace() == Some(GREYCARD) && a.name() == "Source")
            .map(|a| a.value().trim().to_string());
        attribute.or_else(|| {
            desc.children()
                .find(|n| {
                    n.is_element()
                        && n.tag_name().namespace() == Some(GREYCARD)
                        && n.tag_name().name() == "Source"
                })
                .map(|n| n.text().unwrap_or_default().trim().to_string())
        })
    })
}

/// The meta an XMP packet holds. Every field falls back to its
/// default, as the `.gcd`'s does (§117): a label spelled a way this
/// build does not know costs that field and nothing else.
pub fn read(xml: &str) -> Result<Packet> {
    let doc = roxmltree::Document::parse(xml).map_err(|e| Error::Xmp(e.to_string()))?;
    Ok(read_doc(&doc))
}

/// The position a packet holds ([`exif::Position::from_xmp`]), each of the
/// four as an attribute of a top-level description or an element in
/// one. None when it holds none, and none, said in the log, when what
/// it holds will not read: a latitude with no longitude, a value out of
/// range or malformed. A bad position never costs the frame anything
/// else.
pub fn position(xml: &str) -> Option<exif::Position> {
    said_position(xml).unwrap_or_else(|why| {
        log::debug!("{why}");
        None
    })
}

/// The position in the XMP beside `frame` that is its own
/// ([`path_of`]), as [`position`] reads it; and with none there, the
/// one in the `IMG.xmp` a raw shares with its JPEGs, which the shot's
/// files share as they share a rating ([`beside`]): the same place for
/// all of them. None when neither says one that reads. Slow on a
/// share: the worker's to call, never the window's.
pub fn position_beside(frame: &Path) -> Option<exif::Position> {
    #[cfg(any(test, feature = "testing"))]
    POSITION_READS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .push((frame.to_path_buf(), std::thread::current().id()));
    let shared = || match short_of(frame, false) {
        Short::Shared(short, others) if raw_and_its_jpegs(frame, &others) => Some(short),
        _ => None,
    };
    path_of(frame)
        .and_then(|own| position_in(&own))
        .or_else(|| shared().and_then(|short| position_in(&short)))
}

/// Every [`position_beside`] asked, by the frame and the thread it was
/// asked on, for the tests that say which thread reads.
#[cfg(any(test, feature = "testing"))]
pub static POSITION_READS: std::sync::Mutex<Vec<(PathBuf, std::thread::ThreadId)>> =
    std::sync::Mutex::new(Vec::new());

/// [`position`] of the file at `path`, what keeps it from reading said
/// in the log with its name.
fn position_in(path: &Path) -> Option<exif::Position> {
    let bytes = bytes_of(path)
        .map_err(|e| log::debug!("{}: {e}", path.display()))
        .ok()?;
    said_position(&String::from_utf8_lossy(&bytes)).unwrap_or_else(|why| {
        log::debug!("{}: {why}", path.display());
        None
    })
}

/// [`position`], what is wrong with it given back rather than logged.
fn said_position(xml: &str) -> std::result::Result<Option<exif::Position>, &'static str> {
    const NAMES: [&str; 4] = [
        "GPSLatitude",
        "GPSLongitude",
        "GPSAltitude",
        "GPSAltitudeRef",
    ];
    let doc = roxmltree::Document::parse(xml).map_err(|_| "an XMP that does not parse")?;
    let mut found: [Option<String>; 4] = Default::default();
    let mut take = |ns: Option<&str>, name: &str, value: Option<&str>| {
        if ns == Some(EXIF)
            && let Some(i) = NAMES.iter().position(|n| *n == name)
            && let Some(v) = value
        {
            found[i].get_or_insert_with(|| v.to_string());
        }
    };
    for desc in descriptions(&doc) {
        for a in desc.attributes() {
            take(a.namespace(), a.name(), Some(a.value()));
        }
        for child in desc.children().filter(|n| n.is_element()) {
            take(
                child.tag_name().namespace(),
                child.tag_name().name(),
                child.text(),
            );
        }
    }
    let [latitude, longitude, altitude, altitude_ref] = &found;
    if latitude.is_none() && longitude.is_none() {
        return Ok(None);
    }
    let read = exif::Position::from_xmp(
        latitude.as_deref(),
        longitude.as_deref(),
        altitude.as_deref(),
        altitude_ref.as_deref(),
    )
    .ok_or("a position that does not read, not taken")?;
    if altitude.is_some() && read.altitude().is_none() {
        log::debug!("an altitude that does not read, left off");
    }
    Ok(Some(read))
}

/// [`read`] over a packet already parsed.
fn read_doc(doc: &roxmltree::Document<'_>) -> Packet {
    let mut packet = Packet::default();
    let toolkit = doc
        .descendants()
        .find(|n| n.has_tag_name(("adobe:ns:meta/", "xmpmeta")))
        .and_then(|n| n.attribute(("adobe:ns:meta/", "xmptk")))
        .map(str::trim);
    packet.said.greycard = toolkit == Some("greycard");
    packet.said.adobe = toolkit.is_some_and(|t| t.starts_with("Adobe XMP Core"));
    // `greycard:Flag` is the whole truth about the flag, so a -1
    // rating does not set it back to a reject once it is read.
    let mut flag_is_ours = false;
    for desc in descriptions(doc) {
        for a in desc.attributes() {
            if let Some(prop) = prop_of(a.namespace(), a.name()) {
                put(&mut packet, prop, a.value(), &mut flag_is_ours);
            }
        }
        for child in desc.children().filter(|n| n.is_element()) {
            let tag = child.tag_name();
            let Some(prop) = prop_of(tag.namespace(), tag.name()) else {
                continue;
            };
            match prop {
                // Present and empty clears: an empty `rdf:Bag` is a
                // tool saying there are no keywords, not saying
                // nothing.
                Prop::Subject | Prop::Hierarchical | Prop::TagsList => {
                    packet.said.take(prop, items(&child));
                }
                Prop::Title | Prop::Description => {
                    put(&mut packet, prop, default_text(&child), &mut flag_is_ours);
                }
                _ => {
                    if let Some(text) = child.text() {
                        put(&mut packet, prop, text, &mut flag_is_ours);
                    }
                }
            }
        }
    }
    // Said only when `dc:subject` is there or a path that is a
    // keyword is: darktable's sidecar of an untagged frame holds its
    // own `darktable|...` tags alone, which say nothing of keywords
    // and must not clear the frame's.
    if packet.said.flat.is_some() || packet.said.paths().next().is_some() {
        packet.meta.set_keywords(keywords_read(&packet.said));
        packet.mark(Prop::Subject);
    }
    packet
}

/// One value into the packet, read loosely: what makes no sense here
/// is not counted as having been said.
fn put(packet: &mut Packet, prop: Prop, value: &str, flag_is_ours: &mut bool) {
    let meta = &mut packet.meta;
    let trimmed = value.trim();
    match prop {
        // Read wide, as the `.gcd`'s rating is: a whole number, a
        // "3.0", or a thousand, all land somewhere sensible.
        // A rating that is not a number at all is not a rating that
        // was said, so nothing is taken from it either.
        Prop::Rating => {
            if let Ok(n) = trimmed.parse::<f64>() {
                let n = n.round();
                // -1 is Bridge's, darktable's and exiftool's reject,
                // and it says two things at once.
                if n < 0.0 {
                    meta.rating = 0;
                    if !*flag_is_ours {
                        meta.flag = Flag::Reject;
                    }
                    packet.mark(Prop::Flag);
                } else {
                    meta.set_rating(n.min(STARS as f64) as u8);
                }
                // Saturating: a rating of 1e30 is past five all the same.
                packet.rating_said = Some(n as i64);
                packet.mark(Prop::Rating);
            }
        }
        Prop::Label => {
            meta.label = Label::ALL
                .into_iter()
                .find(|l| l.name().eq_ignore_ascii_case(trimmed))
                .unwrap_or_default();
            packet.mark(prop);
        }
        Prop::Flag => {
            meta.flag = match trimmed.to_ascii_lowercase().as_str() {
                "pick" => Flag::Pick,
                "reject" => Flag::Reject,
                _ => Flag::None,
            };
            *flag_is_ours = true;
            packet.mark(prop);
        }
        // The trimming of these three is Meta's, not this module's,
        // so that a padded caption reads the same from either file
        // and does not churn a save.
        // One item, settled with the others once the packet is read.
        Prop::Subject | Prop::Hierarchical | Prop::TagsList => {
            packet.said.take(prop, vec![value.to_string()]);
        }
        Prop::Title => {
            meta.set_title(value);
            packet.mark(prop);
        }
        Prop::Description => {
            meta.set_caption(value);
            packet.mark(prop);
        }
        // 1 to 8, the EXIF tag. Anything else is not an orientation
        // that was said, so nothing is taken from it.
        Prop::Orientation => {
            if let Some(o) = trimmed.parse::<u16>().ok().and_then(Orientation::from_exif) {
                packet.orientation = o;
                packet.mark(prop);
            }
        }
        // Whole seconds, the shift itself and not a time: read as the
        // frame's shift, never added to the one it has, so a packet
        // this module wrote reads back as the shift it was written
        // from. A count that is not one is not a shift that was said.
        Prop::TimeShift => {
            if let Ok(n) = trimmed.parse::<i64>() {
                meta.set_time_shift(n);
                packet.mark(prop);
            }
        }
        // The dates are what the shift wrote, or another tool's word
        // on the time, and neither is a shift: the corrected time read
        // back and taken against the camera's would shift the frame a
        // second time over.
        Prop::DateTimeOriginal | Prop::CreateDate | Prop::DateCreated => {}
        // Text, trimmed as the `.gcd`'s is.
        Prop::Sublocation | Prop::City | Prop::State | Prop::Country => {
            if let Some(field) = prop.place() {
                meta.put_text(field, value);
                packet.mark(prop);
            }
        }
        // Ours, read back as the frame's position; one that is not a
        // place on the globe is not a position that was said.
        Prop::Position => {
            let place = if trimmed == WITHHELD {
                Some(Place::Withheld)
            } else {
                position_of(trimmed).map(Place::At)
            };
            if let Some(place) = place {
                meta.position = Some(place);
                packet.mark(prop);
            }
        }
        // Kept as written, for [`Packet::gps`]: never the meta's.
        Prop::GpsLatitude => packet.gps_said.lat = Some(trimmed.to_string()),
        Prop::GpsLongitude => packet.gps_said.lon = Some(trimmed.to_string()),
        Prop::GpsAltitude => packet.gps_said.alt = Some(trimmed.to_string()),
        Prop::GpsAltitudeRef => packet.gps_said.alt_ref = Some(trimmed.to_string()),
        Prop::GpsVersionId => packet.gps_said.version = Some(trimmed.to_string()),
        Prop::OtherGps => packet.gps_kept = GpsTags::read(trimmed),
    }
}

/// The packet's top-level descriptions: those inside no other. A
/// description within one is the value of some property, a struct,
/// and what it holds is not the frame's. Taken as a top-level one, a
/// property inside another of ours was read, then written over twice
/// with the outer splice dropped (found by fuzzing); and in a
/// Lightroom sidecar a profile's look keeps its own settings in one
/// ([`crate::lightroom::read`]).
pub(crate) fn descriptions<'a, 'input: 'a>(
    doc: &'a roxmltree::Document<'input>,
) -> impl Iterator<Item = roxmltree::Node<'a, 'input>> {
    let is_description = |n: &roxmltree::Node<'_, '_>| {
        n.is_element()
            && n.tag_name().namespace() == Some(RDF)
            && n.tag_name().name() == "Description"
    };
    doc.descendants()
        .filter(move |n| is_description(n) && !n.ancestors().skip(1).any(|a| is_description(&a)))
}

/// The `rdf:li` texts under a property, whichever container it uses.
/// A property written as bare text is one item, which is what a
/// hand-edited file tends to hold.
fn items(node: &roxmltree::Node<'_, '_>) -> Vec<String> {
    let Some(container) = node
        .children()
        .find(|n| n.is_element() && n.tag_name().namespace() == Some(RDF))
    else {
        return node
            .text()
            .map(str::trim)
            .filter(|t| !t.is_empty())
            .map(|t| vec![t.to_string()])
            .unwrap_or_default();
    };
    container
        .children()
        .filter(|n| n.is_element() && n.tag_name().name() == "li")
        .filter_map(|n| n.text())
        .map(str::to_string)
        .collect()
}

/// The `x-default` of an `rdf:Alt`, or the first item it has.
fn default_text<'a, 'input: 'a>(node: &roxmltree::Node<'a, 'input>) -> &'a str {
    let alt = node
        .children()
        .find(|n| n.is_element() && n.tag_name().namespace() == Some(RDF));
    let Some(alt) = alt else {
        return node.text().unwrap_or_default();
    };
    let li = |want: Option<&str>| {
        alt.children()
            .filter(|n| n.is_element() && n.tag_name().name() == "li")
            .find(|n| {
                want.is_none_or(|w| {
                    n.attribute(("http://www.w3.org/XML/1998/namespace", "lang")) == Some(w)
                })
            })
            .map(|n| n.text().unwrap_or_default())
    };
    li(Some("x-default"))
        .or_else(|| li(None))
        .unwrap_or_default()
}

// -- writing ---------------------------------------------------------

/// `meta` put into `xml`, with every byte that is not one of this
/// module's properties left exactly as it was.
///
/// Errors when the packet will not parse or holds no
/// `rdf:Description`: a file that cannot be read cannot be rewritten
/// without losing what is in it, so it is left alone instead.
///
/// The capture time's dates are left as the file has them: see
/// [`write_dated`] for a caller that knows the camera's time.
pub fn write(xml: &str, meta: &Meta, turn: Option<Turn>) -> Result<String> {
    write_dated(xml, meta, turn, || None)
}

/// The capture time the three dates are to say, in EXIF's form, or
/// None when they are to be left as the file has them. `taken` gives
/// the camera's own time, when the caller knows it, and is asked only
/// when the answer needs it; `had_shift` is whether the file already
/// carries a `greycard:TimeShift`. The dates are written when the
/// frame is shifted, and when a shift this module wrote is still in
/// the file and is being taken off, which puts the camera's time back;
/// otherwise they are another tool's (Lightroom writes all three into
/// every sidecar) and are not touched.
fn dates_for(
    meta: &Meta,
    taken: impl FnOnce() -> Option<String>,
    had_shift: bool,
) -> Option<String> {
    if meta.time_shift == 0 && !had_shift {
        return None;
    }
    greycard_core::exif::shifted(&taken()?, meta.time_shift)
}

/// A date's new value written over `existing`, with what `existing`
/// carried past the seconds kept: Lightroom's fraction of a second and
/// its zone are still true of the shifted time, since a shift moves
/// the clock and not the zone.
fn with_tail(prop: Prop, value: String, existing: &str) -> String {
    let existing = existing.trim();
    let tail = existing
        .get(19..)
        .filter(|t| t.starts_with(['.', '+', '-', 'Z']))
        .filter(|_| greycard_core::exif::seconds_of(existing).is_some());
    match tail {
        Some(tail) if prop.is_date() => value + tail,
        _ => value,
    }
}

/// [`write`] knowing when the frame was taken: `taken` gives the
/// camera's own time, in EXIF's form or the index's, asked only when
/// the dates are to move (reading it can mean reading the raw), and
/// with it the three dates (`exif:DateTimeOriginal`, `xmp:CreateDate`,
/// `photoshop:DateCreated`) say the shifted time when the meta carries
/// a shift, as Lightroom's Edit Capture Time writes them. With none,
/// they are left as the file has them.
pub fn write_dated(
    xml: &str,
    meta: &Meta,
    turn: Option<Turn>,
    taken: impl FnOnce() -> Option<String>,
) -> Result<String> {
    write_had(xml, meta, turn, taken, None)
}

/// [`write_dated`] knowing the mark the frame holds of the file (`had`):
/// while it is one a build before the paths took ([`Adopted::paths`]
/// false), keywords that are the file's flat words alone are what that
/// build read, and the file's keywords are left as they are.
fn write_had(
    xml: &str,
    meta: &Meta,
    turn: Option<Turn>,
    taken: impl FnOnce() -> Option<String>,
    had: Option<&Adopted>,
) -> Result<String> {
    let doc = roxmltree::Document::parse(xml).map_err(|e| Error::Xmp(e.to_string()))?;
    let descs: Vec<_> = descriptions(&doc).collect();
    let carries = |prop: Prop| {
        descs.iter().any(|d| {
            d.attributes()
                .any(|a| prop_of(a.namespace(), a.name()) == Some(prop))
                || d.children().any(|n| {
                    n.is_element()
                        && prop_of(n.tag_name().namespace(), n.tag_name().name()) == Some(prop)
                })
        })
    };
    let when = dates_for(meta, taken, carries(Prop::TimeShift));
    let when = when.as_deref();
    // The GPS tags are ours while the frame has a position here, or
    // the file says we wrote them; otherwise they are another tool's.
    // A position withheld here (`greycard:Position` of `none`) takes
    // ours out and leaves another tool's as they are, so the file it
    // shares with digiKam or darktable keeps their word; one of theirs
    // a place of ours went over comes back.
    let gps_write = GpsWrite::of(meta, read(xml).ok().as_ref());
    let gps = gps_write.is_some();
    let gps_write = gps_write.unwrap_or_default();
    // The one that already carries a property of ours, so a second
    // description with a `crs:` block in it is not where a rating
    // lands.
    let target = descs
        .iter()
        .find(|d| ours(d))
        .or_else(|| descs.first())
        .ok_or_else(|| Error::Xmp("no rdf:Description in the packet".into()))?;

    let mut splices: Vec<(Range<usize>, String)> = Vec::new();
    let mut done = [false; Prop::ALL.len()];
    let mut kept: Vec<usize> = Vec::new();
    // A caller that does not know the frame's tag has nothing to say
    // about which way up it is, so whatever the file says stands.
    if turn.is_none() {
        done[Prop::Orientation.index()] = true;
    }
    // Nor, with no time to write, about when it was taken; nor, with
    // no position of ours, about where.
    for prop in Prop::ALL {
        if (prop.is_date() && when.is_none()) || (prop.is_gps() && !gps) {
            done[prop.index()] = true;
        }
    }
    // Keywords the file already reads as are left as the file spells
    // them, all three properties: a Lightroom sidecar whose
    // `dc:subject` holds the leaf alone is not ours to tidy, and a save
    // that changes nothing changes no byte. So are keywords that are
    // what a build before the paths read from the file, `dc:subject`
    // alone: a frame such a build adopted holds the leaf `Skye` where
    // the file says `Places|Scotland|Skye`, and a star pressed on it
    // is no reason to write the path out of the file. Only while the
    // frame's mark is that build's: once this build has read the file,
    // a list that happens to be its flat words is one typed here.
    let before = read_doc(&doc);
    let flat_read = had.is_some_and(|m| !m.paths);
    let keywords_same = before.has(Prop::Subject)
        && !meta.keywords.is_empty()
        && (before.meta.keywords == meta.keywords
            || (flat_read && before.said.flat_only().is_some_and(|k| k == meta.keywords)));
    if keywords_same {
        for prop in Prop::ALL.into_iter().filter(|p| p.is_keywords()) {
            done[prop.index()] = true;
        }
    }
    // digiKam's copy is rewritten where it is, never added.
    if before.said.digikam.is_none() {
        done[Prop::TagsList.index()] = true;
    }

    // What the target already has and can keep: a scalar's value
    // moves and its form does not, and a property that already says
    // what the meta says is not touched at all. That is what makes a
    // rating pressed on a Lightroom sidecar a one-character diff.
    for a in target.attributes() {
        let Some(prop) = prop_of(a.namespace(), a.name()) else {
            continue;
        };
        if prop.scalar()
            && !done[prop.index()]
            && let Some(value) = scalar_value(prop, meta, turn, when, &gps_write)
        {
            let value = with_tail(prop, value, a.value());
            splices.push((a.range_value(), escape(&value, true)));
            done[prop.index()] = true;
            kept.push(a.range().start);
        }
    }
    for child in target.children().filter(|n| n.is_element()) {
        let tag = child.tag_name();
        let Some(prop) = prop_of(tag.namespace(), tag.name()) else {
            continue;
        };
        if done[prop.index()] {
            continue;
        }
        let text = child.first_child().filter(|n| n.is_text());
        if !prop.scalar() {
            if unchanged(prop, &child, meta, &before.said) {
                done[prop.index()] = true;
                kept.push(child.range().start);
            }
        } else if let Some(text) = text
            && child.children().count() == 1
            && let Some(value) = scalar_value(prop, meta, turn, when, &gps_write)
        {
            let value = with_tail(prop, value, text.text().unwrap_or_default());
            splices.push((text.range(), escape(&value, false)));
            done[prop.index()] = true;
            kept.push(child.range().start);
        }
    }
    // Everything else of ours goes, wherever in the packet it sits,
    // Lightroom's and digiKam's paths with it when they no longer say
    // the keywords: a `Places|Scotland|Skye` left beside a list that no
    // longer holds it is a contradiction, and the one Lightroom
    // believes.
    let mine = |ns: Option<&str>, name: &str| match prop_of(ns, name) {
        Some(Prop::Orientation) => turn.is_some(),
        Some(p) if p.is_date() => when.is_some(),
        Some(p) if p.is_gps() => gps,
        Some(p) if p.is_keywords() => !keywords_same,
        Some(_) => true,
        None => false,
    };
    for desc in &descs {
        for a in desc.attributes() {
            let ours = mine(a.namespace(), a.name());
            if ours && !kept.contains(&a.range().start) {
                splices.push((back_over_space(xml, a.range()), String::new()));
            }
        }
        for child in desc.children().filter(|n| n.is_element()) {
            let tag = child.tag_name();
            let ours = mine(tag.namespace(), tag.name());
            if ours && !kept.contains(&child.range().start) {
                splices.push((back_over_line(xml, child.range()), String::new()));
            }
        }
    }

    // What is left to write goes in as elements after the children
    // the description already has, with whatever namespace
    // declarations the file does not bind already.
    let range = target.range();
    let (tag_end, slash) = start_tag_end(xml, range.start)
        .ok_or_else(|| Error::Xmp("the rdf:Description has no start tag".into()))?;
    let indent = line_indent(xml, range.start);
    let inner = format!("{indent} ");
    let mut decls: Vec<(String, String)> = Vec::new();
    let mut body = String::new();
    for prop in Prop::ALL {
        if done[prop.index()] {
            continue;
        }
        let mut bind = |uri: &str, want: &str| bound(target, &mut decls, uri, want);
        let said = Writing {
            meta,
            turn,
            when,
            gps: &gps_write,
            before: Some(&before.said),
        };
        if let Some(text) = element(prop, &said, &mut bind, &inner) {
            body.push('\n');
            body.push_str(&inner);
            body.push_str(&text);
        }
    }
    let decls: String = decls
        .iter()
        .map(|(p, uri)| format!("\n{inner} xmlns:{p}=\"{}\"", escape(uri, true)))
        .collect();
    match slash {
        // `<rdf:Description .../>` has to be opened up first.
        Some(slash) if !decls.is_empty() || !body.is_empty() => splices.push((
            slash..tag_end + 1,
            format!("{decls}>{body}\n{indent}</{}>", qname(xml, range.start)),
        )),
        Some(_) => {}
        None => {
            if !decls.is_empty() {
                splices.push((tag_end..tag_end, decls));
            }
            if !body.is_empty() {
                // After the last child, so what is already in the
                // file keeps its order and a rewrite of a packet
                // this module wrote changes nothing.
                let at = xml[..range.end]
                    .rfind('<')
                    .map(|i| xml[..i].trim_end().len())
                    .unwrap_or(tag_end + 1)
                    .max(tag_end + 1);
                splices.push((at..at, body));
            }
        }
    }

    // Whatever this file ends its lines with, so a packet written on
    // Windows does not end up with both.
    let eol = newline(xml);
    if eol != "\n" {
        for (_, text) in splices.iter_mut() {
            *text = text.replace('\n', eol);
        }
    }
    Ok(apply(xml, splices))
}

/// A whole packet for a meta, with nothing else in it. Written
/// straight out rather than through [`write`]: there is nothing to
/// preserve and nothing to parse, and [`element`] is still the one
/// place a property is rendered. No dates: see [`fresh_dated`].
pub fn fresh(meta: &Meta, turn: Option<Turn>) -> String {
    fresh_dated(meta, turn, || None)
}

/// [`fresh`] knowing when the frame was taken, as [`write_dated`]
/// does: a shifted frame's packet carries the shifted time in the
/// three dates, and an unshifted one's carries none, since a new file
/// has no other tool's dates to keep.
pub fn fresh_dated(
    meta: &Meta,
    turn: Option<Turn>,
    taken: impl FnOnce() -> Option<String>,
) -> String {
    const INDENT: &str = "   ";
    let when = dates_for(meta, taken, false);
    let when = when.as_deref();
    let gps = GpsWrite::of(meta, None).unwrap_or_default();
    let said = Writing {
        meta,
        turn,
        when,
        gps: &gps,
        before: None,
    };
    let mut decls: Vec<(String, String)> = Vec::new();
    let mut body = String::new();
    // digiKam's copy is never added, and a new file has none.
    for prop in Prop::ALL.into_iter().filter(|p| *p != Prop::TagsList) {
        let mut bind = |uri: &str, want: &str| {
            if !decls.iter().any(|(_, u)| u == uri) {
                decls.push((want.to_string(), uri.to_string()));
            }
            want.to_string()
        };
        if let Some(text) = element(prop, &said, &mut bind, INDENT) {
            body.push('\n');
            body.push_str(INDENT);
            body.push_str(&text);
        }
    }
    // rdf is declared on the RDF element, so it is never one of
    // these; the rest go on the description that uses them.
    let decls: String = decls
        .iter()
        .filter(|(_, uri)| uri != RDF)
        .map(|(p, uri)| format!("\n    xmlns:{p}=\"{}\"", escape(uri, true)))
        .collect();
    format!(
        "<?xpacket begin=\"\u{feff}\" id=\"W5M0MpCehiHzreSzNTczkc9d\"?>\n\
         <x:xmpmeta xmlns:x=\"adobe:ns:meta/\" x:xmptk=\"greycard\">\n\
         \x20<rdf:RDF xmlns:rdf=\"{RDF}\">\n\
         \x20 <rdf:Description rdf:about=\"\"{decls}>{body}\n\
         \x20 </rdf:Description>\n\
         \x20</rdf:RDF>\n\
         </x:xmpmeta>\n\
         <?xpacket end=\"w\"?>\n"
    )
}

/// Whether a description carries any property of this module's.
fn ours(desc: &roxmltree::Node<'_, '_>) -> bool {
    desc.attributes()
        .any(|a| prop_of(a.namespace(), a.name()).is_some())
        || desc.children().any(|n| {
            n.is_element() && prop_of(n.tag_name().namespace(), n.tag_name().name()).is_some()
        })
}

/// What a write says, as [`scalar_value`] takes it, and what the file
/// being written over said of the keywords, whose other tools' tags
/// are kept ([`keyword_items`]): None for a new file.
struct Writing<'a> {
    meta: &'a Meta,
    turn: Option<Turn>,
    when: Option<&'a str>,
    gps: &'a GpsWrite,
    before: Option<&'a Said>,
}

/// One property as an element. `bind` hands back the prefix to use
/// for a namespace and records a declaration when the caller has to
/// add one.
fn element(
    prop: Prop,
    said: &Writing<'_>,
    bind: &mut impl FnMut(&str, &str) -> String,
    indent: &str,
) -> Option<String> {
    let (meta, before) = (said.meta, said.before);
    if prop.scalar() {
        let value = scalar_value(prop, meta, said.turn, said.when, said.gps)?;
        let name = format!("{}:{}", bind(prop.ns(), prop.prefix()), prop.name());
        return Some(format!("<{name}>{}</{name}>", escape(&value, false)));
    }
    let (container, words): (&str, Vec<String>) = match prop {
        Prop::Subject | Prop::Hierarchical | Prop::TagsList => {
            let mut words = keyword_items(prop, meta, before);
            words.extend(theirs(prop, meta, before));
            if words.is_empty() {
                return None;
            }
            ("Bag", words)
        }
        Prop::Title if !meta.title.is_empty() => ("Alt", vec![meta.title.clone()]),
        Prop::Description if !meta.caption.is_empty() => ("Alt", vec![meta.caption.clone()]),
        _ => return None,
    };
    let name = format!("{}:{}", bind(prop.ns(), prop.prefix()), prop.name());
    let rdf = bind(RDF, "rdf");
    let lang = if container == "Alt" {
        " xml:lang=\"x-default\""
    } else {
        ""
    };
    let items: String = words
        .iter()
        .map(|w| {
            format!(
                "\n{indent}  <{rdf}:li{lang}>{}</{rdf}:li>",
                escape(w, false)
            )
        })
        .collect();
    Some(format!(
        "<{name}>\n{indent} <{rdf}:{container}>{items}\n{indent} </{rdf}:{container}>\n{indent}</{name}>"
    ))
}

/// The prefix the file binds `uri` to, or one this write will bind:
/// `want` when it is free, and `want` with a number when it is not.
fn bound(
    target: &roxmltree::Node<'_, '_>,
    decls: &mut Vec<(String, String)>,
    uri: &str,
    want: &str,
) -> String {
    if let Some(p) = target.lookup_prefix(uri).filter(|p| !p.is_empty()) {
        return p.to_string();
    }
    if let Some((p, _)) = decls.iter().find(|(_, u)| u == uri) {
        return p.clone();
    }
    let taken = |p: &str| {
        target.lookup_namespace_uri(Some(p)).is_some() || decls.iter().any(|(q, _)| q == p)
    };
    let mut prefix = want.to_string();
    for n in 1.. {
        if !taken(&prefix) {
            break;
        }
        prefix = format!("{want}{n}");
    }
    decls.push((prefix.clone(), uri.to_string()));
    prefix
}

/// The items a keyword property is written with: the flat words for
/// `dc:subject`, Lightroom's paths for `lr:hierarchicalSubject`, and
/// every keyword with its parts joined by `/` for `digiKam:TagsList`.
/// A keyword the file being written over keeps out of `dc:subject`
/// ([`Said::held`], an Adobe tool's Include on Export off) stays out
/// of it, and in the paths; an export, which has no such file, puts
/// every keyword in its flat list.
fn keyword_items(prop: Prop, meta: &Meta, before: Option<&Said>) -> Vec<String> {
    match prop {
        Prop::Subject => {
            // `same` is equality after lowercasing.
            let held: std::collections::HashSet<String> = before
                .map(Said::held)
                .unwrap_or_default()
                .iter()
                .map(|h| h.to_lowercase())
                .collect();
            let shown: Vec<String> = meta
                .keywords
                .iter()
                .filter(|k| !held.contains(&k.to_lowercase()))
                .cloned()
                .collect();
            flat_words(&shown)
        }
        Prop::Hierarchical => lightroom_paths(&meta.keywords),
        // digiKam's form has no way to keep a slash within a part: one
        // goes in as itself, a level more in digiKam, which reads its own
        // copy first; ours is read from Lightroom's, which is always
        // written beside a part with a slash ([`lightroom_paths`]).
        Prop::TagsList => meta
            .keywords
            .iter()
            .map(|k| parts(k).join("/"))
            .filter(|k| !k.is_empty())
            .collect(),
        _ => Vec::new(),
    }
}

/// The entries of the file's copy of a path property that the read
/// did not take as keywords, as the file spells them: kept, after ours,
/// when the property is written again, so we take out of another
/// tool's file only what we read as a keyword and the user took off.
/// They are another tool's own tags ([`internal`]), and paths the read
/// left out: a leaf the flat list does not hold in a packet Adobe's
/// toolkit did not write last ([`keywords_read`]), which Lightroom may
/// still hold as a keyword it does not export, and digiKam's copy
/// beside Lightroom's. One that is a keyword the meta holds is ours to
/// write, and one whose leaf the flat list we write holds would read
/// back as a keyword, so it goes: the word is the user's now.
fn theirs(prop: Prop, meta: &Meta, before: Option<&Said>) -> Vec<String> {
    let Some(before) = before else {
        return Vec::new();
    };
    let (list, sep) = match prop {
        Prop::Hierarchical => (before.lightroom.as_ref(), '|'),
        Prop::TagsList => (before.digikam.as_ref(), '/'),
        _ => return Vec::new(),
    };
    let Some(list) = list else {
        return Vec::new();
    };
    // Each a set of lowercase forms, since `same` is equality after
    // lowercasing: a file's many entries are each asked in one step.
    let lower = |words: &[String]| -> std::collections::HashSet<String> {
        words.iter().map(|w| w.to_lowercase()).collect()
    };
    let read = lower(&keywords_read(before));
    let held = lower(&meta.keywords);
    let index = before.index();
    let written = lower(&keyword_items(Prop::Subject, meta, Some(before)));
    let left = |entry: &str| {
        let keyword = if sep == '|' {
            join_parts(lightroom_parts(entry, &index))
        } else {
            join_parts(entry.split('/'))
        };
        let leaf = parts(&keyword).pop().unwrap_or_default();
        let key = keyword.to_lowercase();
        !keyword.is_empty()
            && !read.contains(&key)
            && !held.contains(&key)
            && !written.contains(&leaf.to_lowercase())
    };
    list.iter()
        .filter(|e| internal(e, sep) || left(e))
        .map(|e| e.trim().to_string())
        .collect()
}

/// Whether a property already in the file says what the meta says,
/// and so can be left exactly as it is. Only the ones that are not
/// scalars need asking: a scalar's value is rewritten in place
/// whatever it was.
fn unchanged(prop: Prop, node: &roxmltree::Node<'_, '_>, meta: &Meta, before: &Said) -> bool {
    let mut file = Meta::default();
    match prop {
        // What the file keeps of its own aside ([`theirs`]), which
        // stays whatever ours say.
        Prop::Subject | Prop::Hierarchical | Prop::TagsList => {
            let want = keyword_items(prop, meta, Some(before));
            let kept = theirs(prop, meta, Some(before));
            let have: Vec<String> = items(node).iter().map(|i| i.trim().to_string()).collect();
            let kept: std::collections::HashSet<&String> = kept.iter().collect();
            let ours = have.iter().filter(|i| !kept.contains(i));
            !have.is_empty() && ours.eq(want.iter())
        }
        Prop::Title => {
            file.set_title(default_text(node));
            !meta.title.is_empty() && file.title == meta.title
        }
        Prop::Description => {
            file.set_caption(default_text(node));
            !meta.caption.is_empty() && file.caption == meta.caption
        }
        _ => false,
    }
}

/// An element's name as the file spells it, prefix and all, read
/// from the source: what a closing tag has to repeat.
fn qname(xml: &str, start: usize) -> &str {
    let from = start + 1;
    let len = xml[from..]
        .find(|c: char| c.is_whitespace() || c == '>' || c == '/')
        .unwrap_or(xml.len() - from);
    &xml[from..from + len]
}

/// What this file ends its lines with, by weight of numbers.
fn newline(xml: &str) -> &'static str {
    let crlf = xml.matches("\r\n").count();
    if crlf * 2 > xml.matches('\n').count() {
        "\r\n"
    } else {
        "\n"
    }
}

/// The `>` that ends an element's start tag, and where its `/` is
/// when it is self-closing. A `>` inside an attribute's value is
/// legal, so the quotes are followed.
fn start_tag_end(xml: &str, start: usize) -> Option<(usize, Option<usize>)> {
    let mut quote = None;
    for (i, c) in xml[start..].char_indices().map(|(i, c)| (start + i, c)) {
        match (quote, c) {
            (Some(q), _) if c == q => quote = None,
            (Some(_), _) => {}
            (None, '"' | '\'') => quote = Some(c),
            (None, '>') => {
                let slash = xml[start..i]
                    .rfind(|c: char| !c.is_whitespace())
                    .map(|j| start + j)
                    .filter(|j| xml.as_bytes()[*j] == b'/');
                return Some((i, slash));
            }
            _ => {}
        }
    }
    None
}

/// A range grown backwards over the whitespace before it: how an
/// attribute is taken out without leaving a double space.
fn back_over_space(xml: &str, range: Range<usize>) -> Range<usize> {
    let start = xml[..range.start]
        .trim_end_matches([' ', '\t', '\n', '\r'])
        .len();
    start..range.end
}

/// A range grown backwards over its indentation and the newline
/// before that: how a child element is taken out with its line.
fn back_over_line(xml: &str, range: Range<usize>) -> Range<usize> {
    let mut start = xml[..range.start].trim_end_matches([' ', '\t']).len();
    if xml[..start].ends_with('\n') {
        start -= 1;
        if xml[..start].ends_with('\r') {
            start -= 1;
        }
    }
    start..range.end
}

/// The whitespace at the start of the line `at` falls on.
fn line_indent(xml: &str, at: usize) -> String {
    let from = xml[..at].rfind('\n').map_or(0, |i| i + 1);
    xml[from..at]
        .chars()
        .take_while(|c| *c == ' ' || *c == '\t')
        .collect()
}

/// The splices, applied from the back so the earlier offsets hold.
fn apply(xml: &str, mut splices: Vec<(Range<usize>, String)>) -> String {
    splices.sort_by_key(|(r, _)| std::cmp::Reverse(r.start));
    let mut out = xml.to_string();
    let mut last = xml.len() + 1;
    for (range, text) in splices {
        // By construction nothing overlaps; a packet strange enough
        // to make it happen loses the later splice rather than
        // panicking on a byte index.
        if range.end > last {
            continue;
        }
        last = range.start;
        out.replace_range(range, &text);
    }
    out
}

fn escape(text: &str, attribute: bool) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' if attribute => out.push_str("&quot;"),
            // A parser turns a carriage return written as itself into a
            // line feed, and in an attribute a line feed or a tab into a
            // space: as references they read back as they were.
            '\r' => out.push_str("&#13;"),
            '\n' if attribute => out.push_str("&#10;"),
            '\t' if attribute => out.push_str("&#9;"),
            _ => out.push(c),
        }
    }
    out
}

// -- the files beside a frame ----------------------------------------

/// The most of an XMP beside a frame read: one with many brush strokes
/// or masks runs to some megabytes, and this is read on every open of
/// a folder, from files anyone may have put there (§705).
pub const BESIDE_MOST: usize = 64 << 20;

/// The bytes of the XMP at `path`, the one place an XMP beside a frame
/// is read: no further than a byte past [`BESIDE_MOST`], and a larger
/// one is an error of kind `FileTooLarge`, whatever its size says, so
/// a caller treats it as it treats a file it cannot read. Read once
/// while the reads of a look at the frame are kept
/// ([`greycard_core::kept`]).
pub fn bytes_of(path: &Path) -> std::io::Result<Vec<u8>> {
    greycard_core::kept::bytes_kept(path, |path| {
        crate::preset::bytes_at_most(path, BESIDE_MOST)?.ok_or_else(|| {
            std::io::Error::new(
                std::io::ErrorKind::FileTooLarge,
                format!("larger than {} MB, not read", BESIDE_MOST >> 20),
            )
        })
    })
}

/// Lightroom's and Bridge's name: `IMG.CR3` keeps its XMP in
/// `IMG.xmp`.
pub fn short_path(frame: &Path) -> PathBuf {
    frame.with_extension("xmp")
}

/// darktable's other name, and the one that cannot collide:
/// `IMG.CR3.xmp`.
pub fn long_path(frame: &Path) -> PathBuf {
    let mut name = frame
        .file_name()
        .map(|n| n.to_os_string())
        .unwrap_or_default();
    name.push(".xmp");
    frame.with_file_name(name)
}

/// The two names that could be this frame's, and whether the short
/// one is its own. `IMG.CR3.xmp` is always this frame's; `IMG.xmp`
/// is only when no other picture in the folder answers to `IMG`
/// ([`stem_sharers`]), since a raw and a JPEG of one shot would
/// otherwise be handed one sidecar between them and each would write
/// over the other. Another program's sidecar or a note of the stem
/// (`IMG.on1`, `IMG.pp3`, `IMG.txt`) is no picture. What a frame
/// owns is what it reads and writes, and what it takes with it when
/// it moves.
///
/// One shared `IMG.xmp` is read without being owned: a culling
/// tool's beside a raw and its JPEGs ([`beside`], [`culled_for`]).
///
/// The folder is only read when the answer can matter: when the
/// short name is already there, or when a file is about to be made.
fn owned(frame: &Path, making: bool) -> (PathBuf, Option<PathBuf>) {
    let short = match short_of(frame, making) {
        Short::Ours(p) => Some(p),
        Short::Shared(..) | Short::Unasked | Short::Theirs => None,
    };
    (long_path(frame), short)
}

/// What the short name is to a frame.
enum Short {
    /// Not there, and nothing about to be made: the folder unread.
    Unasked,
    /// The frame's own: no other picture in the folder has its stem.
    Ours(PathBuf),
    /// Other pictures have the stem; they are named.
    Shared(PathBuf, Vec<PathBuf>),
    /// The frame is a raw that does not own its stem's short names
    /// (`greycard_core::decode::short_names`: an `.ORI`, always, or a
    /// raw beside another it cannot be told from): never read, never
    /// written, never taken along.
    Theirs,
}

fn short_of(frame: &Path, making: bool) -> Short {
    if greycard_core::decode::always_yields(frame) {
        return Short::Theirs;
    }
    let short = short_path(frame);
    if !making && !short.exists() {
        return Short::Unasked;
    }
    match stem_sharers(frame) {
        None => Short::Theirs,
        Some(others) if others.is_empty() => Short::Ours(short),
        Some(others) => Short::Shared(short, others),
    }
}

/// The names given that are there, the long one first.
fn there(long: PathBuf, short: Option<PathBuf>) -> Vec<PathBuf> {
    let mut all = Vec::new();
    if long.exists() {
        all.push(long);
    }
    if let Some(short) = short.filter(|p| p.exists()) {
        all.push(short);
    }
    all
}

/// The newer of the files given, the first of them on a tie: whichever
/// wrote last is the one with something to say.
fn newest(all: Vec<PathBuf>) -> Option<PathBuf> {
    let mut best: Option<(Option<std::time::SystemTime>, PathBuf)> = None;
    for p in all {
        let when = modified(&p);
        if best.as_ref().is_none_or(|(b, _)| when > *b) {
            best = Some((when, p));
        }
    }
    best.map(|(_, p)| p)
}

/// Every XMP beside `frame` that is this frame's and is there: one
/// name usually, both when a folder has been through both tools.
/// What a frame takes with it when it moves.
pub fn paths_of(frame: &Path) -> Vec<PathBuf> {
    let (long, short) = owned(frame, false);
    there(long, short)
}

/// The XMP beside `frame` that is this frame's, for reading and for
/// writing both, so the two cannot drift apart. When both names are
/// ours and both are there, the newer, the long name on a tie.
///
/// A culling tool's shared `IMG.xmp` is not among them; [`beside`]
/// finds it as well.
pub fn path_of(frame: &Path) -> Option<PathBuf> {
    newest(paths_of(frame))
}

/// What is beside a frame to read: its own XMP ([`path_of`]), and a
/// culling tool's `IMG.xmp` it shares with its JPEGs when there is one
/// ([`culled_for`]), read and parsed. One listing of the folder at
/// most, and only when the short name is there.
#[derive(Debug, Clone, Default)]
pub struct Beside {
    pub own: Option<PathBuf>,
    pub shared: Option<Shared>,
}

/// A culling tool's `IMG.xmp` shared by a raw and its JPEGs, as read.
#[derive(Debug, Clone)]
pub struct Shared {
    pub path: PathBuf,
    pub bytes: Vec<u8>,
    packet: Packet,
}

impl Shared {
    /// What the file says now, as its mark keeps it.
    pub fn culled(&self) -> Culled {
        let p = &self.packet;
        Culled {
            rating: p.has(Prop::Rating).then(|| {
                if p.has(Prop::Flag) && p.meta.flag == Flag::Reject {
                    -1
                } else {
                    p.meta.rating as i8
                }
            }),
            label: p.has(Prop::Label).then(|| p.meta.label.name().to_string()),
        }
    }
}

/// What [`Beside`] says is beside `frame`.
pub fn beside(frame: &Path) -> Beside {
    let (short, shared) = match short_of(frame, false) {
        Short::Ours(p) => (Some(p), None),
        Short::Shared(p, others) => (None, culled_for(frame, p, &others)),
        Short::Unasked | Short::Theirs => (None, None),
    };
    Beside {
        own: newest(there(long_path(frame), short)),
        shared,
    }
}

/// The shared `short` beside `frame`, read, when it is read as the
/// frame's: the frame is a raw, every other file of its stem is a JPEG
/// (a raw and its camera's JPEGs, as the pairs have it), and the file
/// is a culling tool's ([`culled_only`]). Two raws of one stem share
/// nothing, since either could be the one the rating was for, and any
/// other picture of the stem (a TIFF, a `.PSD`, a clip) refuses too,
/// which costs a read and never a write.
fn culled_for(frame: &Path, short: PathBuf, others: &[PathBuf]) -> Option<Shared> {
    if !raw_and_its_jpegs(frame, others) {
        return None;
    }
    let bytes = bytes_of(&short).ok()?;
    let text = String::from_utf8_lossy(&bytes);
    let doc = roxmltree::Document::parse(&text).ok()?;
    let extension = frame.extension().and_then(|x| x.to_str()).unwrap_or("");
    if !culled_only(&doc, extension) {
        return None;
    }
    let packet = read_doc(&doc);
    drop(doc);
    Some(Shared {
        path: short,
        bytes,
        packet,
    })
}

/// Whether `frame` is a raw and every other file of its stem a JPEG:
/// a raw and its camera's JPEGs, one shot.
fn raw_and_its_jpegs(frame: &Path, others: &[PathBuf]) -> bool {
    let jpeg = |p: &PathBuf| {
        p.extension()
            .and_then(|x| x.to_str())
            .is_some_and(|x| matches!(x.to_ascii_lowercase().as_str(), "jpg" | "jpeg"))
    };
    greycard_core::decode::is_raw_path(frame) && others.iter().all(jpeg)
}

/// The XMP namespace's media management, for the file's identity.
const XMP_MM: &str = "http://ns.adobe.com/xap/1.0/mm/";
/// Photo Mechanic's own, for its color class and tag.
const PHOTO_MECHANIC: &str = "http://ns.camerabits.com/photomechanic/1.0/";

/// Whether a packet is a culling tool's, as FastRawViewer and Photo
/// Mechanic write one: an `xmp:Rating` or an `xmp:Label`, and beside
/// them nothing but the tool's bookkeeping and the shot's facts, which
/// are `xmp:`'s `MetadataDate`, `ModifyDate`, `CreateDate`, and
/// `CreatorTool`, `xmpMM:`'s `DocumentID`, `InstanceID`, and
/// `OriginalDocumentID`, `tiff:Orientation` (a turn FastRawViewer
/// writes, which is not taken), and Photo Mechanic's `ColorClass`,
/// `Tagged`, `Prefs`, and `PMVersion`; `dc:format` unless it is
/// `image/jpeg`; and `photoshop:SidecarForExtension` when it names
/// `extension`, the raw's. Anything else (a `crs:` develop, a keyword,
/// a caption, a field of ours, or a file that names the JPEG) and it
/// is not: a file that says more than a rating could be about the
/// JPEG, and is nobody's to read.
fn culled_only(doc: &roxmltree::Document<'_>, extension: &str) -> bool {
    let mut says = false;
    for desc in descriptions(doc) {
        let attributes = desc
            .attributes()
            .filter(|a| a.namespace() != Some(RDF))
            .map(|a| (a.namespace(), a.name(), Some(a.value())));
        let children = desc
            .children()
            .filter(|n| n.is_element())
            .map(|n| (n.tag_name().namespace(), n.tag_name().name(), n.text()));
        for (ns, name, value) in attributes.chain(children) {
            match (ns, name) {
                (Some(XMP), "Rating" | "Label") => says = true,
                (Some(XMP), "MetadataDate" | "ModifyDate" | "CreateDate" | "CreatorTool")
                | (Some(XMP_MM), "DocumentID" | "InstanceID" | "OriginalDocumentID")
                | (Some(TIFF), "Orientation")
                | (Some(PHOTO_MECHANIC), "ColorClass" | "Tagged" | "Prefs" | "PMVersion") => {}
                // The one fact that says outright the file is the JPEG's.
                (Some(DC), "format")
                    if value.is_none_or(|v| !v.trim().eq_ignore_ascii_case("image/jpeg")) => {}
                (Some(PHOTOSHOP), "SidecarForExtension")
                    if value.is_some_and(|v| v.trim().eq_ignore_ascii_case(extension)) => {}
                _ => return false,
            }
        }
    }
    says
}

/// The XMP beside `frame` to write: the one that is there, so a
/// darktable folder keeps darktable's naming, and otherwise the name
/// [`owned`] says is this frame's. Never a culling tool's `IMG.xmp`
/// shared with a JPEG: the raw and the JPEG would write over each
/// other in it.
///
/// None when `create` is false and there is nothing there: a frame
/// with no meta to say never has an XMP made for it.
pub fn write_path(frame: &Path, create: bool) -> Option<PathBuf> {
    if let Some(there) = path_of(frame) {
        return Some(there);
    }
    if !create {
        return None;
    }
    let (long, short) = owned(frame, true);
    Some(short.unwrap_or(long))
}

/// The extensions of the pictures and clips greycard does not list as
/// frames whose own program may keep its XMP under the short name, as
/// Lightroom and Bridge keep a raw's: raws of kinds the decoder does not
/// take, the layered and newer still formats, and the clips a camera or a
/// phone saves beside a still of one name (a Live Photo's `.MOV`). Beside
/// one of them the short name may be that file's, so it is never a
/// frame's alone. A kind missing here costs that: `IMG.xmp` read and
/// written as the frame's when it is the other file's. A kind that is
/// also a frame's is answered as one, and its entry here is idle.
const OTHER_PICTURES: &[&str] = &[
    // Raws.
    "3fr", "ari", "arq", "bay", "braw", "cap", "crw", "cs1", "dcr", "dcs", "drf", "eip", "erf",
    "fff", "gpr", "iiq", "k25", "kdc", "mdc", "mef", "mos", "mrw", "nrw", "obm", "ptx", "pxn",
    "r3d", "raw", "rwl", "rwz", "sr2", "srf", "srw", "x3f", // Stills.
    "psd", "psb", "heic", "heif", "hif", "avif", "jxl", "webp", "gif", "bmp", "jp2", "j2k", "jpe",
    "exr", "hdr", "mpo", // Clips.
    "mov", "mp4", "m4v", "avi", "mts", "m2ts", "mxf", "mpg", "mpeg", "3gp", "3g2", "wmv", "mkv",
    "webm", "crm", "insv", "insp",
];

/// Whether a file beside a frame, of its stem, shares the stem's short
/// XMP with it: a frame (`greycard_core::decode::is_frame_path`, the
/// library's own test of what it lists) or one of [`OTHER_PICTURES`].
/// Anything else is no picture: another program's sidecar (an `.on1`, a
/// `.pp3`, a `.dop`), a note, a camera's `.THM` or `.WAV`, a file with
/// no extension.
pub fn shares_short_xmp(entry: &Path) -> bool {
    greycard_core::decode::is_frame_path(entry)
        || entry
            .extension()
            .and_then(|x| x.to_str())
            .is_some_and(|x| OTHER_PICTURES.contains(&x.to_ascii_lowercase().as_str()))
}

/// The other pictures in the folder with this frame's stem, compared
/// without case as the pairs compare them ([`shares_short_xmp`]): the
/// raw-plus-JPEG pair, a raw and its edit in another kind, and nothing
/// that is not a picture, so a sidecar of ours or another program's
/// leaves the short name the frame's. None
/// for a raw that does not own its stem's short names among what is
/// there (`greycard_core::decode::owns_short_names`: an `.ORF` gone
/// from beside its `.ORI`; a `.RAF` beside its `.DNG`; an `.ORI` is
/// answered by [`short_of`] before any listing).
/// When the raw owns them beside other raws (an `.ORF` beside its
/// `.ORI`), those share nothing, and nor does an export of ours beside
/// a raw (`crate::ours::marked_beside`), the raw's own work, even named
/// as the camera's JPEG is. Names only, so the folder is read and
/// nothing in it is stat'ed but a picture of the stem beside a raw,
/// whose packet is read for the mark where it was written apart: one pass, one folded stem an entry, and the rule
/// asked of the stem's few names.
fn stem_sharers(frame: &Path) -> Option<Vec<PathBuf>> {
    let raw = greycard_core::decode::is_raw_path(frame);
    let (Some(dir), Some(stem), Some(name)) =
        (frame.parent(), frame.file_stem(), frame.file_name())
    else {
        return Some(Vec::new());
    };
    let stem = stem.to_string_lossy().to_lowercase();
    // The stem's pictures, the frame's own name among them.
    let mut same: Vec<PathBuf> = greycard_core::kept::names_in(dir)
        .into_iter()
        .flatten()
        .map(PathBuf::from)
        .filter(|entry| {
            (entry.as_os_str() == name || shares_short_xmp(entry))
                && entry
                    .file_stem()
                    .is_some_and(|s| s.to_string_lossy().to_lowercase() == stem)
        })
        .collect();
    if raw && !greycard_core::decode::owns_short_names(frame, &same) {
        return None;
    }
    same.retain(|entry| {
        entry.as_os_str() != name
            && !(raw && greycard_core::decode::is_raw_path(entry))
            && !(raw && crate::ours::marked_beside(frame, &dir.join(entry)))
    });
    Some(same)
}

/// Whether `entry`, a file of a raw's stem beside it, shares the stem's
/// short XMP with the raw: a picture ([`shares_short_xmp`]) that is not
/// an export of ours made from it (`crate::ours::marked_beside`), which
/// is the raw's own work and no claim on its `IMG.xmp`, as
/// [`stem_sharers`] has it. The packet is read only for a picture of the
/// stem written apart from the raw.
pub fn shares_short_xmp_with_raw(raw: &Path, entry: &Path) -> bool {
    shares_short_xmp(entry) && !crate::ours::marked_beside(raw, entry)
}

fn modified(path: &Path) -> Option<std::time::SystemTime> {
    std::fs::metadata(path).ok()?.modified().ok()
}

// -- what was taken from an XMP, and when ----------------------------

/// What an adoption took from a packet.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Adoption {
    /// The meta moved.
    pub meta: bool,
    /// The quarter turns clockwise `tiff:Orientation` asked for on
    /// top of what the sidecar already had, when it asked for any and
    /// the frame was turned.
    pub turned: Option<i32>,
    /// A packet read now said a rating (a reject's -1 among them),
    /// whether or not the meta moved for it: a weaker word on the
    /// rating, the camera's, is not laid under it ([`inside_under`]).
    pub rated: bool,
    /// The frame has an XMP of its own beside it, whether or not it
    /// read or said anything: the words inside the file are not laid
    /// under it ([`inside_under`]). A sidecar beside wins outright.
    pub beside: bool,
    /// `tiff:Orientation` asked for a turn and nothing could measure the
    /// frame (the sidecar's shape, its file's header), so it was not
    /// turned ([`greycard_edit::Sidecar::turn_by`]), and is owed
    /// ([`greycard_edit::Sidecar::turn_owed`]).
    pub unmeasured: bool,
}

impl Adoption {
    /// Whether anything at all moved.
    pub fn moved(self) -> bool {
        self.meta || self.turned.is_some()
    }
}

/// Take what the XMP beside `frame` says, if it has anything new to
/// say, into `sidecar`'s meta and its turn; what it took.
///
/// The XMP is read when it differs from what was last adopted, and
/// only the fields it carries are taken: a tool that adds a lens
/// name to the sidecar has not thereby cleared the keywords.
///
/// Nothing is written here. The meta and the mark ride on the
/// sidecar in memory and reach the disk with the frame's next real
/// save, so opening somebody's five-hundred-frame Lightroom folder
/// deposits nothing in it.
///
/// A packet that will not parse is passed over with a warning, and
/// is not marked, so the complaint comes back if it is never fixed.
/// The XMP is what a malformed file costs, never the `.gcd`.
///
/// A turn the packet says, or one owed, is made by the frame's shape:
/// the sidecar's, or failing it the frame's header's
/// ([`crate::on_disk::frame_shape`]), read only for a frame with work
/// placed on it (§724).
pub fn adopt(
    frame: &Path,
    sidecar: &mut greycard_edit::Sidecar,
    camera: impl FnOnce() -> Option<Orientation>,
) -> Adoption {
    let shape = |turn| crate::on_disk::frame_shape(frame, turn);
    adopt_said(frame, sidecar, camera, shape, true)
}

/// [`adopt`], with `say` whether an XMP that will not read or parse is
/// said in the log: not for a reader that only looks ahead
/// (`on_disk::peek_sidecar`), whose frame's own read says it. The
/// frame's shape is said by `shape`, the reader's (see
/// `on_disk::FrameShape`).
pub fn adopt_said(
    frame: &Path,
    sidecar: &mut greycard_edit::Sidecar,
    camera: impl FnOnce() -> Option<Orientation>,
    shape: impl FnMut(u8) -> Option<f32>,
    say: bool,
) -> Adoption {
    adopt_beside_said(&beside(frame), sidecar, camera, shape, say)
}

/// [`adopt`] from what [`beside`] found, for a caller that has it.
///
/// The frame's own XMP first, then a culling tool's shared `IMG.xmp`,
/// each against its own mark ([`greycard_edit::Sidecar::xmp`] and
/// [`greycard_edit::Sidecar::xmp_shared`]), so their clocks are never
/// compared: the shared file's rating, and its label, are each taken
/// only when the file says something else for it than when last
/// taken, whatever its time and whatever else in it changed, and a
/// rating given here stands until the culling tool changes its own.
/// A field the file drops is a field cleared. Its turn, when it has
/// one, is not taken. A shared file that is gone leaves its mark, so
/// one that comes back unchanged (a raw moved away and back) is not
/// taken again.
///
/// With no mark (a `.gcd` from before the mark, one an older build
/// wrote over, or none at all beside our own XMP) a field is taken
/// only where the frame's is still empty, and every field is marked,
/// so a rating given here is never put back by a file it never met.
pub fn adopt_beside(
    found: &Beside,
    sidecar: &mut greycard_edit::Sidecar,
    camera: impl FnOnce() -> Option<Orientation>,
    shape: impl FnMut(u8) -> Option<f32>,
) -> Adoption {
    adopt_beside_said(found, sidecar, camera, shape, true)
}

/// [`adopt_beside`], with `say` as [`adopt_said`] has it.
fn adopt_beside_said(
    found: &Beside,
    sidecar: &mut greycard_edit::Sidecar,
    camera: impl FnOnce() -> Option<Orientation>,
    shape: impl FnMut(u8) -> Option<f32>,
    say: bool,
) -> Adoption {
    let mut took = adopt_own(found.own.as_deref(), sidecar, camera, shape, say);
    if let Some(shared) = &found.shared {
        took.rated |= shared.packet.has(Prop::Rating);
        let now = shared.culled();
        let was = sidecar.xmp_shared.take();
        let meta = taken_over(&sidecar.meta, &shared.packet, &now, was.as_ref());
        sidecar.xmp_shared = Some(now);
        if meta != sidecar.meta {
            sidecar.meta = meta;
            took.meta = true;
        }
    }
    took
}

/// `meta` with what a culling tool's packet `said` taken over it, by
/// [`adopt_beside`]'s rule: `now` is the packet's fields, `was` the
/// mark of what was last taken, none when nothing was.
fn taken_over(meta: &Meta, said: &Packet, now: &Culled, was: Option<&Culled>) -> Meta {
    let mut out = meta.clone();
    let (rating, label) = match was {
        Some(was) => (
            (now.rating != was.rating).then_some(was.rating),
            now.label != was.label,
        ),
        None => (
            (now.rating.is_some() && meta.rating == 0 && meta.flag != Flag::Reject).then_some(None),
            now.label.is_some() && meta.label == Label::None,
        ),
    };
    // `rating` is Some(what the mark said) when the rating moves.
    if let Some(before) = rating {
        let unrejected = before == Some(-1) && out.flag == Flag::Reject;
        match now.rating {
            Some(-1) => {
                out.rating = 0;
                out.flag = Flag::Reject;
            }
            Some(_) => {
                out.rating = said.meta.rating;
                if unrejected {
                    out.flag = Flag::None;
                }
            }
            None => {
                out.rating = 0;
                if unrejected {
                    out.flag = Flag::None;
                }
            }
        }
    }
    if label {
        out.label = if now.label.is_some() {
            said.meta.label
        } else {
            Label::None
        };
    }
    out
}

/// The location a packet an earlier build took carries, put into the
/// parts of it the frame has never set; true when any moved. That build
/// took the packet under the mark it still has, so it is not read again
/// whole, and it read no location: without this the location would
/// never reach the frame, and the next write of the XMP, which takes
/// out a property of ours the meta does not say, would take it out of
/// the file. Asked once a mark ([`Adopted::place`]), and parsed only
/// when the bytes name one of the four by its qualified name.
fn place_caught_up(bytes: &[u8], sidecar: &mut greycard_edit::Sidecar) -> bool {
    let open: Vec<Prop> = Prop::PLACE
        .into_iter()
        .filter_map(|p| Some((p, p.place()?)))
        .filter(|&(_, f)| sidecar.meta.text(f).is_empty() && sidecar.meta_at.text(f).is_unset())
        .map(|(p, _)| p)
        .collect();
    // `:City` and the rest as whole local names, as an element or an
    // attribute: `Iptc4xmpCore:CiAdrCity` or `LocationCreated` are not
    // them.
    let named = |p: &Prop| {
        let name = format!(":{}", p.name());
        let name = name.as_bytes();
        bytes.windows(name.len() + 1).any(|w| {
            w.starts_with(name)
                && matches!(
                    w[name.len()],
                    b'>' | b'=' | b' ' | b'/' | b'\t' | b'\r' | b'\n'
                )
        })
    };
    if !open.iter().any(named) {
        return false;
    }
    let Ok(packet) = read(&String::from_utf8_lossy(bytes)) else {
        return false;
    };
    let mut moved = false;
    for prop in open {
        if packet.has(prop)
            && let Some(field) = prop.place()
            && !packet.meta.text(field).is_empty()
        {
            sidecar.meta.put_text(field, packet.meta.text(field));
            moved = true;
        }
    }
    moved
}

/// The keywords as this build reads them, from a packet an earlier
/// build took reading `dc:subject` alone and as it stood: a Lightroom
/// path came in as its leaf, and a word with a slash (`AC/DC`) came in
/// unescaped, which this build reads as a path. Taken again while the
/// frame's are still exactly what that build read, so a keyword given
/// or taken off here since stands. True when they moved. Without this
/// a star pressed on the frame would write the file from the leaves,
/// or split `AC/DC` in another tool's file. Asked once a mark
/// ([`Adopted::paths`]), and parsed only when the bytes name a path
/// property or a keyword the frame holds has a slash, the two things
/// this build reads otherwise.
fn paths_caught_up(bytes: &[u8], sidecar: &mut greycard_edit::Sidecar) -> bool {
    let named = |name: &[u8]| bytes.windows(name.len()).any(|w| w == name);
    let slashed = sidecar.meta.keywords.iter().any(|k| k.contains('/'));
    if !slashed && !named(b"hierarchicalSubject") && !named(b"TagsList") {
        return false;
    }
    let Ok(packet) = read(&String::from_utf8_lossy(bytes)) else {
        return false;
    };
    let was = packet.said.flat_only().unwrap_or_default();
    if was != sidecar.meta.keywords || packet.meta.keywords == sidecar.meta.keywords {
        return false;
    }
    sidecar.meta.keywords.clone_from(&packet.meta.keywords);
    true
}

fn adopt_own(
    path: Option<&Path>,
    sidecar: &mut greycard_edit::Sidecar,
    camera: impl FnOnce() -> Option<Orientation>,
    mut shape: impl FnMut(u8) -> Option<f32>,
    say: bool,
) -> Adoption {
    let mut took = Adoption::default();
    // A turn an earlier packet asked for that nothing could measure the
    // frame to make (§724): made now if it can be, whatever the packet
    // says since, or the file is gone.
    if let Some(by) = sidecar.make_owed_turn(&mut shape)
        && by != 0
    {
        took.turned = Some(by);
    }
    let Some(path) = path else {
        // Nothing there to have a mark about.
        sidecar.xmp = None;
        return took;
    };
    took.beside = true;
    let bytes = match bytes_of(path) {
        Ok(b) => b,
        Err(e) => {
            crate::on_disk::said(
                say,
                module_path!(),
                log::Level::Warn,
                format!("{}: {e}", path.display()),
            );
            return took;
        }
    };
    let mark = Adopted::of(path, &bytes);
    if let Some(had) = sidecar.xmp.as_ref().filter(|m| m.same_file(&mark)) {
        // Taken before by a build that read no location, or no keyword
        // paths: what it missed, once, and the mark is this build's
        // from then on.
        let (place, paths) = (had.place, had.paths);
        if !place {
            took.meta |= place_caught_up(&bytes, sidecar);
        }
        if !paths {
            took.meta |= paths_caught_up(&bytes, sidecar);
        }
        if !place || !paths {
            sidecar.xmp = Some(mark);
        }
        return took;
    }
    let packet = match read(&String::from_utf8_lossy(&bytes)) {
        Ok(p) => p,
        Err(e) => {
            crate::on_disk::said(
                say,
                module_path!(),
                log::Level::Warn,
                format!("{}: {e}; the sidecar's meta stands", path.display()),
            );
            return took;
        }
    };
    // The orientation is the one field here that is not the meta's:
    // the camera's tag is wanted to take the turn back out of it, and
    // it is only asked for when the packet said something about the
    // orientation at all, so a folder of XMPs without one costs
    // nothing to open.
    if packet.has(Prop::Orientation)
        && let Some(turn) = camera().and_then(|c| packet.turn_over(c))
    {
        let by = i32::from(turn) - i32::from(sidecar.turn);
        // The turn alone (§724): every state is shown under it from
        // the turn it was placed under, by the frame's shape, which the
        // sidecar knows or `shape` says. A frame nothing can
        // measure is not turned yet: the turn is owed, apart from the
        // mark, and made at a read that can measure it.
        if by == 0 {
            sidecar.turn_owed = None;
        } else if sidecar.turn_by_asking(by, &mut shape).is_some() {
            sidecar.turn_owed = None;
            took.turned = Some(took.turned.unwrap_or(0) + by);
        } else {
            sidecar.turn_owed = Some(turn % 4);
            took.unmeasured = true;
            crate::on_disk::said(
                say,
                module_path!(),
                log::Level::Warn,
                format!(
                    "{}: says the frame is turned, and nothing can measure the frame; \
                     not turned yet",
                    path.display()
                ),
            );
        }
    }
    sidecar.xmp = Some(mark);
    took.rated = packet.has(Prop::Rating);
    let merged = packet.over(&sidecar.meta);
    if merged != sidecar.meta {
        sidecar.meta = merged;
        took.meta = true;
    }
    took
}

/// What a file says inside it (`inside`, asked only when it can
/// matter) laid on a frame nothing of ours was written for: its stars
/// where the packets beside it (`took`) said nothing of the rating, an
/// XMP beside the frame being the stronger word, and its words where
/// the frame has no XMP of its own beside it at all, which wins outright
/// (a culling tool's shared one says only a rating and a label, and
/// those it said stand). A `.gcd`'s meta, none included, was set here,
/// so the caller asks only for a frame with no `.gcd`. Nothing is
/// written: both ride in memory to the frame's next real save, as a
/// packet's meta does, and as read rather than set
/// ([`greycard_edit::Sidecar::rating_as_read`],
/// [`greycard_edit::Sidecar::words_as_read`]), so a word set on another
/// copy meanwhile is not taken for older than they are, and one changed
/// here after is stamped and stands.
pub fn inside_under(
    sidecar: &mut greycard_edit::Sidecar,
    took: Adoption,
    inside: impl FnOnce() -> Option<Inside>,
) {
    if took.rated && took.beside {
        return;
    }
    let Some(inside) = inside() else {
        return;
    };
    if !took.rated
        && let Some(stars) = inside.stars
    {
        sidecar.rating_as_read(stars);
    }
    if !took.beside {
        sidecar.words_as_read(&inside.words);
    }
}

/// What a file says inside it laid over a `.gcd` it was read from,
/// where no XMP is beside the frame (`took`): the words of its packet
/// into each field the `.gcd` says nothing for and nobody ever set
/// ([`greycard_edit::Sidecar::open_words`]), as read, so nothing is
/// written and a field cleared here stays clear. The rating is the
/// `.gcd`'s, none included. `inside` is asked only when a field is
/// open. A packet that changes after is not laid again over what it
/// laid.
pub fn inside_over_ours(
    sidecar: &mut greycard_edit::Sidecar,
    took: Adoption,
    inside: impl FnOnce() -> Option<Inside>,
) {
    if took.beside || !sidecar.words_open() {
        return;
    }
    let Some(inside) = inside() else {
        return;
    };
    let open = sidecar.open_words(&inside.words);
    if !open.is_empty() {
        sidecar.words_as_read(&open);
    }
}

/// The position EXIF's GPS tags give in the XMP beside `frame` (its own,
/// as [`path_of`] picks it): another tool's word on where it was taken,
/// shown and exported while none is set here ([`Packet::gps`]). None
/// when there is no XMP, or it will not read, or it says nowhere.
pub fn gps_beside(frame: &Path) -> Option<Position> {
    let bytes = bytes_of(&path_of(frame)?).ok()?;
    let packet = read(&String::from_utf8_lossy(&bytes)).ok()?;
    // A position withheld here holds back whatever GPS the file has.
    if packet.meta.position == Some(Place::Withheld) {
        return None;
    }
    packet.gps()
}

/// Put `meta` into the XMP beside `frame`, making one if there is
/// something to say and none is there; the mark for what is now on
/// disk, or None when there was nothing to write and no file.
///
/// A file whose bytes would not change is left alone, mark and all,
/// so taking a snapshot or renaming a preset does not bump every
/// XMP's modification time.
///
/// The capture time's dates are left as the file has them: see
/// [`save_dated`].
pub fn save(frame: &Path, meta: &Meta, turn: Option<Turn>) -> Result<Option<Adopted>> {
    save_dated(frame, meta, turn, || None, None)
}

/// [`save`] knowing when the frame was taken (`taken` gives the
/// camera's own time, asked only when the dates are to move), so the
/// three dates carry a shift: see [`write_dated`]. `had` is the mark
/// the frame's sidecar holds of the XMP ([`greycard_edit::Sidecar::xmp`]),
/// which says whether its keywords were read before the paths were.
pub fn save_dated(
    frame: &Path,
    meta: &Meta,
    turn: Option<Turn>,
    taken: impl FnOnce() -> Option<String>,
    had: Option<&Adopted>,
) -> Result<Option<Adopted>> {
    let Some(staged) = stage_dated(frame, meta, turn, taken, had)? else {
        return Ok(None);
    };
    Ok(Some(staged.commit()?))
}

/// The first half of [`save_dated`]: the XMP read, the new one written
/// and synced under a temporary name beside it, and nothing renamed.
/// None when there is nothing to write and no file.
pub fn stage_dated(
    frame: &Path,
    meta: &Meta,
    turn: Option<Turn>,
    taken: impl FnOnce() -> Option<String>,
    had: Option<&Adopted>,
) -> Result<Option<Staged>> {
    let says_something = !meta.is_empty() || turn.is_some_and(|t| t.quarters != 0);
    let Some(path) = write_path(frame, says_something) else {
        return Ok(None);
    };
    let existing = match std::fs::read(&path) {
        Ok(b) => Some(b),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => return Err(e.into()),
    };
    let text = match &existing {
        Some(bytes) => write_had(&String::from_utf8_lossy(bytes), meta, turn, taken, had)?,
        None => fresh_dated(meta, turn, taken),
    };
    let mark = Adopted::of(&path, text.as_bytes());
    if existing.as_deref() == Some(text.as_bytes()) {
        return Ok(Some(Staged { file: None, mark }));
    }
    // On the disk before it takes the old one's name: a crash before
    // the filesystem flushes could keep the rename and lose the data,
    // and Lightroom's sidecar would be left empty.
    let file = greycard_edit::Staged::write(&path, text.as_bytes())?;
    Ok(Some(Staged {
        file: Some(file),
        mark,
    }))
}

/// An XMP written and synced beside the frame and not yet renamed into
/// place ([`stage_dated`]), with the mark for what it holds; no file
/// when the one there already holds it.
#[derive(Debug)]
pub struct Staged {
    file: Option<greycard_edit::Staged>,
    mark: Adopted,
}

impl Staged {
    /// The mark for what the XMP will hold once it is renamed.
    pub fn mark(&self) -> &Adopted {
        &self.mark
    }

    /// Rename it into place; the mark for what is now on disk.
    pub fn commit(self) -> std::io::Result<Adopted> {
        if let Some(file) = self.file {
            file.commit()?;
        }
        Ok(self.mark)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn full() -> Meta {
        let mut meta = Meta {
            rating: 4,
            flag: Flag::Pick,
            label: Label::Purple,
            title: "Low tide".into(),
            caption: "Third of the morning's set, & the best.".into(),
            ..Meta::default()
        };
        meta.set_keywords(vec!["Sea".into(), "Places/Scotland/Skye".into()]);
        meta
    }

    fn meta_of(xml: &str) -> Meta {
        read(xml).unwrap().meta
    }

    /// The stars a camera's packet or tag gives: 1 to 5 as written,
    /// element or attribute, padded as a camera pads its box; a packet's
    /// word over the tag's, its 0 included; and none for 0, a reject, a
    /// rating past five, or a packet that will not parse, whose tag then
    /// stands.
    #[test]
    fn a_camera_s_stars_are_one_to_five_and_nothing_else() {
        use greycard_core::decode::CameraRating;
        let element = |r: &str| {
            let mut p = format!(
                "<?xpacket begin='\u{feff}' id='W5M0MpCehiHzreSzNTczkc9d'?><x:xmpmeta \
                 xmlns:x=\"adobe:ns:meta/\"><rdf:RDF xmlns:rdf=\"{RDF}\"><rdf:Description \
                 rdf:about=\"\" xmlns:xmp=\"{XMP}\"><xmp:Rating>{r}</xmp:Rating>\
                 </rdf:Description></rdf:RDF></x:xmpmeta>"
            )
            .into_bytes();
            p.extend([b' '; 64]);
            p.push(0);
            p
        };
        let attribute = |r: &str| {
            format!(
                "<x:xmpmeta xmlns:x=\"adobe:ns:meta/\"><rdf:RDF xmlns:rdf=\"{RDF}\">\
                 <rdf:Description xmlns:xmp=\"{XMP}\" xmp:Rating=\"{r}\"/></rdf:RDF></x:xmpmeta>"
            )
            .into_bytes()
        };
        let stars =
            |packet: Option<Vec<u8>>, tag: Option<u16>| camera_stars(&CameraRating { packet, tag });
        for (r, want) in [
            ("1", Some(1)),
            ("3", Some(3)),
            ("5", Some(5)),
            ("3.0", Some(3)),
        ] {
            assert_eq!(stars(Some(element(r)), None), want, "{r}");
            assert_eq!(stars(Some(attribute(r)), None), want, "{r}");
        }
        for r in ["0", "-1", "6", "9", "1e30", "three", ""] {
            assert_eq!(stars(Some(element(r)), None), None, "{r}");
        }
        assert_eq!(stars(Some(element("0")), Some(4)), None, "the packet's 0");
        assert_eq!(stars(Some(element("2")), Some(4)), Some(2));
        assert_eq!(
            stars(Some(b"<x:xmpmeta><rdf:RDF>".to_vec()), Some(4)),
            Some(4)
        );
        assert_eq!(stars(Some(attribute("1")[..40].to_vec()), None), None);
        assert_eq!(stars(None, Some(4)), Some(4));
        for tag in [0, 6, 99, u16::MAX] {
            assert_eq!(stars(None, Some(tag)), None, "{tag}");
        }
        assert_eq!(stars(None, None), None);
    }

    /// Found by fuzzing: a carriage return read from a reference was
    /// written as itself, which a parser reads as a line feed, so a
    /// keyword or a caption with one read back changed.
    #[test]
    fn fuzz_a_carriage_return_reads_back_as_written() {
        let xml = r#"<x:xmpmeta xmlns:x=""><rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#"><rdf:Description xmlns:dc="http://purl.org/dc/elements/1.1/"><dc:subject><rdf:Seq><rdf:li>{&#13;x</rdf:li></rdf:Seq></dc:subject><dc:description><rdf:Alt><rdf:li xml:lang="x-default">one&#13;&#10;two</rdf:li></rdf:Alt></dc:description></rdf:Description></rdf:RDF></x:xmpmeta>"#;
        let meta = meta_of(xml);
        assert_eq!(meta.keywords, ["{\rx"]);
        assert_eq!(meta.caption, "one\r\ntwo");
        let fresh = fresh(&meta, None);
        assert_eq!(meta_of(&fresh), meta, "{fresh}");
        let written = write(xml, &meta, None).unwrap();
        assert_eq!(meta_of(&written), meta, "{written}");
        assert_eq!(escape("a\tb\nc\rd", true), "a&#9;b&#10;c&#13;d");
    }

    /// Found by fuzzing: a description nested in a property's value
    /// was taken for a top-level one, so a caption with another inside
    /// it was read, written over twice with the outer write dropped,
    /// and read back empty. Only the descriptions inside no other
    /// description are read and written.
    #[test]
    fn fuzz_a_description_inside_a_property_is_not_the_frames() {
        let xml = r#"<x:xmpmeta xmlns:x=""><rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#"><rdf:Description t="" xmlns:dc="http://purl.org/dc/elements/1.1/"><dc:description>n<x:xmpmeta l=""><rdf:RDF m=""><rdf:Description><dc:description><rdf:Description c=""></rdf:Description></dc:description></rdf:Description></rdf:RDF></x:xmpmeta></dc:description></rdf:Description></rdf:RDF></x:xmpmeta>"#;
        let meta = meta_of(xml);
        assert_eq!(meta.caption, "n");
        let written = write(xml, &meta, None).unwrap();
        assert_eq!(meta_of(&written), meta, "{written}");
    }

    #[test]
    fn every_field_round_trips_through_a_packet() {
        let meta = full();
        let xml = fresh(&meta, None);
        assert_eq!(meta_of(&xml), meta);
        // The properties are the ones the other tools look for.
        assert!(xml.contains("<xmp:Rating>4</xmp:Rating>"), "{xml}");
        assert!(xml.contains("<xmp:Label>Purple</xmp:Label>"), "{xml}");
        assert!(xml.contains("<greycard:Flag>pick</greycard:Flag>"), "{xml}");
        assert!(xml.contains("<rdf:li>Sea</rdf:li>"), "{xml}");
        assert!(xml.contains("<dc:title>"), "{xml}");
        assert!(
            xml.contains("<rdf:li xml:lang=\"x-default\">Low tide</rdf:li>"),
            "{xml}"
        );
        assert!(xml.contains("&amp; the best."), "{xml}");
        // And a second write over the first changes nothing.
        assert_eq!(write(&xml, &meta, None).unwrap(), xml);
    }

    #[test]
    fn a_packet_is_only_the_fields_the_meta_has() {
        let xml = fresh(
            &Meta {
                rating: 2,
                ..Meta::default()
            },
            None,
        );
        assert!(xml.contains("<xmp:Rating>2</xmp:Rating>"), "{xml}");
        assert!(!xml.contains("Label"), "{xml}");
        assert!(!xml.contains("subject"), "{xml}");
        assert!(!xml.contains("Flag"), "{xml}");
        assert_eq!(meta_of(&xml).rating, 2);
    }

    fn shifted_by(seconds: i64) -> Meta {
        Meta {
            rating: 3,
            time_shift: seconds,
            ..Meta::default()
        }
    }

    const TAKEN: &str = "2026-09-01 10:20:30";

    fn taken() -> Option<String> {
        Some(TAKEN.into())
    }

    #[test]
    fn a_shift_writes_the_corrected_time_and_reads_back_as_itself() {
        let meta = shifted_by(300);
        let xml = fresh_dated(&meta, None, taken);
        for line in [
            "<greycard:TimeShift>300</greycard:TimeShift>",
            "<exif:DateTimeOriginal>2026-09-01T10:25:30</exif:DateTimeOriginal>",
            "<xmp:CreateDate>2026-09-01T10:25:30</xmp:CreateDate>",
            "<photoshop:DateCreated>2026-09-01T10:25:30</photoshop:DateCreated>",
        ] {
            assert!(xml.contains(line), "{line}\n{xml}");
        }
        assert!(xml.contains(&format!(r#"xmlns:exif="{EXIF}""#)), "{xml}");
        // Read back, the shift is the one written: not the dates taken
        // against the camera's time, and not added to the frame's own.
        let packet = read(&xml).unwrap();
        assert_eq!(packet.meta, meta);
        assert_eq!(packet.over(&meta).time_shift, 300);
        assert_eq!(packet.over(&Meta::default()).time_shift, 300);
        // A second write over the first changes nothing.
        assert_eq!(write_dated(&xml, &meta, None, taken).unwrap(), xml);
        // A further minute moves all three, and the shift with them.
        let more = write_dated(&xml, &shifted_by(360), None, taken).unwrap();
        assert!(more.contains("<xmp:CreateDate>2026-09-01T10:26:30</xmp:CreateDate>"));
        assert_eq!(meta_of(&more).time_shift, 360);

        // Taken off: the camera's time back in the dates, the shift gone.
        let cleared = write_dated(&more, &shifted_by(0), None, taken).unwrap();
        assert!(!cleared.contains("TimeShift"), "{cleared}");
        assert!(
            cleared.contains("<exif:DateTimeOriginal>2026-09-01T10:20:30</exif:DateTimeOriginal>"),
            "{cleared}"
        );
        assert_eq!(meta_of(&cleared).time_shift, 0);
        // And from then on they are dates like any other tool's.
        assert_eq!(
            write_dated(&cleared, &shifted_by(0), None, taken).unwrap(),
            cleared
        );

        // An unshifted frame's new packet says nothing about the time.
        let plain = fresh_dated(&shifted_by(0), None, taken);
        assert!(
            !plain.contains("Date") && !plain.contains("TimeShift"),
            "{plain}"
        );
        // A caller that does not know the camera's time writes the
        // shift and leaves the dates as the file has them.
        let blind = write(&xml, &shifted_by(-60), None).unwrap();
        assert!(blind.contains("<greycard:TimeShift>-60</greycard:TimeShift>"));
        assert!(blind.contains("<xmp:CreateDate>2026-09-01T10:25:30</xmp:CreateDate>"));
        assert!(!fresh(&meta, None).contains("Date"));
    }

    #[test]
    fn another_tools_dates_stand_until_the_frame_is_shifted() {
        let xml = r#"<x:xmpmeta xmlns:x="adobe:ns:meta/">
 <rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#">
  <rdf:Description rdf:about=""
    xmlns:xmp="http://ns.adobe.com/xap/1.0/"
    xmlns:exif="http://ns.adobe.com/exif/1.0/"
    xmlns:photoshop="http://ns.adobe.com/photoshop/1.0/"
   xmp:Rating="2"
   xmp:CreateDate="2026-09-01T10:20:30.45+01:00"
   photoshop:DateCreated="2026-09-01T10:20:30.45+01:00">
   <exif:DateTimeOriginal>2026-09-01T10:20:30.45+01:00</exif:DateTimeOriginal>
  </rdf:Description>
 </rdf:RDF>
</x:xmpmeta>
"#;
        // A star pressed on an unshifted frame is one character, the
        // dates and their fraction and zone untouched, and the camera's
        // time is not even asked for.
        let rated = write_dated(xml, &shifted_by(0), None, || panic!("not asked")).unwrap();
        assert_eq!(rated, xml.replace(r#"xmp:Rating="2""#, r#"xmp:Rating="3""#));
        // Shifted, each date moves where it sits, in the form it has,
        // keeping what it said past the seconds.
        let moved = write_dated(xml, &shifted_by(300), None, taken).unwrap();
        assert!(
            moved.contains(r#"xmp:CreateDate="2026-09-01T10:25:30.45+01:00""#),
            "{moved}"
        );
        assert!(
            moved.contains(r#"photoshop:DateCreated="2026-09-01T10:25:30.45+01:00""#),
            "{moved}"
        );
        assert!(
            moved.contains(
                "<exif:DateTimeOriginal>2026-09-01T10:25:30.45+01:00</exif:DateTimeOriginal>"
            ),
            "{moved}"
        );
        assert_eq!(moved.matches("DateTimeOriginal>").count(), 2, "{moved}");
        assert_eq!(meta_of(&moved).time_shift, 300);
    }

    /// The rating [`placed`] gives, and no position.
    fn unplaced() -> Meta {
        Meta {
            rating: 2,
            ..Meta::default()
        }
    }

    fn placed(lat: f64, lon: f64, alt: Option<f64>) -> Meta {
        Meta {
            position: greycard_edit::meta::Position::new(lat, lon, alt).map(Place::At),
            ..unplaced()
        }
    }

    /// [`unplaced`], its position withheld here.
    fn withheld() -> Meta {
        Meta {
            position: Some(Place::Withheld),
            ..unplaced()
        }
    }

    #[test]
    fn a_position_is_written_where_other_tools_look_and_reads_back_exactly() {
        let meta = placed(50.829_612, -0.857_104, Some(3.2));
        let xml = fresh(&meta, None);
        for line in [
            "<exif:GPSLatitude>50,49.776720N</exif:GPSLatitude>",
            "<exif:GPSLongitude>0,51.426240W</exif:GPSLongitude>",
            "<exif:GPSAltitude>3200/1000</exif:GPSAltitude>",
            "<exif:GPSAltitudeRef>0</exif:GPSAltitudeRef>",
            "<exif:GPSVersionID>2.3.0.0</exif:GPSVersionID>",
            "<greycard:Position>50.829612,-0.857104,3.2</greycard:Position>",
        ] {
            assert!(xml.contains(line), "{line}\n{xml}");
        }
        let packet = read(&xml).unwrap();
        assert_eq!(packet.meta, meta);
        assert_eq!(packet.over(&Meta::default()).position, meta.position);
        assert_eq!(packet.gps(), set_here(&meta));
        // A second write over the first changes nothing.
        assert_eq!(write(&xml, &meta, None).unwrap(), xml);

        // South, east, and below the sea; and with no altitude none of
        // the altitude's tags.
        let south = placed(-33.856_784, 151.215_297, Some(-12.5));
        let xml = write(&xml, &south, None).unwrap();
        assert!(xml.contains("<exif:GPSLatitude>33,51.407040S</exif:GPSLatitude>"));
        assert!(xml.contains("<exif:GPSLongitude>151,12.917820E</exif:GPSLongitude>"));
        assert!(xml.contains("<exif:GPSAltitude>12500/1000</exif:GPSAltitude>"));
        assert!(xml.contains("<exif:GPSAltitudeRef>1</exif:GPSAltitudeRef>"));
        assert_eq!(read(&xml).unwrap().gps(), set_here(&south));
        assert_eq!(meta_of(&xml), south);
        let flat = placed(-33.856_784, 151.215_297, None);
        let xml = write(&xml, &flat, None).unwrap();
        assert!(!xml.contains("GPSAltitude"), "{xml}");
        assert_eq!(meta_of(&xml), flat);

        // Cleared here, every GPS tag goes with it.
        let cleared = write(&xml, &unplaced(), None).unwrap();
        assert!(
            !cleared.contains("GPS") && !cleared.contains("Position"),
            "{cleared}"
        );
        assert_eq!(read(&cleared).unwrap().gps(), None);
        assert_eq!(meta_of(&cleared), unplaced());
        // And a frame with none gets none.
        assert!(!fresh(&unplaced(), None).contains("GPS"));
    }

    /// What digiKam writes for a frame it geotagged, its altitude
    /// below the sea.
    const DIGIKAM_GEOTAGGED: &str = r#"<x:xmpmeta xmlns:x="adobe:ns:meta/">
 <rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#">
  <rdf:Description rdf:about=""
    xmlns:xmp="http://ns.adobe.com/xap/1.0/"
    xmlns:exif="http://ns.adobe.com/exif/1.0/"
   xmp:Rating="2"
   exif:GPSVersionID="2.0.0.0"
   exif:GPSLatitude="50,49.776720N"
   exif:GPSLongitude="0,51,25.5744W"
   exif:GPSAltitude="32/10"
   exif:GPSAltitudeRef="1"
   exif:GPSMapDatum="WGS-84"/>
 </rdf:RDF>
</x:xmpmeta>
"#;

    /// A position and a keyword path written together over digiKam's
    /// geotagged packet with its tag list: each property once, both read
    /// back, and a second write moves no byte.
    #[test]
    fn a_position_and_keyword_paths_go_over_digikams_packet_together() {
        let xml = DIGIKAM_GEOTAGGED.replace(
            r#"exif:GPSMapDatum="WGS-84"/>"#,
            r#"exif:GPSMapDatum="WGS-84">
   <dc:subject xmlns:dc="http://purl.org/dc/elements/1.1/"><rdf:Bag><rdf:li>Sea</rdf:li></rdf:Bag></dc:subject>
   <digiKam:TagsList xmlns:digiKam="http://www.digikam.org/ns/1.0/"><rdf:Bag><rdf:li>Sea</rdf:li></rdf:Bag></digiKam:TagsList>
  </rdf:Description>"#,
        );
        assert_ne!(xml, DIGIKAM_GEOTAGGED);
        let mut meta = placed(1.5, 2.5, None);
        meta.set_keywords(vec!["Places/Skye".into(), "Sea".into()]);
        let out = write(&xml, &meta, None).unwrap();
        // As an element or an attribute, whichever the file has.
        let count = |name: &str| {
            out.matches(&format!("<{name}")).count() + out.matches(&format!("{name}=\"")).count()
        };
        for name in [
            "exif:GPSLatitude",
            "lr:hierarchicalSubject",
            "digiKam:TagsList",
            "greycard:Position",
        ] {
            assert_eq!(count(name), 1, "{name}\n{out}");
        }
        let back = meta_of(&out);
        assert_eq!(back.position, meta.position);
        assert_eq!(back.keywords, ["Places/Skye", "Sea"]);
        assert_eq!(read(&out).unwrap().gps(), set_here(&meta));
        assert_eq!(write(&out, &meta, None).unwrap(), out);
    }

    #[test]
    fn another_tools_position_is_shown_and_not_taken() {
        let packet = read(DIGIKAM_GEOTAGGED).unwrap();
        let gps = packet.gps().unwrap();
        assert_eq!(
            (gps.lat(), gps.lon(), gps.alt()),
            (50.829612, -0.857104, Some(-3.2))
        );
        // Not the frame's: nothing of it goes into the meta.
        assert_eq!(packet.meta.position, None);
        assert_eq!(packet.over(&Meta::default()).position, None);
        // A star pressed here leaves every byte of it as it was.
        assert_eq!(
            write(DIGIKAM_GEOTAGGED, &unplaced(), None).unwrap(),
            DIGIKAM_GEOTAGGED
        );
        // A position set here is written over it, in place, and the
        // tags greycard does not write stand.
        let ours = placed(1.5, 2.5, None);
        let over = write(DIGIKAM_GEOTAGGED, &ours, None).unwrap();
        assert!(
            over.contains(r#"exif:GPSLatitude="1,30.000000N""#),
            "{over}"
        );
        assert!(
            over.contains(r#"exif:GPSLongitude="2,30.000000E""#),
            "{over}"
        );
        assert!(over.contains(r#"exif:GPSVersionID="2.3.0.0""#), "{over}");
        assert!(!over.contains("exif:GPSAltitude"), "{over}");
        assert!(over.contains("GPSMapDatum"), "{over}");
        assert_eq!(meta_of(&over).position, ours.position);
        assert_eq!(read(&over).unwrap().gps(), set_here(&ours));
    }

    /// A position withheld here is `greycard:Position` of `none`, read
    /// back as withheld: over our own GPS it takes the tags out; over
    /// another tool's it leaves them, and the packet gives no position
    /// to show for all of them.
    #[test]
    fn a_position_withheld_takes_ours_out_and_leaves_another_tools() {
        let ours = fresh(&placed(50.829_612, -0.857_104, Some(3.2)), None);
        let out = write(&ours, &withheld(), None).unwrap();
        assert!(
            out.contains("<greycard:Position>none</greycard:Position>"),
            "{out}"
        );
        assert!(!out.contains("GPS"), "{out}");
        assert_eq!(meta_of(&out), withheld());
        // Written again, nothing moves.
        assert_eq!(write(&out, &withheld(), None).unwrap(), out);

        let theirs = write(DIGIKAM_GEOTAGGED, &withheld(), None).unwrap();
        for tag in ["GPSLatitude", "GPSLongitude", "GPSAltitude", "GPSMapDatum"] {
            assert!(theirs.contains(tag), "{tag}\n{theirs}");
        }
        let packet = read(&theirs).unwrap();
        assert_eq!(packet.meta.position, Some(Place::Withheld));
        assert!(packet.gps().is_some(), "digiKam's word kept in the file");
        // A second write, with our `none` there, still leaves theirs.
        assert_eq!(write(&theirs, &withheld(), None).unwrap(), theirs);
        // A place set again is written over theirs, as before.
        let back = write(&theirs, &placed(1.5, 2.5, None), None).unwrap();
        assert!(
            back.contains(r#"exif:GPSLatitude="1,30.000000N""#),
            "{back}"
        );
    }

    /// Another tool's GPS that a place set here goes over is kept beside
    /// it, and comes back as it was when the place goes: undone to
    /// nothing said here, or withheld (jessolmstead/greycard#619). A
    /// second place over the first keeps theirs still, and so does a
    /// place set again over a withheld one.
    #[test]
    fn another_tools_gps_comes_back_when_the_place_set_here_goes() {
        let theirs = read(DIGIKAM_GEOTAGGED).unwrap();
        let said = |xml: &str| read(xml).unwrap().gps_said;
        let over = write(DIGIKAM_GEOTAGGED, &placed(1.5, 2.5, None), None).unwrap();
        assert!(
            over.contains(
                "<greycard:OtherGPS>GPSVersionID=2.0.0.0;GPSLatitude=50,49.776720N;\
                 GPSLongitude=0,51,25.5744W;GPSAltitude=32/10;GPSAltitudeRef=1</greycard:OtherGPS>"
            ),
            "{over}"
        );
        assert_eq!(read(&over).unwrap().gps(), Position::new(1.5, 2.5, None));
        let again = write(&over, &placed(3.5, 4.5, Some(10.0)), None).unwrap();
        assert_eq!(
            write(&again, &placed(3.5, 4.5, Some(10.0)), None).unwrap(),
            again,
            "written again, nothing moves"
        );
        for gone in [unplaced(), withheld()] {
            let back = write(&again, &gone, None).unwrap();
            assert_eq!(said(&back), theirs.gps_said, "{back}");
            assert!(!back.contains("OtherGPS"), "{back}");
            assert!(back.contains("GPSMapDatum"), "{back}");
            assert_eq!(meta_of(&back), gone);
            // A second write leaves theirs where they are.
            assert_eq!(said(&write(&back, &gone, None).unwrap()), theirs.gps_said);
        }
        let held = write(&again, &withheld(), None).unwrap();
        let placed_again = write(&held, &placed(1.5, 2.5, None), None).unwrap();
        let undone = write(&placed_again, &unplaced(), None).unwrap();
        assert_eq!(said(&undone), theirs.gps_said, "{undone}");
        // Over none of theirs, nothing is kept, and the tags go with ours.
        let ours = fresh(&placed(1.5, 2.5, None), None);
        assert!(!ours.contains("OtherGPS"), "{ours}");
        assert!(!write(&ours, &unplaced(), None).unwrap().contains("GPS"));
    }

    /// What `greycard:OtherGPS` keeps reads back as it was written; a
    /// text that names no tag is nothing kept.
    #[test]
    fn the_gps_kept_reads_back_as_written() {
        let tags = read(DIGIKAM_GEOTAGGED).unwrap().gps_said;
        assert_eq!(GpsTags::read(&tags.text()), Some(tags));
        assert_eq!(GpsTags::read(""), None);
        assert_eq!(GpsTags::read("GPSMapDatum=WGS-84;nonsense"), None);
    }

    #[test]
    fn the_gps_beside_a_frame_is_its_xmps() {
        let dir = greycard_core::testing::Scratch::new("xmp-gps");
        let raw = dir.join("IMG_0001.CR3");
        std::fs::write(&raw, b"raw").unwrap();
        assert_eq!(gps_beside(&raw), None, "no XMP");
        std::fs::write(short_path(&raw), DIGIKAM_GEOTAGGED).unwrap();
        assert_eq!(gps_beside(&raw), read(DIGIKAM_GEOTAGGED).unwrap().gps());
        assert!(gps_beside(&raw).is_some());
        std::fs::write(short_path(&raw), "<x:xmpmeta>").unwrap();
        assert_eq!(gps_beside(&raw), None, "one that will not read");
    }

    #[test]
    fn a_gps_coordinate_is_read_in_every_spelling_and_nonsense_is_none() {
        let at = |lat: &str, lon: &str| {
            read(&format!(
                r#"<x:xmpmeta xmlns:x="adobe:ns:meta/"><rdf:RDF xmlns:rdf="{RDF}"><rdf:Description xmlns:exif="{EXIF}" exif:GPSLatitude="{lat}" exif:GPSLongitude="{lon}"/></rdf:RDF></x:xmpmeta>"#
            ))
            .unwrap()
            .gps()
            .map(|p| (p.lat(), p.lon()))
        };
        let here = Some((50.829612, -0.857104));
        assert_eq!(at("50,49.77672N", "0,51.42624W"), here);
        assert_eq!(at("50,49,46.6032N", "0,51,25.5744W"), here);
        assert_eq!(at(" 50,49.77672N ", "0,51.42624w"), here);
        assert_eq!(at("90,0N", "180,0E"), Some((90.0, 180.0)));
        for (lat, lon) in [
            // Decimal degrees, and a space before the letter, are no
            // XMP coordinate (`exif::Position::from_xmp`).
            ("50.829612", "-0.857104"),
            ("50,49.77672 N", "0,51.42624W"),
            ("91,0N", "0,0E"),
            ("50,61N", "0,0E"),
            ("50,10X", "0,0E"),
            ("north", "0,0E"),
            ("", "0,0E"),
            ("50,1,2,3N", "0,0E"),
            ("50,1N", "0,0N"),
            ("-50,1N", "0,0E"),
            ("NaN", "0"),
        ] {
            assert_eq!(at(lat, lon), None, "{lat} {lon}");
        }
    }

    /// The whole composition table: every camera tag against every
    /// turn, out to `tiff:Orientation` and back again.
    #[test]
    fn the_orientation_composes_the_camera_tag_with_the_turn_both_ways() {
        for code in 1..=8u16 {
            let camera = Orientation::from_exif(code).unwrap();
            for quarters in 0..4u8 {
                let turn = Turn::new(camera, quarters);
                let xml = fresh(&Meta::default(), Some(turn));
                let shown = camera.turned(i32::from(quarters));
                assert!(
                    xml.contains(&format!(
                        "<tiff:Orientation>{}</tiff:Orientation>",
                        shown.to_exif()
                    )),
                    "{code} + {quarters}: {xml}"
                );
                // And back: the packet read against the same camera
                // tag gives the turn that was put in.
                let packet = read(&xml).unwrap();
                assert_eq!(
                    packet.turn_over(camera),
                    Some(quarters),
                    "{code} + {quarters}"
                );
                // A turn is the four quarters and nothing else: read
                // against a tag on the other side of the mirror, the
                // packet says nothing rather than something wrong.
                let mirrored = Orientation::from_exif(if code <= 4 { 5 } else { 1 }).unwrap();
                let crossed = mirrored.turns_from(camera).is_none();
                assert_eq!(
                    packet.turn_over(mirrored).is_none(),
                    crossed,
                    "{code} + {quarters}"
                );
            }
        }
    }

    #[test]
    fn a_caller_with_no_camera_tag_neither_writes_nor_believes_the_orientation() {
        // Nothing to say: the property is not written.
        let xml = fresh(&full(), None);
        assert!(!xml.contains("Orientation"), "{xml}");
        // And one already in the file is left exactly where it is,
        // rather than being taken for ours and removed.
        let theirs = fresh(&Meta::default(), Some(Turn::new(Orientation::Rotate90, 0)));
        let out = write(&theirs, &full(), None).unwrap();
        assert!(
            out.contains("<tiff:Orientation>6</tiff:Orientation>"),
            "{out}"
        );
        // The property itself is still read, whatever the writing
        // end could say about it; it is `turn_over` that wants a tag
        // to measure it against, and `adopt` that asks for one.
        assert_eq!(
            read(&theirs).unwrap().turn_over(Orientation::Normal),
            Some(1)
        );
    }

    #[test]
    fn an_orientation_that_is_not_a_tag_is_not_an_orientation_that_was_said() {
        for value in ["0", "9", "left", "", "6.5"] {
            let xml = fresh(&Meta::default(), None).replace(
                "<rdf:Description rdf:about=\"\"",
                &format!(
                    "<rdf:Description rdf:about=\"\" xmlns:tiff=\"{TIFF}\" tiff:Orientation=\"{value}\""
                ),
            );
            assert_eq!(
                read(&xml).unwrap().turn_over(Orientation::Normal),
                None,
                "{value}"
            );
        }
    }

    /// An XMP's turn changes the sidecar's turn and no state (§724),
    /// its masks shown turned with the frame by the shape the sidecar
    /// knows; with no shape known and a frame whose file will not say
    /// one, the frame is not turned at all, and the caller is told.
    #[test]
    fn an_xmp_turn_writes_no_state_and_is_made_by_the_frame_s_shape() {
        use greycard_edit::mask::{Component, Mask, Shape, Turned};
        let dir = greycard_core::testing::Scratch::new("xmp-placed");
        let frame = dir.join("IMG_7001.CR3");
        std::fs::write(&frame, b"raw").unwrap();
        std::fs::write(
            long_path(&frame),
            fresh(&Meta::default(), Some(Turn::new(Orientation::Rotate90, 0))),
        )
        .unwrap();
        let mut placed = greycard_edit::Edit::default();
        placed.geometry.crop = Some(greycard_edit::geometry::Crop::of([0.1, 0.2, 0.5, 0.6]));
        placed.adjustments.push(greycard_edit::Adjustment {
            id: 1,
            mask: Mask {
                components: vec![Component {
                    shape: Shape::Radial {
                        center: [0.3, 0.4],
                        radius: [0.1, 0.05],
                        angle: 10.0,
                        feather: 0.5,
                    },
                    ..Component::default()
                }],
                ..Mask::default()
            },
            ..Default::default()
        });
        // The frame's file says nothing of its shape, and nothing else
        // has: not turned.
        let mut unknown = greycard_edit::Sidecar::default();
        unknown.record(placed.clone());
        let before = unknown.clone();
        let took = adopt(&frame, &mut unknown, || Some(Orientation::Normal));
        assert_eq!(took.turned, None);
        assert!(took.unmeasured);
        assert_eq!(unknown.turn, 0);
        assert_eq!(unknown.line, before.line);
        // Owed, the packet marked as taken: once the frame can be
        // measured, the next read turns it, and the one after has
        // nothing new.
        assert_eq!(unknown.turn_owed, Some(1));
        assert!(unknown.xmp.is_some());
        unknown.frame_known(1.5);
        let took = adopt(&frame, &mut unknown, || Some(Orientation::Normal));
        assert_eq!(took.turned, Some(1));
        assert!(!took.unmeasured);
        assert_eq!(unknown.turn, 1);
        assert_eq!(unknown.turn_owed, None);
        let took = adopt(&frame, &mut unknown, || Some(Orientation::Normal));
        assert!(!took.moved());
        // Known: turned, the state as written where it was.
        let mut sidecar = greycard_edit::Sidecar::default();
        sidecar.record(placed.clone());
        sidecar.frame_known(1.5);
        let took = adopt(&frame, &mut sidecar, || Some(Orientation::Normal));
        assert_eq!(took.turned, Some(1));
        assert!(!took.unmeasured);
        assert_eq!(sidecar.turn, 1);
        assert_eq!(*sidecar.current_written(), placed);
        let mut turned = placed.clone();
        turned.turn(1, Some(Turned::new(1, 1.5)));
        assert_eq!(*sidecar.current(), turned);
    }

    /// An XMP turn nothing can measure is owed apart from the packet's
    /// mark: the packet's meta is taken once, so a rating changed here
    /// afterwards stands at every read, and the turn is made at the
    /// first read that can measure the frame, even after this build has
    /// written the packet again with the sidecar's own turn.
    #[test]
    fn an_unmeasured_xmp_turn_is_owed_and_the_meta_is_taken_once() {
        use greycard_edit::mask::{Component, Mask, Shape};
        let dir = greycard_core::testing::Scratch::new("xmp-owed");
        let frame = dir.join("IMG_7002.CR3");
        std::fs::write(&frame, b"raw").unwrap();
        let said = Meta {
            rating: 3,
            ..Meta::default()
        };
        std::fs::write(
            long_path(&frame),
            fresh(&said, Some(Turn::new(Orientation::Rotate90, 0))),
        )
        .unwrap();
        let mut placed = greycard_edit::Edit::default();
        placed.adjustments.push(greycard_edit::Adjustment {
            id: 1,
            mask: Mask {
                components: vec![Component {
                    shape: Shape::Subject {},
                    ..Component::default()
                }],
                ..Mask::default()
            },
            ..Default::default()
        });
        let mut s = greycard_edit::Sidecar::default();
        s.record(placed);
        let took = adopt(&frame, &mut s, || Some(Orientation::Normal));
        assert!(took.unmeasured);
        assert_eq!((s.turn, s.turn_owed), (0, Some(1)));
        assert_eq!(s.meta.rating, 3);
        assert!(s.xmp.is_some(), "the packet's meta taken");
        // A rating changed here stands at the next read.
        s.meta.rating = 5;
        let took = adopt(&frame, &mut s, || Some(Orientation::Normal));
        assert!(!took.moved());
        assert_eq!((s.meta.rating, s.turn_owed), (5, Some(1)));
        // This build writes the packet with the turn the sidecar says
        // for it: the owed one, so the other program's rotation stays in
        // the packet. The turn is owed still, through the sidecar's file.
        s.xmp = save(
            &frame,
            &s.meta,
            Some(Turn::new(Orientation::Normal, s.xmp_turn())),
        )
        .unwrap();
        let packet = read(&std::fs::read_to_string(long_path(&frame)).unwrap()).unwrap();
        assert_eq!(packet.turn_over(Orientation::Normal), Some(1));
        let mut back =
            greycard_edit::Sidecar::from_json(&s.to_json(), &greycard_edit::Edit::default())
                .unwrap();
        assert_eq!(back.turn_owed, Some(1));
        let mut by_hand = back.clone();
        // Measured: the next read makes it.
        back.frame_known(1.5);
        let took = adopt(&frame, &mut back, || Some(Orientation::Normal));
        assert_eq!(took.turned, Some(1));
        assert_eq!((back.turn, back.turn_owed), (1, None));
        assert_eq!(back.meta.rating, 5);
        // Turned by hand to 3 instead: the next read leaves it there.
        by_hand.frame_known(1.5);
        assert!(by_hand.turn_by(3, None).is_some());
        let took = adopt(&frame, &mut by_hand, || Some(Orientation::Normal));
        assert_eq!(took.turned, None);
        assert_eq!((by_hand.turn, by_hand.turn_owed), (3, None));
    }

    #[test]
    fn an_xmp_turn_is_adopted_against_the_frames_own_tag() {
        let dir = greycard_core::testing::Scratch::new("xmp-turn");
        let frame = dir.join("IMG_7000.CR3");
        std::fs::write(&frame, b"raw").unwrap();
        // Somebody else's packet: the frame shows at 8 where the
        // camera said 6, which is a half turn.
        std::fs::write(
            long_path(&frame),
            fresh(&Meta::default(), Some(Turn::new(Orientation::Rotate270, 0))),
        )
        .unwrap();
        let mut sidecar = greycard_edit::Sidecar::default();
        sidecar.frame_known(1.5);
        assert!(adopt(&frame, &mut sidecar, || Some(Orientation::Rotate90)).moved());
        assert_eq!(sidecar.turn, 2);
        // Taken once; the same file says nothing new.
        assert!(!adopt(&frame, &mut sidecar, || Some(Orientation::Rotate90)).moved());
        // A packet claiming a mirror is not a turn, and leaves the
        // sidecar where it is.
        let mut mirrored = greycard_edit::Sidecar::default();
        mirrored.turn_by(1, Some(1.5));
        std::fs::write(
            long_path(&frame),
            fresh(
                &Meta::default(),
                Some(Turn::new(Orientation::FlipHorizontal, 0)),
            ),
        )
        .unwrap();
        adopt(&frame, &mut mirrored, || Some(Orientation::Rotate90));
        assert_eq!(mirrored.turn, 1);
    }

    /// An XMP past the most read is not read by the open's adoption:
    /// the sidecar's meta stands, nothing is marked, no panic. One
    /// exactly at the most still reads. Sparse files, so no 64 MB is
    /// written.
    #[test]
    fn an_xmp_past_the_most_is_not_adopted() {
        let dir = tempdir("most");
        let frame = dir.join("IMG_0001.CR3");
        std::fs::write(&frame, b"raw").unwrap();
        let sized = |len: usize| {
            let file = std::fs::File::create(short_path(&frame)).unwrap();
            file.set_len(len as u64).unwrap();
        };
        sized(BESIDE_MOST + 1);
        let err = bytes_of(&short_path(&frame)).unwrap_err();
        assert_eq!(err.kind(), std::io::ErrorKind::FileTooLarge);
        let mut sidecar = greycard_edit::Sidecar::default();
        sidecar.meta.rating = 2;
        assert!(!adopt(&frame, &mut sidecar, || None).moved());
        assert_eq!(sidecar.meta.rating, 2);
        assert!(sidecar.xmp.is_none());

        sized(BESIDE_MOST);
        assert_eq!(bytes_of(&short_path(&frame)).unwrap().len(), BESIDE_MOST);
    }

    #[test]
    fn a_reject_is_a_rating_of_minus_one_both_ways() {
        let reject = Meta {
            flag: Flag::Reject,
            ..Meta::default()
        };
        let xml = fresh(&reject, None);
        assert!(xml.contains("<xmp:Rating>-1</xmp:Rating>"), "{xml}");
        assert_eq!(meta_of(&xml), reject);
        // Bridge's and darktable's -1, with nothing of ours beside
        // it, is a reject here too, and says so about the flag.
        let theirs = r#"<x:xmpmeta xmlns:x="adobe:ns:meta/"><rdf:RDF
            xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#"><rdf:Description
            rdf:about="" xmlns:xmp="http://ns.adobe.com/xap/1.0/"
            xmp:Rating="-1"/></rdf:RDF></x:xmpmeta>"#;
        let packet = read(theirs).unwrap();
        assert_eq!(packet.meta, reject);
        assert!(packet.has(Prop::Flag) && packet.has(Prop::Rating));
        // A frame that is rejected and rated keeps both: the stars
        // are the field's own meaning, the reject is ours.
        let both = Meta {
            rating: 3,
            flag: Flag::Reject,
            ..Meta::default()
        };
        let xml = fresh(&both, None);
        assert!(xml.contains("<xmp:Rating>3</xmp:Rating>"), "{xml}");
        assert_eq!(meta_of(&xml), both);
        // And a pick, which no standard field holds, is ours alone.
        let pick = Meta {
            flag: Flag::Pick,
            ..Meta::default()
        };
        assert!(!fresh(&pick, None).contains("Rating"));
        assert_eq!(meta_of(&fresh(&pick, None)), pick);
    }

    #[test]
    fn a_packet_that_says_nothing_about_a_field_leaves_it_alone() {
        let mine = full();
        // A sidecar somebody else wrote that mentions one property
        // and is silent about the rest.
        let theirs = r#"<x:xmpmeta xmlns:x="adobe:ns:meta/"><rdf:RDF
            xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#"><rdf:Description
            rdf:about="" xmlns:xmp="http://ns.adobe.com/xap/1.0/"
            xmlns:exif="http://ns.adobe.com/exif/1.0/"
            exif:LensModel="RF 50mm F1.2 L USM" xmp:Rating="1"/></rdf:RDF></x:xmpmeta>"#;
        let packet = read(theirs).unwrap();
        let over = packet.over(&mine);
        assert_eq!(over.rating, 1, "the one it spoke about moved");
        assert_eq!(over.keywords, mine.keywords, "the five it did not, did not");
        assert_eq!((over.title, over.caption), (mine.title, mine.caption));
        assert_eq!((over.label, over.flag), (mine.label, mine.flag));
        // A packet with nothing of ours in it at all changes nothing.
        let none =
            read(r#"<rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#"/>"#).unwrap();
        assert!(!none.says_anything());
        assert_eq!(none.over(&full()), full());
    }

    #[test]
    fn a_property_that_is_there_and_empty_clears() {
        // An empty Bag is a tool saying there are no keywords; a
        // second description's empty Bag has the last word, as the
        // last value of any field does.
        let xml = r#"<x:xmpmeta xmlns:x="adobe:ns:meta/"><rdf:RDF
            xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#">
            <rdf:Description rdf:about="" xmlns:dc="http://purl.org/dc/elements/1.1/">
             <dc:subject><rdf:Bag><rdf:li>Skye</rdf:li></rdf:Bag></dc:subject>
            </rdf:Description>
            <rdf:Description rdf:about="" xmlns:dc="http://purl.org/dc/elements/1.1/">
             <dc:subject><rdf:Bag/></dc:subject>
             <dc:title><rdf:Alt><rdf:li xml:lang="x-default"></rdf:li></rdf:Alt></dc:title>
            </rdf:Description></rdf:RDF></x:xmpmeta>"#;
        let packet = read(xml).unwrap();
        assert!(packet.meta.keywords.is_empty() && packet.meta.title.is_empty());
        let over = packet.over(&full());
        assert!(over.keywords.is_empty(), "the empty Bag cleared them");
        assert!(over.title.is_empty());
        assert_eq!(over.rating, 4, "and said nothing about the rating");
    }

    /// What Lightroom Classic writes beside a raw: `crs:` as
    /// attributes, an `xmpMM:` chain, the rating as an attribute.
    fn lightroom() -> String {
        r#"<?xpacket begin="﻿" id="W5M0MpCehiHzreSzNTczkc9d"?>
<x:xmpmeta xmlns:x="adobe:ns:meta/" x:xmptk="Adobe XMP Core 7.0-c000 1.000000, 0000/00/00-00:00:00        ">
 <rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#">
  <rdf:Description rdf:about=""
    xmlns:xmp="http://ns.adobe.com/xap/1.0/"
    xmlns:xmpMM="http://ns.adobe.com/xap/1.0/mm/"
    xmlns:dc="http://purl.org/dc/elements/1.1/"
    xmlns:lr="http://ns.adobe.com/lightroom/1.0/"
    xmlns:crs="http://ns.adobe.com/camera-raw-settings/1.0/"
   xmp:ModifyDate="2026-09-19T11:04:22+01:00"
   xmp:Rating="2"
   xmp:Label="Blue"
   xmpMM:DocumentID="xmp.did:4d2ab2c0-8a11-4e0a-9d33-0c5f0a2b1111"
   xmpMM:InstanceID="xmp.iid:4d2ab2c0-8a11-4e0a-9d33-0c5f0a2b2222"
   crs:Version="15.4"
   crs:ProcessVersion="15.4"
   crs:WhiteBalance="As Shot"
   crs:Exposure2012="+0.35"
   crs:Contrast2012="+12"
   crs:HasSettings="True">
   <dc:subject>
    <rdf:Bag>
     <rdf:li>Skye</rdf:li>
    </rdf:Bag>
   </dc:subject>
   <lr:hierarchicalSubject>
    <rdf:Bag>
     <rdf:li>Places|Scotland|Skye</rdf:li>
    </rdf:Bag>
   </lr:hierarchicalSubject>
   <xmpMM:History>
    <rdf:Seq>
     <rdf:li
      stEvt:action="derived"
      stEvt:parameters="converted from image/x-canon-cr3 to image/dng"
      xmlns:stEvt="http://ns.adobe.com/xap/1.0/sType/ResourceEvent#"/>
    </rdf:Seq>
   </xmpMM:History>
   <crs:ToneCurvePV2012>
    <rdf:Seq>
     <rdf:li>0, 0</rdf:li>
     <rdf:li>255, 255</rdf:li>
    </rdf:Seq>
   </crs:ToneCurvePV2012>
  </rdf:Description>
 </rdf:RDF>
</x:xmpmeta>
<?xpacket end="w"?>
"#
        .to_string()
    }

    #[test]
    fn a_lightroom_packet_keeps_its_own_blocks_byte_for_byte() {
        let xml = lightroom();
        let mut meta = meta_of(&xml);
        assert_eq!(meta.rating, 2);
        assert_eq!(meta.label, Label::Blue);
        // The leaf in `dc:subject` is implied by Lightroom's path.
        assert_eq!(meta.keywords, ["Places/Scotland/Skye"]);
        meta.set_rating(5);
        let out = write(&xml, &meta, None).unwrap();

        // Everything that is not ours is where it was.
        for block in [
            r#"crs:Version="15.4""#,
            r#"crs:Exposure2012="+0.35""#,
            r#"crs:HasSettings="True""#,
            r#"xmpMM:DocumentID="xmp.did:4d2ab2c0-8a11-4e0a-9d33-0c5f0a2b1111""#,
            r#"xmp:ModifyDate="2026-09-19T11:04:22+01:00""#,
            "   <xmpMM:History>\n    <rdf:Seq>\n     <rdf:li\n      stEvt:action=\"derived\"",
            "   <crs:ToneCurvePV2012>\n    <rdf:Seq>\n     <rdf:li>0, 0</rdf:li>",
            "<?xpacket end=\"w\"?>",
        ] {
            assert!(out.contains(block), "{block} went missing\n{out}");
        }
        // The rating moved and nothing else did: one character. The
        // keywords did not move, so Lightroom's paths stayed.
        assert_eq!(out, xml.replace(r#"xmp:Rating="2""#, r#"xmp:Rating="5""#));
        assert!(out.contains("Places|Scotland|Skye"), "{out}");
        assert_eq!(meta_of(&out), meta);
    }

    #[test]
    fn a_keyword_moving_keeps_lightrooms_paths_in_step() {
        let xml = lightroom();
        let mut meta = meta_of(&xml);
        meta.add_keyword("Tide");
        let out = write(&xml, &meta, None).unwrap();
        // The flat list is rewritten with every part of the path, and
        // the paths with every keyword, in order.
        assert_eq!(subjects(&out), ["Places", "Scotland", "Skye", "Tide"]);
        assert_eq!(
            bag_of(&out, LR, "hierarchicalSubject"),
            ["Places|Scotland|Skye", "Tide"]
        );
        assert!(out.contains(r#"crs:Exposure2012="+0.35""#), "{out}");
        assert_eq!(meta_of(&out).keywords, ["Places/Scotland/Skye", "Tide"]);

        // The path taken off takes Lightroom's copy with it, rather
        // than leave one Lightroom would believe over the flat list.
        meta.set_keywords(vec!["Tide".into()]);
        let out = write(&out, &meta, None).unwrap();
        assert!(!out.contains("hierarchicalSubject"), "{out}");
        assert_eq!(subjects(&out), ["Tide"]);
        assert_eq!(meta_of(&out).keywords, ["Tide"]);
    }

    /// The items of every `dc:subject` in a packet, in order.
    fn subjects(xml: &str) -> Vec<String> {
        bag_of(xml, DC, "subject")
    }

    /// The items of every `ns:name` in a packet, in order.
    fn bag_of(xml: &str, ns: &str, name: &str) -> Vec<String> {
        let doc = roxmltree::Document::parse(xml).unwrap();
        doc.descendants()
            .filter(|n| n.tag_name().namespace() == Some(ns) && n.tag_name().name() == name)
            .flat_map(|n| items(&n))
            .collect()
    }

    #[test]
    fn a_field_taken_off_a_lightroom_packet_takes_its_line_with_it() {
        let xml = lightroom();
        let mut meta = meta_of(&xml);
        meta.label = Label::None;
        meta.set_keywords(Vec::new());
        meta.flag = Flag::Pick;
        let out = write(&xml, &meta, None).unwrap();
        assert!(!out.contains("xmp:Label"), "{out}");
        assert!(!out.contains("dc:subject"), "{out}");
        assert!(!out.contains("<rdf:Bag>"), "{out}");
        // No blank line where the keywords were.
        assert!(!out.contains("\n\n"), "{out}");
        // The flag arrived with a namespace the file did not bind.
        assert!(
            out.contains(&format!(r#"xmlns:greycard="{GREYCARD}""#)),
            "{out}"
        );
        assert!(out.contains("<greycard:Flag>pick</greycard:Flag>"), "{out}");
        assert!(out.contains(r#"crs:Contrast2012="+12""#), "{out}");
        assert_eq!(meta_of(&out), meta);
    }

    #[test]
    fn a_packet_written_with_other_prefixes_is_read_and_kept() {
        // darktable's element form, an unusual prefix, and a
        // description with nothing of ours beside one that has.
        let xml = r#"<x:xmpmeta xmlns:x="adobe:ns:meta/">
 <rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#">
  <rdf:Description rdf:about="" xmlns:dt="http://ns.adobe.com/xap/1.0/">
   <dt:Rating>1</dt:Rating>
  </rdf:Description>
 </rdf:RDF>
</x:xmpmeta>"#;
        let mut meta = meta_of(xml);
        assert_eq!(meta.rating, 1);
        meta.set_rating(4);
        meta.set_title("Skye");
        let out = write(xml, &meta, None).unwrap();
        // The element form stayed, under the prefix the file chose.
        assert!(out.contains("<dt:Rating>4</dt:Rating>"), "{out}");
        // dc was not bound, so the title brought its own binding.
        assert!(
            out.contains(r#"xmlns:dc="http://purl.org/dc/elements/1.1/""#),
            "{out}"
        );
        assert_eq!(meta_of(&out), meta);
    }

    #[test]
    fn the_lines_a_write_adds_end_the_way_the_file_ends_its_own() {
        let xml = lightroom().replace('\n', "\r\n");
        let mut meta = meta_of(&xml);
        meta.set_title("Low tide");
        let out = write(&xml, &meta, None).unwrap();
        assert!(out.contains("<dc:title>"), "{out}");
        // Every newline in the result is half of a CRLF.
        assert_eq!(out.matches('\n').count(), out.matches("\r\n").count());
        assert_eq!(meta_of(&out), meta);
    }

    #[test]
    fn a_value_a_packet_spells_oddly_costs_that_field_alone() {
        let xml = r#"<x:xmpmeta xmlns:x="adobe:ns:meta/"><rdf:RDF
          xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#"><rdf:Description
          rdf:about="" xmlns:xmp="http://ns.adobe.com/xap/1.0/"
          xmp:Rating="lots" xmp:Label="Chartreuse"/></rdf:RDF></x:xmpmeta>"#;
        let packet = read(xml).unwrap();
        assert!(packet.meta.is_empty());
        // A rating that cannot be read is not a rating that was
        // said; the label, which was said, clears.
        assert!(!packet.has(Prop::Rating) && packet.has(Prop::Label));
        // A rating written as a real, and one past the top of the
        // scale, land where the `.gcd`'s loose read puts them.
        let stars = |v: &str| meta_of(&xml.replace(r#""lots""#, v)).rating;
        assert_eq!(stars(r#""3.0""#), 3);
        assert_eq!(stars(r#""4.6""#), 5);
        assert_eq!(stars(r#""9""#), STARS);
        assert_eq!(stars(r#""1e9""#), STARS);
    }

    #[test]
    fn a_packet_that_will_not_parse_is_an_error_and_not_a_rewrite() {
        assert!(read("<x:xmpmeta><unclosed>").is_err());
        assert!(write("<x:xmpmeta><unclosed>", &full(), None).is_err());
        // Well formed, but no description to put anything in.
        assert!(write("<hello/>", &full(), None).is_err());
    }

    #[test]
    fn keywords_come_back_in_order_and_from_either_container() {
        let meta = meta_of(
            r#"<x:xmpmeta xmlns:x="adobe:ns:meta/"><rdf:RDF
            xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#"><rdf:Description
            rdf:about="" xmlns:dc="http://purl.org/dc/elements/1.1/">
            <dc:subject><rdf:Seq><rdf:li>sea</rdf:li><rdf:li> rocks </rdf:li>
            <rdf:li>Sea</rdf:li></rdf:Seq></dc:subject>
            <dc:description>  a caption  </dc:description>
            </rdf:Description></rdf:RDF></x:xmpmeta>"#,
        );
        assert_eq!(meta.keywords, ["sea", "rocks"]);
        assert_eq!(meta.caption, "a caption", "trimmed on the way into Meta");
    }

    /// A High Res Shot's `P1.xmp` is the ORF's, never its ORI's: the
    /// ORF reads and moves it, the ORI has only its long name, with
    /// its ORF there or not, and never makes the short one.
    #[test]
    fn the_short_name_is_the_orfs_never_its_oris() {
        let dir = tempdir("ori");
        let (orf, ori) = (dir.join("P1.ORF"), dir.join("P1.ORI"));
        for f in [&orf, &ori] {
            std::fs::write(f, b"raw").unwrap();
        }
        std::fs::write(short_path(&orf), fresh(&full(), None)).unwrap();
        assert_eq!(paths_of(&orf), [short_path(&orf)]);
        assert!(paths_of(&ori).is_empty());
        assert_eq!(beside(&ori).own, None);
        std::fs::write(long_path(&ori), fresh(&Meta::default(), None)).unwrap();
        assert_eq!(paths_of(&ori), [long_path(&ori)]);
        // The ORF gone: the short name is nobody's.
        std::fs::remove_file(&orf).unwrap();
        assert!(paths_of(&orf).is_empty());
        assert_eq!(paths_of(&ori), [long_path(&ori)]);
        // An ORI alone makes only its long name, and reads no culling
        // tool's short one.
        let lone = dir.join("P2.ORI");
        std::fs::write(&lone, b"raw").unwrap();
        assert_eq!(write_path(&lone, true), Some(long_path(&lone)));
        let culled = Meta {
            rating: 4,
            ..Meta::default()
        };
        std::fs::write(short_path(&lone), fresh(&culled, None)).unwrap();
        let found = beside(&lone);
        assert!(found.own.is_none() && found.shared.is_none());
        // A DNG beside an ORI and no ORF owns the stem's, as on master.
        let (dng, its_ori) = (dir.join("P3.DNG"), dir.join("P3.ORI"));
        for f in [&dng, &its_ori] {
            std::fs::write(f, b"raw").unwrap();
        }
        std::fs::write(short_path(&dng), fresh(&culled, None)).unwrap();
        assert_eq!(paths_of(&dng), [short_path(&dng)]);
        assert!(paths_of(&its_ori).is_empty());
    }

    /// [`beside`] over every raw of a folder of 2,500 CR3s, each with
    /// its short XMP, timed: one listing a raw, as an index pass reads
    /// them. Run with `--ignored --nocapture`.
    #[test]
    #[ignore = "a measurement, not a test"]
    fn beside_over_a_folder_of_short_xmps_timed() {
        let dir = tempdir("timed");
        let raws: Vec<PathBuf> = (0..2_500)
            .map(|i| {
                let raw = dir.join(format!("IMG_{i:05}.CR3"));
                std::fs::write(&raw, b"raw").unwrap();
                std::fs::write(short_path(&raw), b"<x/>").unwrap();
                raw
            })
            .collect();
        let started = std::time::Instant::now();
        let owned = raws.iter().filter(|r| beside(r).own.is_some()).count();
        println!(
            "{} raws: {:.2} s",
            raws.len(),
            started.elapsed().as_secs_f64()
        );
        assert_eq!(owned, raws.len());
    }

    /// The ORI rated 5 in its own XMP, the ORF's `P.xmp` rated 1 with
    /// a keyword; the ORF deleted outside greycard. The ORI's next
    /// adoption takes nothing from `P.xmp`, and its writes still go to
    /// `P.ORI.xmp`, `P.xmp` untouched.
    #[test]
    fn an_ori_whose_orf_is_gone_takes_nothing_of_the_stems_xmp() {
        let dir = tempdir("ori-gone");
        let (orf, ori) = (dir.join("P.ORF"), dir.join("P.ORI"));
        for f in [&orf, &ori] {
            std::fs::write(f, b"raw").unwrap();
        }
        let five = Meta {
            rating: 5,
            ..Meta::default()
        };
        save(&ori, &five, None).unwrap();
        assert!(long_path(&ori).exists());
        let mut theirs = Meta {
            rating: 1,
            ..Meta::default()
        };
        theirs.set_keywords(vec!["harbor".into()]);
        save(&orf, &theirs, None).unwrap();
        assert_eq!(path_of(&orf), Some(short_path(&orf)));
        let stem_xmp = std::fs::read(short_path(&orf)).unwrap();

        std::fs::remove_file(&orf).unwrap();
        let mut sidecar = greycard_edit::Sidecar {
            meta: five.clone(),
            ..Default::default()
        };
        adopt(&ori, &mut sidecar, || None);
        assert_eq!(sidecar.meta.rating, 5);
        assert!(sidecar.meta.keywords.is_empty());
        assert_eq!(write_path(&ori, true), Some(long_path(&ori)));
        save(&ori, &sidecar.meta, None).unwrap();
        assert_eq!(std::fs::read(short_path(&orf)).unwrap(), stem_xmp);
    }

    #[test]
    fn the_long_name_is_the_only_one_a_paired_frame_owns() {
        let dir = tempdir("names");
        let frame = dir.join("IMG_0001.CR3");
        std::fs::write(&frame, b"raw").unwrap();
        assert!(short_path(&frame).ends_with("IMG_0001.xmp"));
        assert!(long_path(&frame).ends_with("IMG_0001.CR3.xmp"));
        assert_eq!(path_of(&frame), None);

        // Nothing to say, nothing made.
        save(&frame, &Meta::default(), None).unwrap();
        assert_eq!(path_of(&frame), None);

        // The short name, Lightroom's, when the folder is bare.
        let meta = full();
        save(&frame, &meta, None).unwrap();
        assert_eq!(path_of(&frame), Some(short_path(&frame)));
        assert_eq!(
            meta_of(&std::fs::read_to_string(short_path(&frame)).unwrap()),
            meta
        );

        // darktable's name, when darktable got there first.
        let other = dir.join("IMG_0002.CR3");
        std::fs::write(&other, b"raw").unwrap();
        std::fs::write(long_path(&other), fresh(&Meta::default(), None)).unwrap();
        assert_eq!(path_of(&other), Some(long_path(&other)));
        save(&other, &meta, None).unwrap();
        assert!(!short_path(&other).exists());
        assert_eq!(
            meta_of(&std::fs::read_to_string(long_path(&other)).unwrap()),
            meta
        );

        // A raw and a JPEG of one shot: IMG_0003.xmp is neither
        // frame's, for reading or for writing, whoever wrote it.
        let raw = dir.join("IMG_0003.CR3");
        std::fs::write(&raw, b"raw").unwrap();
        std::fs::write(dir.join("IMG_0003.JPG"), b"jpeg").unwrap();
        std::fs::write(short_path(&raw), fresh(&meta, None)).unwrap();
        assert_eq!(path_of(&raw), None, "the short name is not ours");
        save(&raw, &meta, None).unwrap();
        assert!(long_path(&raw).exists());
        assert_eq!(
            std::fs::read_to_string(short_path(&raw)).unwrap(),
            fresh(&meta, None),
            "and was not written over"
        );

        // Both there and ours: the newer is the one to read and the
        // one to write, which are the same file.
        std::fs::write(long_path(&frame), fresh(&Meta::default(), None)).unwrap();
        touch(&short_path(&frame), 1_000_000_000);
        touch(&long_path(&frame), 2_000_000_000);
        assert_eq!(path_of(&frame), Some(long_path(&frame)));
        assert_eq!(write_path(&frame, true), Some(long_path(&frame)));
    }

    /// macOS's `._` files beside a raw are not its XMP, and do not
    /// make it one of a pair that loses the short name.
    #[test]
    fn a_resource_fork_is_not_a_frames_xmp() {
        let dir = tempdir("fork");
        let frame = dir.join("IMG.CR3");
        std::fs::write(&frame, b"raw").unwrap();
        for name in ["._IMG.CR3", "._IMG.xmp", "._IMG.CR3.xmp", ".DS_Store"] {
            std::fs::write(dir.join(name), b"mac").unwrap();
        }
        assert_eq!(paths_of(&frame), Vec::<PathBuf>::new());
        assert_eq!(path_of(&frame), None);
        assert_eq!(write_path(&frame, true), Some(short_path(&frame)));
    }

    /// Another program's sidecar of a raw, by the short name: a rating,
    /// a keyword, and a develop of its own.
    const THEIRS: &str = r#"<x:xmpmeta xmlns:x="adobe:ns:meta/">
 <rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#">
  <rdf:Description rdf:about=""
    xmlns:xmp="http://ns.adobe.com/xap/1.0/"
    xmlns:dc="http://purl.org/dc/elements/1.1/"
    xmlns:crs="http://ns.adobe.com/camera-raw-settings/1.0/"
    xmp:Rating="5"
    crs:Exposure2012="+0.50">
   <dc:subject><rdf:Bag><rdf:li>harbor</rdf:li></rdf:Bag></dc:subject>
  </rdf:Description>
 </rdf:RDF>
</x:xmpmeta>"#;

    /// A raw and `others` beside it in a fresh folder, with [`THEIRS`]
    /// by the short name.
    fn raw_beside(name: &str, others: &[&str]) -> (greycard_core::testing::Scratch, PathBuf) {
        let dir = tempdir(name);
        let raw = dir.join("IMG_0001.CR3");
        std::fs::write(&raw, b"raw").unwrap();
        for other in others {
            std::fs::write(dir.join(other), b"theirs").unwrap();
        }
        std::fs::write(short_path(&raw), THEIRS).unwrap();
        (dir, raw)
    }

    /// Issue 229: another program's sidecar, a note, or a file with no
    /// extension, of the frame's stem in any case, is no picture: the
    /// short XMP stays the frame's to read and to write, and no long
    /// one is made beside it.
    #[test]
    fn a_file_of_the_stem_that_is_no_picture_leaves_the_short_xmp_the_frames() {
        let others = [
            "IMG_0001.on1",
            "img_0001.PP3",
            "Img_0001.Dop",
            "IMG_0001.TXT",
            "img_0001",
        ];
        for (i, other) in others.into_iter().enumerate() {
            let (_dir, raw) = raw_beside(&format!("no-picture-{i}"), &[other]);
            assert_eq!(path_of(&raw), Some(short_path(&raw)), "{other}");
            assert_eq!(paths_of(&raw), [short_path(&raw)], "{other}");
            let mut sidecar = greycard_edit::Sidecar::default();
            assert!(adopt(&raw, &mut sidecar, || None).meta, "{other}");
            assert_eq!(sidecar.meta.rating, 5, "{other}");
            assert_eq!(sidecar.meta.keywords, ["harbor"], "{other}");
            // A rating given here goes into it, and no long name is made.
            sidecar.meta.rating = 2;
            save(&raw, &sidecar.meta, None).unwrap();
            let now = std::fs::read_to_string(short_path(&raw)).unwrap();
            assert_eq!(meta_of(&now).rating, 2, "{other}");
            assert!(now.contains(r#"crs:Exposure2012="+0.50""#), "{other}");
            assert!(!long_path(&raw).exists(), "{other}");
            // A frame with no XMP yet makes the short one.
            std::fs::remove_file(short_path(&raw)).unwrap();
            assert_eq!(write_path(&raw, true), Some(short_path(&raw)), "{other}");
        }
    }

    /// A picture of the stem shares the short XMP whether greycard opens
    /// its kind or not: a raw the decoder does not take, a layered edit,
    /// newer still formats, and clips, as well as the frames it lists.
    #[test]
    fn a_picture_of_the_stem_shares_the_short_xmp_whether_greycard_opens_it_or_not() {
        let others = [
            "IMG_0001.3FR",
            "img_0001.psd",
            "IMG_0001.Heic",
            "IMG_0001.MPO",
            "IMG_0001.MOV",
            "img_0001.mpg",
            "IMG_0001.MKV",
            "IMG_0001.3gp",
            "IMG_0001.insv",
            "IMG_0001.jpg",
            "IMG_0001.TIF",
        ];
        for (i, other) in others.into_iter().enumerate() {
            let (_dir, raw) = raw_beside(&format!("picture-{i}"), &[other]);
            assert_eq!(path_of(&raw), None, "{other}");
            assert_eq!(write_path(&raw, true), Some(long_path(&raw)), "{other}");
            let mut sidecar = greycard_edit::Sidecar::default();
            assert!(!adopt(&raw, &mut sidecar, || None).moved(), "{other}");
            save(&raw, &full(), None).unwrap();
            assert_eq!(std::fs::read_to_string(short_path(&raw)).unwrap(), THEIRS);
        }
    }

    /// A kind in both lists, a frame's and [`OTHER_PICTURES`] (as `3fr`
    /// will be once the decoder takes it), is answered as either list
    /// alone answers it: every raw kind but the `.ORI` (which never owns
    /// the short names) and every picture kind beside a CR3 leaves the
    /// short XMP the CR3's no more than an other picture does.
    #[test]
    fn a_kind_in_both_lists_is_answered_as_one() {
        let frames = greycard_core::decode::RAW_EXTENSIONS
            .into_iter()
            .chain(greycard_core::picture::EXTENSIONS)
            .filter(|x| *x != "ori" && *x != "cr3");
        for (i, kind) in frames.chain(OTHER_PICTURES.iter().copied()).enumerate() {
            let other = format!("IMG_0001.{kind}");
            assert!(shares_short_xmp(Path::new(&other)), "{kind}");
            let (_dir, raw) = raw_beside(&format!("both-lists-{i}"), &[&other]);
            assert_eq!(path_of(&raw), None, "{kind}");
            assert_eq!(write_path(&raw, true), Some(long_path(&raw)), "{kind}");
        }
    }

    /// The reporter's first case, Write XMP sidecars off: `IMG.xmp`
    /// beside `IMG.on1`, never read by 0.13.0, and a `.gcd` with a rating
    /// given there and no mark. The XMP has never been taken, so its
    /// fields are laid over the `.gcd`'s, as any XMP first met is: its
    /// rating replaces the one given in 0.13.0, and its keyword arrives.
    #[test]
    fn a_short_xmp_0_13_0_skipped_is_laid_over_a_rating_given_there() {
        let (_dir, raw) = raw_beside("skipped-off", &["IMG_0001.on1"]);
        let mut sidecar = greycard_edit::Sidecar {
            meta: Meta {
                rating: 2,
                ..Meta::default()
            },
            ..Default::default()
        };
        assert!(adopt(&raw, &mut sidecar, || None).meta);
        assert_eq!(sidecar.meta.rating, 5);
        assert_eq!(sidecar.meta.keywords, ["harbor"]);
        assert_eq!(
            sidecar.xmp.as_ref().map(|m| m.file.as_str()),
            Some("IMG_0001.xmp")
        );
        // Rated again here, it stays: the XMP is marked now.
        sidecar.meta.rating = 2;
        assert!(!adopt(&raw, &mut sidecar, || None).moved());
    }

    /// The reporter's second case, Write XMP sidecars on: 0.13.0 wrote a
    /// marked `IMG.CR3.xmp` and left `IMG.xmp` stale. Both are now the
    /// frame's (what moves, deletes, and archive copies take), and the
    /// newer is the one read and the one written: the long one, so the
    /// short one never gets a rating given here, and its keyword is
    /// never read. Rated in the other program since, the short one is the
    /// newer, is taken, and is written from then on.
    #[test]
    fn a_long_xmp_0_13_0_wrote_beside_the_stale_short_one_is_the_newer_and_alone_read() {
        let (_dir, raw) = raw_beside("both-on", &["IMG_0001.on1"]);
        let (short, long) = (short_path(&raw), long_path(&raw));
        touch(&short, 1_000_000_000);
        let three = Meta {
            rating: 3,
            ..Meta::default()
        };
        std::fs::write(&long, fresh(&three, None)).unwrap();
        touch(&long, 1_500_000_000);
        let mut sidecar = greycard_edit::Sidecar {
            meta: three.clone(),
            xmp: Some(Adopted::of(&long, fresh(&three, None).as_bytes())),
            ..Default::default()
        };
        assert_eq!(paths_of(&raw), [long.clone(), short.clone()]);
        assert_eq!(path_of(&raw), Some(long.clone()));
        assert!(!adopt(&raw, &mut sidecar, || None).moved());
        assert!(
            sidecar.meta.keywords.is_empty(),
            "the short one is not read"
        );
        sidecar.meta.rating = 4;
        sidecar.xmp = save(&raw, &sidecar.meta, None).unwrap();
        assert_eq!(meta_of(&std::fs::read_to_string(&long).unwrap()).rating, 4);
        assert_eq!(
            std::fs::read_to_string(&short).unwrap(),
            THEIRS,
            "never written"
        );
        // Rated 1 in the other program: the short one is the newer.
        std::fs::write(
            &short,
            THEIRS.replace(r#"xmp:Rating="5""#, r#"xmp:Rating="1""#),
        )
        .unwrap();
        touch(&short, 3_000_000_000);
        assert!(adopt(&raw, &mut sidecar, || None).meta);
        assert_eq!(sidecar.meta.rating, 1);
        assert_eq!(sidecar.meta.keywords, ["harbor"]);
        assert_eq!(write_path(&raw, true), Some(short.clone()));
    }

    /// The second case brought together by hand: the long `IMG.CR3.xmp`
    /// removed. The short one is then the frame's only XMP, and unmarked
    /// (the mark names the long one), so the next read lays it over:
    /// its stale rating replaces the one given here, its keyword
    /// arrives, and from the next save on it is the one written, keeping
    /// the other program's develop. Nothing makes the long one again.
    #[test]
    fn removing_the_long_xmp_by_hand_hands_the_frame_to_the_short_one() {
        let (_dir, raw) = raw_beside("long-removed", &["IMG_0001.on1"]);
        let (short, long) = (short_path(&raw), long_path(&raw));
        touch(&short, 1_000_000_000);
        let three = Meta {
            rating: 3,
            ..Meta::default()
        };
        std::fs::write(&long, fresh(&three, None)).unwrap();
        let mut sidecar = greycard_edit::Sidecar {
            meta: three.clone(),
            xmp: Some(Adopted::of(&long, fresh(&three, None).as_bytes())),
            ..Default::default()
        };
        std::fs::remove_file(&long).unwrap();
        assert!(adopt(&raw, &mut sidecar, || None).meta);
        assert_eq!(sidecar.meta.rating, 5, "the stale rating, laid over");
        assert_eq!(sidecar.meta.keywords, ["harbor"]);
        sidecar.meta.rating = 3;
        sidecar.xmp = save(&raw, &sidecar.meta, None).unwrap();
        let now = std::fs::read_to_string(&short).unwrap();
        assert_eq!(meta_of(&now).rating, 3);
        assert!(now.contains("crs:Exposure2012"));
        assert!(!long.exists());
        assert!(!adopt(&raw, &mut sidecar, || None).moved());
    }

    /// A culling tool's packet: a rating, a label, and its bookkeeping.
    fn culled(extra: &str) -> String {
        format!(
            r#"<x:xmpmeta xmlns:x="adobe:ns:meta/" x:xmptk="a culling tool">
 <rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#">
  <rdf:Description rdf:about=""
    xmlns:xmp="http://ns.adobe.com/xap/1.0/"
    xmlns:xmpMM="http://ns.adobe.com/xap/1.0/mm/"
    xmlns:photomechanic="http://ns.camerabits.com/photomechanic/1.0/"
    xmlns:photoshop="http://ns.adobe.com/photoshop/1.0/"
    xmlns:crs="http://ns.adobe.com/camera-raw-settings/1.0/"
    xmlns:dc="http://purl.org/dc/elements/1.1/"
    xmlns:tiff="http://ns.adobe.com/tiff/1.0/"
    xmp:Rating="4"
    xmp:MetadataDate="2026-11-07T10:00:00"
    xmpMM:InstanceID="xmp.iid:0001"
    photomechanic:ColorClass="2"{extra}>
   <xmp:Label>Red</xmp:Label>
  </rdf:Description>
 </rdf:RDF>
</x:xmpmeta>"#
        )
    }

    /// A raw and its camera's JPEG, and a culling tool's `IMG.xmp`.
    fn culled_pair(name: &str, extra: &str) -> (greycard_core::testing::Scratch, PathBuf, PathBuf) {
        let dir = tempdir(name);
        let raw = dir.join("IMG_0001.CR3");
        std::fs::write(&raw, b"raw").unwrap();
        std::fs::write(dir.join("IMG_0001.jpg"), b"jpeg").unwrap();
        let bare = short_path(&raw);
        std::fs::write(&bare, culled(extra)).unwrap();
        (dir, raw, bare)
    }

    fn shared_of(frame: &Path) -> Option<PathBuf> {
        beside(frame).shared.map(|s| s.path)
    }

    /// The shared `IMG.xmp`'s rating and label are read as the raw's;
    /// nothing here writes into it, and it stays the pair's on a move.
    #[test]
    fn a_culling_tools_xmp_beside_a_raw_and_its_jpeg_is_the_raws_to_read() {
        let (dir, raw, bare) = culled_pair("culled", "");
        let jpeg = dir.join("IMG_0001.jpg");
        assert_eq!(shared_of(&raw), Some(bare.clone()));
        assert_eq!(path_of(&raw), None, "read, not owned");
        assert_eq!(paths_of(&raw), Vec::<PathBuf>::new());
        assert_eq!(shared_of(&jpeg), None, "the raw's, not the JPEG's");
        assert_eq!(path_of(&jpeg), None);

        let mut sidecar = greycard_edit::Sidecar::default();
        assert!(adopt(&raw, &mut sidecar, || None).meta);
        assert_eq!((sidecar.meta.rating, sidecar.meta.label), (4, Label::Red));
        assert!(!adopt(&raw, &mut sidecar, || None).moved(), "taken once");

        // A save goes to the long name and leaves the shared one be.
        assert_eq!(write_path(&raw, true), Some(long_path(&raw)));
        sidecar.meta.rating = 2;
        sidecar.xmp = save(&raw, &sidecar.meta, None).unwrap();
        assert_eq!(std::fs::read_to_string(&bare).unwrap(), culled(""));
        assert_eq!(
            meta_of(&std::fs::read_to_string(long_path(&raw)).unwrap()).rating,
            2
        );
        assert!(!adopt(&raw, &mut sidecar, || None).moved());

        // Rated again in the culling tool: taken.
        std::fs::write(&bare, culled("").replace(r#"Rating="4""#, r#"Rating="5""#)).unwrap();
        assert!(adopt(&raw, &mut sidecar, || None).meta);
        assert_eq!(sidecar.meta.rating, 5);
        // Rejected there: -1 is a reject here too.
        std::fs::write(&bare, culled("").replace(r#"Rating="4""#, r#"Rating="-1""#)).unwrap();
        adopt(&raw, &mut sidecar, || None);
        assert_eq!(sidecar.meta.flag, Flag::Reject);
        // And taken back there: the reject goes with it.
        std::fs::write(&bare, culled("").replace(r#"Rating="4""#, r#"Rating="3""#)).unwrap();
        adopt(&raw, &mut sidecar, || None);
        assert_eq!((sidecar.meta.rating, sidecar.meta.flag), (3, Flag::None));
        // A field the tool drops is cleared here: the label, then the
        // rating.
        std::fs::write(
            &bare,
            culled("")
                .replace(r#"Rating="4""#, r#"Rating="3""#)
                .replace("<xmp:Label>Red</xmp:Label>", ""),
        )
        .unwrap();
        assert!(adopt(&raw, &mut sidecar, || None).meta);
        assert_eq!((sidecar.meta.rating, sidecar.meta.label), (3, Label::None));
        std::fs::write(&bare, culled("").replace(r#"xmp:Rating="4""#, "")).unwrap();
        assert!(adopt(&raw, &mut sidecar, || None).meta);
        assert_eq!((sidecar.meta.rating, sidecar.meta.label), (0, Label::Red));

        // The tool's marker for the raw is a culling tool's; one for
        // the JPEG is not the raw's.
        std::fs::write(&bare, culled(r#" photoshop:SidecarForExtension="cr3""#)).unwrap();
        assert_eq!(shared_of(&raw), Some(bare.clone()));
        std::fs::write(&bare, culled(r#" photoshop:SidecarForExtension="JPG""#)).unwrap();
        assert_eq!(shared_of(&raw), None);
        // A JPEG of the stem in another case is the pair's all the same.
        std::fs::write(&bare, culled("")).unwrap();
        std::fs::rename(&jpeg, dir.join("img_0001.JPG")).unwrap();
        assert_eq!(shared_of(&raw), Some(bare.clone()));
        assert_eq!(write_path(&raw, true), Some(long_path(&raw)));
    }

    /// An export of ours named as the camera's JPEG beside its raw is
    /// no claim on the raw's `IMG.xmp`: it stays the raw's own, read and
    /// written as such, where the camera's JPEG makes it the pair's. The
    /// export itself owns nothing of the raw's stem.
    #[test]
    fn an_export_of_ours_beside_its_raw_leaves_the_short_xmp_the_raws() {
        use greycard_core::testing::{Scratch, exports};
        let dir = Scratch::new("xmp-export-stem");
        let raw = dir.join("IMG_0001.CR3");
        std::fs::write(&raw, b"raw").unwrap();
        let short = dir.join("IMG_0001.xmp");
        std::fs::write(&short, THEIRS).unwrap();
        let jpeg = dir.join("IMG_0001.jpg");
        exports::write_later(&jpeg, &exports::marked_jpeg("IMG_0001.CR3"));
        assert_eq!(path_of(&raw), Some(short.clone()));
        assert_eq!(write_path(&raw, true), Some(short.clone()));
        assert_eq!(paths_of(&raw), std::slice::from_ref(&short));
        assert_eq!(path_of(&jpeg), None, "the raw's, not the export's");
        // A TIFF export of ours, and a PNG, the same.
        std::fs::remove_file(&jpeg).unwrap();
        for (name, bytes) in [
            ("IMG_0001.tif", exports::marked_tiff("IMG_0001.CR3")),
            ("IMG_0001.png", exports::marked_png("IMG_0001.CR3")),
        ] {
            exports::write_later(&dir.join(name), &bytes);
            assert_eq!(path_of(&raw), Some(short.clone()), "{name}");
            std::fs::remove_file(dir.join(name)).unwrap();
        }
        // The camera's JPEG of the stem: the pair's, not the raw's alone.
        std::fs::write(&jpeg, exports::plain_jpeg()).unwrap();
        assert_eq!(path_of(&raw), None);
        assert_eq!(write_path(&raw, true), Some(long_path(&raw)));
    }

    /// The shared file's clock is never weighed against ours: a tie, a
    /// copy that resets times, or a file newer for a field of the
    /// tool's own, and a rating given here stands.
    #[test]
    fn a_rating_given_here_stands_until_the_culling_tool_changes_its_own() {
        let (_dir, raw, bare) = culled_pair("stands", "");
        let mut sidecar = greycard_edit::Sidecar::default();
        adopt(&raw, &mut sidecar, || None);
        sidecar.meta.rating = 1;
        sidecar.xmp = save(&raw, &sidecar.meta, None).unwrap();

        // Both files to the same second, and the shared one newer.
        touch(&bare, 1_000_000_000);
        touch(&long_path(&raw), 1_000_000_000);
        assert_eq!(path_of(&raw), Some(long_path(&raw)));
        assert!(!adopt(&raw, &mut sidecar, || None).moved());
        touch(&bare, 2_000_000_000);
        assert!(!adopt(&raw, &mut sidecar, || None).moved());
        assert_eq!(sidecar.meta.rating, 1);

        // Rewritten for Photo Mechanic's tag alone: the rating stands.
        std::fs::write(&bare, culled(r#" photomechanic:Tagged="True""#)).unwrap();
        assert!(!adopt(&raw, &mut sidecar, || None).moved());
        assert_eq!(sidecar.meta.rating, 1);
        // Rewritten for the label alone: the label is taken, the
        // rating stands.
        sidecar.meta.label = Label::None;
        std::fs::write(
            &bare,
            culled("").replace("<xmp:Label>Red</xmp:Label>", "<xmp:Label>Green</xmp:Label>"),
        )
        .unwrap();
        assert!(adopt(&raw, &mut sidecar, || None).meta);
        assert_eq!((sidecar.meta.rating, sidecar.meta.label), (1, Label::Green));

        // The mark rides in the `.gcd` and back.
        sidecar.save(&raw).unwrap();
        let mut back = greycard_edit::Sidecar::load_as_file(&raw)
            .unwrap()
            .expect("a sidecar");
        assert_eq!(back.xmp_shared, sidecar.xmp_shared);
        assert!(!adopt(&raw, &mut back, || None).moved());
    }

    /// A frame meeting the shared file with no mark (a `.gcd` from
    /// before it, or one an older build wrote over) keeps a rating
    /// given here and takes only what it has not got; so does a frame
    /// with our own XMP and no `.gcd`, on every read.
    #[test]
    fn a_shared_xmp_met_first_fills_only_what_the_frame_has_not_got() {
        let (_dir, raw, _bare) = culled_pair("first", "");
        let mut sidecar = greycard_edit::Sidecar::default();
        sidecar.meta.rating = 2;
        assert!(adopt(&raw, &mut sidecar, || None).meta);
        assert_eq!((sidecar.meta.rating, sidecar.meta.label), (2, Label::Red));
        assert!(sidecar.xmp_shared.is_some(), "marked, every field");
        assert!(!adopt(&raw, &mut sidecar, || None).moved());
        // A reject here is a rating given here.
        let mut rejected = greycard_edit::Sidecar::default();
        rejected.meta.flag = Flag::Reject;
        adopt(&raw, &mut rejected, || None);
        assert_eq!(
            (rejected.meta.rating, rejected.meta.flag),
            (0, Flag::Reject)
        );

        // Our own XMP and no `.gcd`: read afresh each time, and the
        // shared file never goes over it.
        let two = Meta {
            rating: 2,
            ..Meta::default()
        };
        save(&raw, &two, None).unwrap();
        for _ in 0..2 {
            let mut fresh = greycard_edit::Sidecar::default();
            adopt(&raw, &mut fresh, || None);
            assert_eq!((fresh.meta.rating, fresh.meta.label), (2, Label::Red));
        }
    }

    /// Anything past a rating and a label keeps the older rule: a
    /// shared `IMG.xmp` is nobody's to read or to write.
    #[test]
    fn a_shared_xmp_that_says_more_than_a_rating_is_nobodys() {
        let (dir, raw, bare) = culled_pair("shared", "");
        // What a culling tool may carry besides, and still be one.
        for extra in [
            r#" tiff:Orientation="6""#,
            r#" dc:format="image/x-canon-cr3""#,
            r#" xmp:CreateDate="2026-11-07T10:00:00""#,
        ] {
            std::fs::write(&bare, culled(extra)).unwrap();
            assert_eq!(shared_of(&raw), Some(bare.clone()), "{extra}");
        }
        for extra in [
            // A develop: Lightroom's, which its own take reads, or a
            // JPEG's from Camera Raw.
            r#" crs:Exposure2012="+0.50""#,
            // The JPEG's, said outright.
            r#" dc:format="image/jpeg""#,
            r#" dc:creator="someone""#,
            r#" photoshop:DateCreated="2026-11-07""#,
            r#" xmpMM:History="saved""#,
            r#" photomechanic:Something="new""#,
            r#" greycard:Flag="pick" xmlns:greycard="https://greycard.org/ns/1.0/""#,
        ] {
            let packet = culled(extra);
            std::fs::write(&bare, &packet).unwrap();
            assert_eq!(shared_of(&raw), None, "{extra}");
            let mut sidecar = greycard_edit::Sidecar::default();
            assert!(!adopt(&raw, &mut sidecar, || None).moved(), "{extra}");
            assert_eq!(write_path(&raw, true), Some(long_path(&raw)), "{extra}");
            save(&raw, &full(), None).unwrap();
            assert_eq!(std::fs::read_to_string(&bare).unwrap(), packet, "{extra}");
            std::fs::remove_file(long_path(&raw)).unwrap();
        }
        // Nothing to say but bookkeeping is not a culling.
        std::fs::write(
            &bare,
            culled("")
                .replace(r#"xmp:Rating="4""#, "")
                .replace("<xmp:Label>Red</xmp:Label>", ""),
        )
        .unwrap();
        assert_eq!(shared_of(&raw), None);
        // A packet that will not parse.
        std::fs::write(&bare, "<x:xmpmeta><half of a").unwrap();
        assert_eq!(shared_of(&raw), None);
        // Two raws of the stem: either could be the one rated.
        std::fs::write(&bare, culled("")).unwrap();
        std::fs::write(dir.join("IMG_0001.DNG"), b"raw").unwrap();
        assert_eq!(shared_of(&raw), None);
        // Nor any other picture of the stem; a file that is no picture
        // (a camera's `.THM`) is not one of the pair.
        std::fs::remove_file(dir.join("IMG_0001.DNG")).unwrap();
        std::fs::write(dir.join("IMG_0001.THM"), b"thumb").unwrap();
        assert_eq!(shared_of(&raw), Some(bare.clone()));
        std::fs::write(dir.join("IMG_0001.TIF"), b"tiff").unwrap();
        assert_eq!(shared_of(&raw), None);
    }

    #[test]
    fn an_xmp_is_taken_once_and_not_again_until_it_changes() {
        let dir = tempdir("mark");
        let frame = dir.join("IMG_0100.CR3");
        std::fs::write(&frame, b"raw").unwrap();
        let three = Meta {
            rating: 3,
            ..Meta::default()
        };
        std::fs::write(short_path(&frame), fresh(&three, None)).unwrap();

        // First look: the XMP is all there is, so it is taken.
        let mut sidecar = greycard_edit::Sidecar::default();
        assert!(adopt(&frame, &mut sidecar, || None).moved());
        assert_eq!(sidecar.meta, three);
        assert!(sidecar.xmp.is_some());
        // Looked at again, it has nothing new to say.
        assert!(!adopt(&frame, &mut sidecar, || None).moved());

        // The rating cleared here, and saved. The XMP is untouched
        // and still says three, but it is the same XMP that was
        // taken, so the three do not come back.
        sidecar.meta.set_rating(0);
        sidecar.save(&frame).unwrap();
        let mut reopened = greycard_edit::Sidecar::load_as_file(&frame)
            .unwrap()
            .unwrap();
        assert_eq!(reopened.meta.rating, 0);
        assert!(!adopt(&frame, &mut reopened, || None).moved());
        assert_eq!(reopened.meta.rating, 0, "the mark held");

        // Lightroom writes again: a different file, so it is taken.
        let five = Meta {
            rating: 5,
            ..Meta::default()
        };
        std::fs::write(short_path(&frame), fresh(&five, None)).unwrap();
        // Older than the `.gcd`, which is now beside the point.
        touch(&short_path(&frame), 1_000_000_000);
        touch(&greycard_edit::Sidecar::path_for(&frame), 2_000_000_000);
        assert!(adopt(&frame, &mut reopened, || None).moved());
        assert_eq!(reopened.meta.rating, 5);

        // The XMP taken away leaves the meta and clears the mark.
        std::fs::remove_file(short_path(&frame)).unwrap();
        assert!(!adopt(&frame, &mut reopened, || None).moved());
        assert_eq!(reopened.meta.rating, 5);
        assert!(reopened.xmp.is_none());
    }

    #[test]
    fn a_malformed_xmp_costs_the_xmp_and_never_the_sidecar() {
        let dir = tempdir("malformed");
        let frame = dir.join("IMG_0200.CR3");
        std::fs::write(&frame, b"raw").unwrap();
        std::fs::write(short_path(&frame), "<x:xmpmeta><half of a").unwrap();
        let mut sidecar = greycard_edit::Sidecar::default();
        sidecar.meta.set_rating(4);
        // Nothing is taken, and nothing is marked, so the complaint
        // comes back next time.
        assert!(!adopt(&frame, &mut sidecar, || None).moved());
        assert_eq!(sidecar.meta.rating, 4);
        assert!(sidecar.xmp.is_none());
        // And the save refuses rather than writing over what it
        // could not read.
        assert!(save(&frame, &sidecar.meta, None).is_err());
        assert_eq!(
            std::fs::read_to_string(short_path(&frame)).unwrap(),
            "<x:xmpmeta><half of a"
        );
    }

    #[test]
    fn a_save_that_would_change_nothing_does_not_touch_the_file() {
        let dir = tempdir("idle");
        let frame = dir.join("IMG_0300.CR3");
        std::fs::write(&frame, b"raw").unwrap();
        let meta = full();
        let first = save(&frame, &meta, None).unwrap().unwrap();
        let path = path_of(&frame).unwrap();
        touch(&path, 1_000_000_000);
        // The same meta again: the bytes would be the same, so the
        // file is left alone, mark and all.
        let again = save(&frame, &meta, None).unwrap().unwrap();
        assert_eq!(again, first);
        assert_eq!(modified(&path), Some(stamp(1_000_000_000)));
        // A real change does write.
        let mut moved = meta.clone();
        moved.set_rating(1);
        assert_ne!(save(&frame, &moved, None).unwrap().unwrap(), first);
        assert_ne!(modified(&path), Some(stamp(1_000_000_000)));
    }

    fn tempdir(name: &str) -> greycard_core::testing::Scratch {
        greycard_core::testing::Scratch::new(&format!("xmp-{name}"))
    }

    fn stamp(secs: u64) -> std::time::SystemTime {
        std::time::UNIX_EPOCH + std::time::Duration::from_secs(secs)
    }

    /// A file's modification time, set, so a test does not have to
    /// sleep through a filesystem's resolution.
    fn touch(path: &Path, secs: u64) {
        std::fs::File::options()
            .write(true)
            .open(path)
            .unwrap()
            .set_modified(stamp(secs))
            .unwrap();
    }

    /// The location's four round trip through a fresh packet and a
    /// rewrite, in IPTC's and Photoshop's places, escaped; a part taken
    /// off is taken out of the file.
    #[test]
    fn the_location_round_trips_where_other_tools_look_for_it() {
        use greycard_edit::meta::Text;
        let mut meta = full();
        meta.set_text(Text::Sublocation, "Bryggen & <quay>");
        meta.set_text(Text::City, "Bergen");
        meta.set_text(Text::State, "Vestland");
        meta.set_text(Text::Country, "Norge \"NO\" 日本");
        let xml = fresh(&meta, None);
        assert_eq!(meta_of(&xml), meta, "{xml}");
        assert!(
            xml.contains(
                "<Iptc4xmpCore:Location>Bryggen &amp; &lt;quay&gt;</Iptc4xmpCore:Location>"
            ),
            "{xml}"
        );
        assert!(
            xml.contains("<photoshop:City>Bergen</photoshop:City>"),
            "{xml}"
        );
        assert!(
            xml.contains("<photoshop:State>Vestland</photoshop:State>"),
            "{xml}"
        );
        assert!(
            xml.contains(&format!("xmlns:Iptc4xmpCore=\"{IPTC_CORE}\"")),
            "{xml}"
        );
        assert_eq!(write(&xml, &meta, None).unwrap(), xml, "unchanged");
        meta.set_text(Text::City, "");
        let written = write(&xml, &meta, None).unwrap();
        assert!(!written.contains("City"), "{written}");
        assert_eq!(meta_of(&written), meta);
    }

    /// A packet another tool wrote, its location in attributes and with
    /// its own prefixes, is read; and taken over a frame, the location
    /// fills only what it says.
    #[test]
    fn another_tools_location_is_read_and_taken_over_the_frame() {
        let xml = r#"<x:xmpmeta xmlns:x="adobe:ns:meta/"><rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#"><rdf:Description rdf:about="" xmlns:ps="http://ns.adobe.com/photoshop/1.0/" xmlns:Iptc4xmpCore="http://iptc.org/std/Iptc4xmpCore/1.0/xmlns/" ps:City=" Kyoto " ps:Country="Japan"><Iptc4xmpCore:Location>Gion</Iptc4xmpCore:Location></rdf:Description></rdf:RDF></x:xmpmeta>"#;
        let packet = read(xml).unwrap();
        let mine = Meta {
            state: "Kansai".into(),
            title: "Lanterns".into(),
            ..Meta::default()
        };
        let over = packet.over(&mine);
        assert_eq!(
            (
                over.sublocation.as_str(),
                over.city.as_str(),
                over.state.as_str(),
                over.country.as_str()
            ),
            ("Gion", "Kyoto", "Kansai", "Japan")
        );
        assert_eq!(over.title, "Lanterns");
        // Rewritten, the attributes keep their form.
        let written = write(xml, &over, None).unwrap();
        assert!(written.contains(r#"ps:City="Kyoto""#), "{written}");
        assert_eq!(read(&written).unwrap().over(&Meta::default()), over);
    }

    /// An XMP an older build took, under the mark it still has, whose
    /// location that build never read: the location reaches the frame
    /// all the same, into the parts it has never set, and the next
    /// write keeps it in the file. A part set here, then cleared, is
    /// not put back.
    #[test]
    fn a_location_under_an_old_mark_still_reaches_the_frame() {
        let dir = tempdir("place-mark");
        let frame = dir.join("IMG_0200.CR3");
        std::fs::write(&frame, b"raw").unwrap();
        let theirs = Meta {
            rating: 2,
            city: "Bergen".into(),
            country: "Norway".into(),
            ..Meta::default()
        };
        let text = fresh(&theirs, None);
        std::fs::write(short_path(&frame), &text).unwrap();
        // As the older build left it: the rating taken and marked, the
        // country cleared here once, the city never seen.
        let mut sidecar = greycard_edit::Sidecar {
            xmp: Some(Adopted {
                place: false,
                ..Adopted::of(&short_path(&frame), text.as_bytes())
            }),
            ..greycard_edit::Sidecar::default()
        };
        sidecar.meta.set_rating(2);
        sidecar.meta_at.country = greycard_edit::meta::Set {
            at: 5,
            rev: "aa".into(),
            was: String::new(),
        };
        assert!(adopt(&frame, &mut sidecar, || None).moved());
        assert_eq!(sidecar.meta.city, "Bergen");
        assert_eq!(sidecar.meta.country, "", "cleared here, not put back");
        assert!(!adopt(&frame, &mut sidecar, || None).moved(), "once");
        assert!(sidecar.xmp.as_ref().is_some_and(|m| m.place), "ours now");
        save(&frame, &sidecar.meta, None).unwrap();
        let back = read(&std::fs::read_to_string(short_path(&frame)).unwrap()).unwrap();
        assert_eq!(back.meta.city, "Bergen");
    }

    /// Another tool's XMP names a city and a title; taken on open, then
    /// both cleared here and the sidecar saved, with XMP writing off:
    /// the next open puts neither back. The mark this build took says it
    /// read the location, so there is nothing to catch up.
    #[test]
    fn a_location_cleared_here_stays_cleared_like_the_title() {
        use greycard_edit::meta::Text;
        let dir = tempdir("place-cleared");
        let frame = dir.join("IMG_0300.CR3");
        std::fs::write(&frame, b"raw").unwrap();
        let mut s = greycard_edit::Sidecar::default();
        s.meta.set_rating(1);
        s.save(&frame).unwrap();
        let theirs = Meta {
            rating: 1,
            title: "Their title".into(),
            city: "Bergen".into(),
            ..Meta::default()
        };
        std::fs::write(short_path(&frame), fresh(&theirs, None)).unwrap();
        let mut s = greycard_edit::Sidecar::load_as_file(&frame)
            .unwrap()
            .unwrap();
        assert!(adopt(&frame, &mut s, || None).moved());
        assert_eq!(
            (s.meta.city.as_str(), s.meta.title.as_str()),
            ("Bergen", "Their title")
        );
        s.meta.set_text(Text::City, "");
        s.meta.set_text(Text::Title, "");
        s.save(&frame).unwrap();
        for _ in 0..2 {
            let mut s = greycard_edit::Sidecar::load_as_file(&frame)
                .unwrap()
                .unwrap();
            assert!(!adopt(&frame, &mut s, || None).moved());
            assert_eq!((s.meta.city.as_str(), s.meta.title.as_str()), ("", ""));
            s.save(&frame).unwrap();
        }
    }

    /// The location's names only as whole local names: a packet that
    /// holds `Iptc4xmpCore:CiAdrCity` and `Iptc4xmpExt:LocationCreated`
    /// and none of the four is not parsed for them, and a frame under an
    /// earlier build's mark takes nothing from it.
    #[test]
    fn only_the_four_names_ask_for_a_parse() {
        let xml = r#"<x:xmpmeta xmlns:x="adobe:ns:meta/"><rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#"><rdf:Description rdf:about="" xmlns:Iptc4xmpCore="http://iptc.org/std/Iptc4xmpCore/1.0/xmlns/" xmlns:Iptc4xmpExt="http://iptc.org/std/Iptc4xmpExt/2008-02-29/"><Iptc4xmpCore:CreatorContactInfo Iptc4xmpCore:CiAdrCity="Bergen"/><Iptc4xmpExt:LocationCreated>Oslo</Iptc4xmpExt:LocationCreated></rdf:Description></rdf:RDF></x:xmpmeta>"#;
        let mut sidecar = greycard_edit::Sidecar::default();
        assert!(!place_caught_up(xml.as_bytes(), &mut sidecar));
        assert!(sidecar.meta.is_empty());
        let named = xml.replace(
            r#"<rdf:Description rdf:about="""#,
            r#"<rdf:Description rdf:about="" xmlns:photoshop="http://ns.adobe.com/photoshop/1.0/" photoshop:City="Bergen""#,
        );
        assert!(place_caught_up(named.as_bytes(), &mut sidecar));
        assert_eq!(sidecar.meta.city, "Bergen");
    }

    /// GeoSetter's sidecar of a raw: the position as attributes, beside
    /// a rating, in the packet's usual dress.
    const GEOTAGGED: &str = r#"<?xpacket begin="" id="W5M0MpCehiHzreSzNTczkc9d"?>
<x:xmpmeta xmlns:x="adobe:ns:meta/" x:xmptk="GeoSetter">
 <rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#">
  <rdf:Description rdf:about=""
    xmlns:xmp="http://ns.adobe.com/xap/1.0/"
    xmlns:exif="http://ns.adobe.com/exif/1.0/"
   xmp:Rating="2"
   exif:GPSLatitude="60,23.478N"
   exif:GPSLongitude="5,19,19.56E"
   exif:GPSAltitude="125/10"
   exif:GPSAltitudeRef="0"
   exif:GPSMapDatum="WGS-84"
   exif:GPSVersionID="2.2.0.0"/>
 </rdf:RDF>
</x:xmpmeta>
<?xpacket end="w"?>"#;

    /// The position read as attributes and as elements alike, and a
    /// packet with none or a bad one giving none, its other fields read
    /// all the same.
    #[test]
    fn a_position_reads_as_attributes_and_as_elements() {
        let near = |a: f64, b: f64| (a - b).abs() < 1e-7;
        let p = position(GEOTAGGED).expect("a position");
        assert!(near(p.latitude(), 60.0 + 23.478 / 60.0), "{p:?}");
        assert!(near(p.longitude(), 5.0 + 19.0 / 60.0 + 19.56 / 3600.0));
        assert_eq!(p.altitude(), Some(12.5));

        let elements = r#"<x:xmpmeta xmlns:x="adobe:ns:meta/"><rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#">
  <rdf:Description rdf:about="" xmlns:exif="http://ns.adobe.com/exif/1.0/">
   <exif:GPSLatitude>22,54.0S</exif:GPSLatitude>
   <exif:GPSLongitude>43,10,20W</exif:GPSLongitude>
   <exif:GPSAltitude>30/1</exif:GPSAltitude>
   <exif:GPSAltitudeRef>1</exif:GPSAltitudeRef>
  </rdf:Description></rdf:RDF></x:xmpmeta>"#;
        let p = position(elements).expect("a position");
        assert!(near(p.latitude(), -22.9));
        assert!(near(p.longitude(), -(43.0 + 10.0 / 60.0 + 20.0 / 3600.0)));
        assert_eq!(p.altitude(), Some(-30.0));

        // Silent, or another namespace's properties of the same names:
        // nothing.
        assert_eq!(position(&fresh(&full(), None)), None);
        let theirs = GEOTAGGED.replace(
            "xmlns:exif=\"http://ns.adobe.com/exif/1.0/\"",
            "xmlns:exif=\"http://example.com/not-exif/\"",
        );
        assert_eq!(position(&theirs), None);
        // A latitude alone, a value out of range, junk, or a packet
        // that does not parse: none, and the rating still read.
        for bad in [
            GEOTAGGED.replace("exif:GPSLongitude=\"5,19,19.56E\"", ""),
            GEOTAGGED.replace("60,23.478N", "95,0N"),
            GEOTAGGED.replace("5,19,19.56E", "5,19,19.56N"),
            GEOTAGGED.replace("60,23.478N", "60.39N"),
            GEOTAGGED.replace("60,23.478N", "<&>"),
            GEOTAGGED.replace("/>", ">"),
        ] {
            assert_eq!(position(&bad), None, "{bad}");
            if let Ok(packet) = read(&bad) {
                assert_eq!(packet.meta.rating, 2);
            }
        }
        // An absurd altitude is left off, the position kept.
        let p = position(&GEOTAGGED.replace("125/10", "9999999/1")).unwrap();
        assert_eq!(p.altitude(), None);
    }

    /// A star pressed here rewrites a geotagged sidecar with every GPS
    /// property as another tool wrote it, and the position reads back
    /// the same, from the file beside the frame.
    #[test]
    fn a_rewrite_keeps_a_geotaggers_position() {
        let dir = tempdir("geotagged");
        let frame = dir.join("IMG_0001.CR3");
        std::fs::write(&frame, b"raw").unwrap();
        std::fs::write(short_path(&frame), GEOTAGGED).unwrap();
        let before = position_beside(&frame).expect("a position beside");
        let mut meta = read(GEOTAGGED).unwrap().meta;
        meta.set_rating(5);
        save(&frame, &meta, None).unwrap();
        let written = std::fs::read_to_string(short_path(&frame)).unwrap();
        assert_eq!(read(&written).unwrap().meta.rating, 5, "{written}");
        for property in [
            "exif:GPSLatitude=\"60,23.478N\"",
            "exif:GPSLongitude=\"5,19,19.56E\"",
            "exif:GPSAltitude=\"125/10\"",
            "exif:GPSAltitudeRef=\"0\"",
            "exif:GPSMapDatum=\"WGS-84\"",
            "exif:GPSVersionID=\"2.2.0.0\"",
        ] {
            assert!(written.contains(property), "{property}: {written}");
        }
        assert_eq!(position_beside(&frame), Some(before));
        // No XMP, no position.
        let bare = dir.join("IMG_0002.CR3");
        std::fs::write(&bare, b"raw").unwrap();
        assert_eq!(position_beside(&bare), None);
    }

    /// A raw and its JPEG sharing one `IMG.xmp`: the raw takes the
    /// position from it, as it takes a rating; a raw beside another raw
    /// of its stem does not, and its own XMP's position comes first.
    #[test]
    fn a_raw_takes_the_position_of_the_xmp_it_shares_with_its_jpeg() {
        let dir = tempdir("geotagged-pair");
        let raw = dir.join("IMG_0001.CR3");
        std::fs::write(&raw, b"raw").unwrap();
        std::fs::write(dir.join("IMG_0001.JPG"), b"jpeg").unwrap();
        std::fs::write(short_path(&raw), GEOTAGGED).unwrap();
        assert_eq!(path_of(&raw), None, "the short name is not the raw's own");
        let shared = position_beside(&raw).expect("the shared file's position");
        assert_eq!(Some(shared), position(GEOTAGGED));

        // Its own XMP's position first.
        let own = GEOTAGGED.replace("60,23.478N", "10,0N");
        std::fs::write(long_path(&raw), &own).unwrap();
        assert_eq!(position_beside(&raw), position(&own));

        // Two raws of one stem share nothing.
        let other = dir.join("IMG_0002.CR3");
        std::fs::write(&other, b"raw").unwrap();
        std::fs::write(dir.join("IMG_0002.ORF"), b"raw").unwrap();
        std::fs::write(short_path(&other), GEOTAGGED).unwrap();
        assert_eq!(position_beside(&other), None);
    }

    // -- keyword paths ------------------------------------------------

    /// [`keywords_read`] as it was before the automaton: each flat word
    /// with a `|` against every run of every path.
    fn keywords_read_pairwise(said: &Said) -> Vec<String> {
        let flat: &[String] = said.flat.as_deref().unwrap_or_default();
        if said.flat.is_some() && flat.is_empty() {
            return Vec::new();
        }
        let legacy = said.greycard && said.lightroom.is_none() && said.digikam.is_none();
        let words: Vec<String> = flat
            .iter()
            .map(|w| {
                if legacy && legacy_path(w) {
                    keyword(w)
                } else {
                    literal(w)
                }
            })
            .filter(|w| !w.is_empty())
            .collect();
        let flat_keys = said.flat_keys();
        let mut out: Vec<String> = Vec::new();
        let mut seen = std::collections::HashSet::new();
        for path in said.paths() {
            let leaf = parts(&path).pop().unwrap_or_default();
            let stands = said.flat.is_none() || said.adobe || flat_keys.contains(&word_key(&leaf));
            if stands && seen.insert(path.to_lowercase()) {
                out.push(path);
            }
        }
        let path_keys: Vec<Vec<String>> = out
            .iter()
            .map(|p| parts(p).iter().map(|part| word_key(part)).collect())
            .collect();
        let part_keys: std::collections::HashSet<&String> = path_keys.iter().flatten().collect();
        let implied = |word: &[String]| {
            let word: Vec<String> = match word {
                [one] if part_keys.contains(&word_key(one)) => return true,
                [one] if one.contains('|') => one.split('|').map(word_key).collect(),
                _ => return false,
            };
            path_keys.iter().any(|path| {
                word.len() <= path.len()
                    && (0..=path.len() - word.len()).any(|at| path[at..].starts_with(&word))
            })
        };
        for word in words {
            if !implied(&parts(&word)) && !seen.contains(&word.to_lowercase()) {
                out.push(word);
            }
        }
        out
    }

    /// [`keyword_items`]' `dc:subject` as it was: each keyword against
    /// every held path.
    fn subject_pairwise(meta: &Meta, before: &Said) -> Vec<String> {
        let held = before.held();
        let shown: Vec<String> = meta
            .keywords
            .iter()
            .filter(|k| !held.iter().any(|h| same(h, k)))
            .cloned()
            .collect();
        flat_words(&shown)
    }

    /// [`theirs`] as it was: each entry against every keyword.
    fn theirs_pairwise(prop: Prop, meta: &Meta, before: &Said) -> Vec<String> {
        let (list, sep) = match prop {
            Prop::Hierarchical => (before.lightroom.as_ref(), '|'),
            Prop::TagsList => (before.digikam.as_ref(), '/'),
            _ => return Vec::new(),
        };
        let Some(list) = list else {
            return Vec::new();
        };
        let read = keywords_read_pairwise(before);
        let index = before.index();
        let written = subject_pairwise(meta, before);
        let left = |entry: &str| {
            let keyword = if sep == '|' {
                join_parts(lightroom_parts(entry, &index))
            } else {
                join_parts(entry.split('/'))
            };
            let leaf = parts(&keyword).pop().unwrap_or_default();
            !keyword.is_empty()
                && !read.iter().any(|k| same(k, &keyword))
                && !meta.keywords.iter().any(|k| same(k, &keyword))
                && !written.iter().any(|w| same(w, &leaf))
        };
        list.iter()
            .filter(|e| internal(e, sep) || left(e))
            .map(|e| e.trim().to_string())
            .collect()
    }

    /// A small deterministic generator, so the packets are the same on
    /// every run.
    struct Rng(u64);

    impl Rng {
        fn below(&mut self, n: usize) -> usize {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            (self.0 % n as u64) as usize
        }

        fn joined(&mut self, most: usize, seps: &[&str]) -> String {
            // Pieces whose case forms collide every way we know of, a
            // few that are another tool's own, padding, and nothing.
            const PIECES: &[&str] = &[
                "Sky",
                "sky",
                "SKY",
                "Straße",
                "STRASSE",
                "straße",
                "İzmir",
                "i̇zmir",
                "izmir",
                "ΟΔΟΣ",
                "οδος",
                "οδοσ",
                "AC\\/DC",
                "ac\\/dc",
                "a/b",
                " pad ",
                "Pad",
                "",
                " ",
                "Places",
                "places",
                "Gull",
                "darktable",
                "_Digikam_Internal_Tags_",
            ];
            let n = 1 + self.below(most);
            let sep = seps[self.below(seps.len())];
            (0..n)
                .map(|_| PIECES[self.below(PIECES.len())])
                .collect::<Vec<_>>()
                .join(sep)
        }

        fn list(&mut self, most: usize, levels: usize, seps: &[&str]) -> Option<Vec<String>> {
            if self.below(6) == 0 {
                return None;
            }
            let n = self.below(most);
            Some((0..n).map(|_| self.joined(levels, seps)).collect())
        }
    }

    /// The sets and the automaton read and keep exactly what the
    /// pairwise scans did, over packets whose words collide in case,
    /// in bars, and in slashes.
    #[test]
    fn keywords_read_and_kept_as_the_pairwise_scans_had_them() {
        let mut rng = Rng(0x2545_F491_4F6C_DD1D);
        let (mut implied, mut kept) = (0, 0);
        for round in 0..3000 {
            let mut said = Said {
                flat: rng.list(12, 3, &["|", " | ", "/"]),
                lightroom: rng.list(8, 5, &["|", " | "]),
                digikam: rng.list(4, 4, &["/"]),
                greycard: rng.below(2) == 0,
                adobe: rng.below(2) == 0,
            };
            // Runs of the paths' own pieces among the flat words, in
            // another case, so the bars' rule is met as often as not.
            let entries = said.lightroom.clone().unwrap_or_default();
            if let (Some(flat), false) = (said.flat.as_mut(), entries.is_empty()) {
                for _ in 0..rng.below(6) {
                    let pieces: Vec<&str> = entries[rng.below(entries.len())].split('|').collect();
                    let at = rng.below(pieces.len());
                    let to = at + 1 + rng.below(pieces.len() - at);
                    let run = pieces[at..to].join(["|", " | "][rng.below(2)]);
                    flat.push(if rng.below(2) == 0 {
                        run.to_uppercase()
                    } else {
                        run
                    });
                }
            }
            let read = keywords_read(&said);
            assert_eq!(
                read,
                keywords_read_pairwise(&said),
                "round {round}: {said:?}"
            );
            let flat = said
                .flat
                .iter()
                .flatten()
                .filter(|w| !w.trim().is_empty())
                .count();
            implied += flat.saturating_sub(read.len());
            let mut meta = Meta::default();
            let mut words = rng.list(6, 3, &["/", " / "]).unwrap_or_default();
            words.extend(read.iter().filter(|_| rng.below(2) == 0).cloned());
            meta.set_keywords(words);
            assert_eq!(
                keyword_items(Prop::Subject, &meta, Some(&said)),
                subject_pairwise(&meta, &said),
                "round {round}: {said:?} {meta:?}"
            );
            for prop in [Prop::Hierarchical, Prop::TagsList] {
                let ours = theirs(prop, &meta, Some(&said));
                kept += ours.len();
                assert_eq!(
                    ours,
                    theirs_pairwise(prop, &meta, &said),
                    "round {round} {prop:?}: {said:?} {meta:?}"
                );
            }
        }
        // The packets reach both branches often.
        assert!(
            implied > 1000 && kept > 1000,
            "{implied} implied, {kept} kept"
        );
    }

    /// Whether a word is a run of a path's parts, asked of the
    /// automaton and of every run: alphabets of one to four keys, the
    /// empty key among them, paths up to 120 parts, repeated paths,
    /// paths that are a prefix or a suffix of an earlier one, real runs
    /// changed in a key or carried on past a path's end, and words
    /// longer than any path.
    #[test]
    fn runs_held_exactly_the_runs_of_the_paths() {
        let mut rng = Rng(0x0123_4567_89AB_CDEF);
        let (mut asked, mut yes) = (0, 0);
        for round in 0..3000 {
            let keys = 1 + rng.below(4);
            let alphabet: Vec<String> = ["a", "", "b", "c"][..keys]
                .iter()
                .map(|k| k.to_string())
                .collect();
            let mut paths: Vec<Vec<String>> = Vec::new();
            for _ in 0..rng.below(12) {
                let path = match rng.below(5) {
                    0 if !paths.is_empty() => {
                        let earlier = paths[rng.below(paths.len())].clone();
                        let cut = rng.below(earlier.len() + 1);
                        if rng.below(2) == 0 {
                            earlier[..cut].to_vec()
                        } else {
                            earlier[cut..].to_vec()
                        }
                    }
                    1 if !paths.is_empty() => paths[rng.below(paths.len())].clone(),
                    _ => {
                        let len = rng.below(if round % 10 == 0 { 120 } else { 25 });
                        (0..len)
                            .map(|_| alphabet[rng.below(keys)].clone())
                            .collect()
                    }
                };
                paths.push(path);
            }
            let words: Vec<Vec<String>> = (0..40)
                .map(|_| {
                    let pick = rng.below(paths.len().max(1));
                    let real = paths
                        .get(pick)
                        .filter(|p| !p.is_empty())
                        .filter(|_| rng.below(2) == 0);
                    if let Some(path) = real {
                        let at = rng.below(path.len());
                        let to = (at + 1 + rng.below(path.len() - at)).min(path.len());
                        let mut word = path[at..to].to_vec();
                        if rng.below(3) == 0 {
                            let i = rng.below(word.len());
                            word[i] = alphabet[rng.below(keys)].clone();
                        }
                        if rng.below(5) == 0 {
                            word.push("zz".into());
                        }
                        word
                    } else {
                        let most = if rng.below(4) == 0 { 140 } else { 8 };
                        let len = 1 + rng.below(most);
                        (0..len)
                            .map(|_| alphabet[rng.below(keys)].clone())
                            .collect()
                    }
                })
                .collect();
            let asks: Vec<&[String]> = words.iter().map(Vec::as_slice).collect();
            let held = runs_held(&paths, &asks);
            for (word, held) in words.iter().zip(held) {
                let every = paths.iter().any(|path| {
                    word.len() <= path.len()
                        && (0..=path.len() - word.len()).any(|at| path[at..].starts_with(word))
                });
                asked += 1;
                yes += usize::from(every);
                assert_eq!(held, every, "{paths:?} {word:?}");
            }
        }
        // Both answers are met often.
        assert!(yes > asked / 5 && yes < asked * 4 / 5, "{yes} of {asked}");
    }

    /// The automaton is built only for a packet with a flat word that
    /// holds a `|` and is not a whole part of a path.
    #[test]
    fn runs_are_built_only_for_a_barred_word() {
        let built = || RUNS_BUILT.with(|n| n.get());
        let said = |flat: &[&str]| Said {
            flat: Some(keywords(flat)),
            lightroom: Some(keywords(&["Places|Skye|Sea", "Music|Rock|Pop"])),
            adobe: true,
            ..Said::default()
        };
        let before = built();
        keywords_read(&said(&["Places", "Skye", "Sea", "Gull", "AC/DC"]));
        keywords_read(&Said {
            flat: None,
            ..said(&[])
        });
        assert_eq!(built(), before);
        // A word with a bar asks, and is read as a run.
        assert_eq!(
            keywords_read(&said(&["Sea", "rock|POP", "Skye|Gull"])),
            ["Places/Skye/Sea", "Music/Rock/Pop", "Skye|Gull"]
        );
        assert_eq!(built(), before + 1);
    }

    /// The packet that took seconds: three thousand flat words with
    /// bars beside three hundred paths of three hundred parts, every
    /// word a long run of a path's, half of them but for a last part
    /// no path holds.
    #[test]
    fn a_packet_of_long_paths_and_barred_words_reads() {
        let paths: Vec<String> = (0..300)
            .map(|p| format!("{}|e{p}", vec!["k"; 299].join("|")))
            .collect();
        let flat: Vec<String> = (0..3000)
            .map(|w| {
                let run = vec!["K"; 2 + w % 20].join("|");
                if w % 2 == 0 {
                    format!("{run}|z{w}")
                } else {
                    run
                }
            })
            .collect();
        let said = Said {
            flat: Some(flat),
            lightroom: Some(paths),
            adobe: true,
            ..Said::default()
        };
        let read = keywords_read(&said);
        // Every path, and the flat words no path holds.
        assert_eq!(read.len(), 300 + 1500);
    }

    fn keywords(list: &[&str]) -> Vec<String> {
        list.iter().map(|w| w.to_string()).collect()
    }

    fn with_keywords(list: &[&str]) -> Meta {
        let mut meta = Meta::default();
        meta.set_keywords(keywords(list));
        meta
    }

    /// A packet around one description's children, the three
    /// namespaces bound.
    fn packet_of(children: &str) -> String {
        format!(
            r#"<x:xmpmeta xmlns:x="adobe:ns:meta/">
 <rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#">
  <rdf:Description rdf:about=""
    xmlns:dc="http://purl.org/dc/elements/1.1/"
    xmlns:lr="http://ns.adobe.com/lightroom/1.0/"
    xmlns:digiKam="http://www.digikam.org/ns/1.0/">
{children}
  </rdf:Description>
 </rdf:RDF>
</x:xmpmeta>
"#
        )
    }

    fn bag(prop: &str, list: &[&str]) -> String {
        let items: String = list
            .iter()
            .map(|i| format!("     <rdf:li>{i}</rdf:li>\n"))
            .collect();
        format!("   <{prop}>\n    <rdf:Bag>\n{items}    </rdf:Bag>\n   </{prop}>")
    }

    #[test]
    fn a_lightroom_packet_reads_its_paths_with_the_parents_implied() {
        // Lightroom with its parents included on export: every part in
        // `dc:subject`, the leaf paths beside it.
        let xml = packet_of(&format!(
            "{}\n{}",
            bag(
                "dc:subject",
                &["Places", "Scotland", "Skye", "Sea", "Animals", "Gull"]
            ),
            bag(
                "lr:hierarchicalSubject",
                &["Places|Scotland|Skye", "Animals|Gull"]
            ),
        ));
        // The paths first, then the flat word no path implies.
        assert_eq!(
            meta_of(&xml).keywords,
            ["Places/Scotland/Skye", "Animals/Gull", "Sea"]
        );
        // An ordinary adoption takes them as they are, paths and all.
        let over = read(&xml).unwrap().over(&Meta::default());
        assert_eq!(
            over.keywords,
            ["Places/Scotland/Skye", "Animals/Gull", "Sea"]
        );
    }

    #[test]
    fn a_darktable_packet_reads_its_paths() {
        // darktable: the flat words, and the paths with `|`, an
        // attached parent among them as an entry of its own.
        let xml = packet_of(&format!(
            "{}\n{}",
            bag("dc:subject", &["places", "skye", "film"]),
            bag("lr:hierarchicalSubject", &["places", "places|skye", "film"]),
        ));
        assert_eq!(meta_of(&xml).keywords, ["places", "places/skye", "film"]);
    }

    #[test]
    fn a_digikam_packet_reads_its_tags_list_and_has_it_rewritten() {
        let xml = packet_of(&format!(
            "{}\n{}",
            bag("dc:subject", &["Skye", "Sea"]),
            bag("digiKam:TagsList", &["Places/Scotland/Skye", "Sea"]),
        ));
        let mut meta = meta_of(&xml);
        assert_eq!(meta.keywords, ["Places/Scotland/Skye", "Sea"]);

        // Unchanged, not a byte moves.
        assert_eq!(write(&xml, &meta, None).unwrap(), xml);

        // A keyword added: digiKam's copy follows, so a stale one
        // cannot win in digiKam, and Lightroom's is added.
        meta.add_keyword("Places/Wales");
        let out = write(&xml, &meta, None).unwrap();
        assert_eq!(
            bag_of(&out, DIGIKAM, "TagsList"),
            ["Places/Scotland/Skye", "Sea", "Places/Wales"]
        );
        assert_eq!(
            bag_of(&out, LR, "hierarchicalSubject"),
            ["Places|Scotland|Skye", "Sea", "Places|Wales"]
        );
        assert_eq!(
            subjects(&out),
            ["Places", "Scotland", "Skye", "Sea", "Wales"]
        );
        assert_eq!(meta_of(&out).keywords, meta.keywords);
    }

    #[test]
    fn digikams_tags_list_is_never_added() {
        let meta = with_keywords(&["Places/Skye"]);
        let fresh = fresh(&meta, None);
        assert!(!fresh.contains("TagsList"), "{fresh}");
        let xml = packet_of(&bag("dc:subject", &["Sea"]));
        let out = write(&xml, &meta, None).unwrap();
        assert!(!out.contains("TagsList"), "{out}");
        assert_eq!(bag_of(&out, LR, "hierarchicalSubject"), ["Places|Skye"]);
    }

    #[test]
    fn the_paths_are_written_and_read_back_in_order() {
        for list in [
            &["Sea", "Places/Scotland/Skye"][..],
            &["Animals/Gull", "Sea", "Animals/Seal"],
            &["Places", "Places/Skye"],
            &["Places/Skye", "Skye"],
            &["A/X", "B/X"],
            &["Sea"],
        ] {
            let meta = with_keywords(list);
            let fresh = fresh(&meta, None);
            assert_eq!(meta_of(&fresh).keywords, list, "{fresh}");
            // Over a file that had other keywords, through the splice.
            let xml = packet_of(&bag("dc:subject", &["Old"]));
            let out = write(&xml, &meta, None).unwrap();
            assert_eq!(meta_of(&out).keywords, list, "{out}");
            // And saved again unchanged, byte for byte.
            assert_eq!(write(&out, &meta, None).unwrap(), out);
            assert_eq!(write(&fresh, &meta, None).unwrap(), fresh);
        }
    }

    #[test]
    fn the_flat_words_and_the_paths_are_what_other_tools_expect() {
        let meta = with_keywords(&["Places/Scotland/Skye", "Sea", "places/Wales"]);
        let xml = fresh(&meta, None);
        assert_eq!(
            subjects(&xml),
            ["Places", "Scotland", "Skye", "Sea", "Wales"]
        );
        // Every keyword, once one has a parent, so the list reads back
        // whole and in order.
        assert_eq!(
            bag_of(&xml, LR, "hierarchicalSubject"),
            ["Places|Scotland|Skye", "Sea", "places|Wales"]
        );
        assert!(xml.contains(&format!(r#"xmlns:lr="{LR}""#)), "{xml}");
    }

    #[test]
    fn a_keyword_with_no_parent_is_written_as_before() {
        let meta = with_keywords(&["Sea", "Rocks"]);
        let xml = fresh(&meta, None);
        assert_eq!(subjects(&xml), ["Sea", "Rocks"]);
        assert!(!xml.contains("hierarchicalSubject"), "{xml}");
        assert!(!xml.contains("xmlns:lr"), "{xml}");
        assert_eq!(meta_of(&xml).keywords, ["Sea", "Rocks"]);
    }

    #[test]
    fn a_file_from_the_old_writer_still_reads_as_the_path() {
        // Before the paths were written: the slash path as one flat
        // word, and no `lr:hierarchicalSubject`, in a packet ours.
        let xml = packet_of(&bag("dc:subject", &["Sea", "Places/Scotland/Skye"]))
            .replace("<x:xmpmeta ", r#"<x:xmpmeta x:xmptk="greycard" "#);
        let meta = meta_of(&xml);
        assert_eq!(meta.keywords, ["Sea", "Places/Scotland/Skye"]);
        // Saved unchanged, it is left alone.
        assert_eq!(write(&xml, &meta, None).unwrap(), xml);
        // Saved changed, it is written the new way.
        let mut meta = meta;
        meta.add_keyword("Tide");
        let out = write(&xml, &meta, None).unwrap();
        assert_eq!(
            subjects(&out),
            ["Sea", "Places", "Scotland", "Skye", "Tide"]
        );
        assert_eq!(
            bag_of(&out, LR, "hierarchicalSubject"),
            ["Sea", "Places|Scotland|Skye", "Tide"]
        );
        assert_eq!(meta_of(&out).keywords, meta.keywords);
    }

    #[test]
    fn paths_and_flat_words_meet_whatever_their_case() {
        let xml = packet_of(&format!(
            "{}\n{}",
            bag("dc:subject", &["places", "SKYE", "sea"]),
            bag("lr:hierarchicalSubject", &["Places|Skye", "PLACES|skye"]),
        ));
        assert_eq!(meta_of(&xml).keywords, ["Places/Skye", "sea"]);
    }

    /// Lightroom's `Music|AC/DC` is two levels, the leaf `AC/DC`, and is
    /// written back exactly as it was.
    #[test]
    fn a_slash_inside_a_lightroom_part_stays_in_the_part() {
        let xml = packet_of(&format!(
            "{}\n{}",
            bag("dc:subject", &["Music", "AC/DC"]),
            bag("lr:hierarchicalSubject", &["Music|AC/DC"]),
        ));
        let mut meta = meta_of(&xml);
        assert_eq!(meta.keywords, [r"Music/AC\/DC"]);
        assert_eq!(parts(&meta.keywords[0]), ["Music", "AC/DC"]);
        meta.set_rating(2);
        let out = write(&xml, &meta, None).unwrap();
        assert_eq!(bag_of(&out, LR, "hierarchicalSubject"), ["Music|AC/DC"]);
        assert_eq!(subjects(&out), ["Music", "AC/DC"]);
        assert_eq!(meta_of(&out).keywords, meta.keywords);
        // Written fresh from the meta, the same two properties.
        let fresh = fresh(&meta, None);
        assert_eq!(bag_of(&fresh, LR, "hierarchicalSubject"), ["Music|AC/DC"]);
        assert_eq!(subjects(&fresh), ["Music", "AC/DC"]);
    }

    /// A word of `dc:subject` is one keyword however many slashes it
    /// holds, in another tool's packet: a URL stays as it was typed
    /// there, and `AC/DC` stays one word through a keyword given here.
    #[test]
    fn a_flat_word_with_a_slash_is_one_keyword() {
        let url = "https://example.com/a/b";
        let xml = packet_of(&bag("dc:subject", &[url, "f/2.8"]));
        let meta = meta_of(&xml);
        assert_eq!(
            meta.keywords
                .iter()
                .map(|k| greycard_edit::meta::shown(k))
                .collect::<Vec<_>>(),
            [url, "f/2.8"]
        );
        assert!(
            meta.keywords.iter().all(|k| parts(k).len() == 1),
            "{:?}",
            meta.keywords
        );
        assert_eq!(write(&xml, &meta, None).unwrap(), xml, "untouched");
        let xml = packet_of(&bag("dc:subject", &["AC/DC", "Sea"]));
        let mut meta = meta_of(&xml);
        assert!(meta.add_keyword("Tide"));
        assert_eq!(meta.keywords, [r"AC\/DC", "Sea", "Tide"]);
        let out = write(&xml, &meta, None).unwrap();
        assert_eq!(subjects(&out), ["AC/DC", "Sea", "Tide"]);
        assert_eq!(
            bag_of(&out, LR, "hierarchicalSubject"),
            ["AC/DC", "Sea", "Tide"]
        );
        assert_eq!(meta_of(&out).keywords, meta.keywords);
        // Ours made fresh reads the same: the paths beside it say the
        // word is no path.
        let fresh = fresh(&meta, None);
        assert_eq!(meta_of(&fresh).keywords, meta.keywords, "{fresh}");
    }

    #[test]
    fn the_paths_alone_are_the_keywords() {
        // No `dc:subject` at all: the paths still say the keywords.
        let xml = packet_of(&bag("lr:hierarchicalSubject", &["Places|Skye"]));
        let packet = read(&xml).unwrap();
        assert_eq!(packet.meta.keywords, ["Places/Skye"]);
        assert_eq!(
            packet.over(&with_keywords(&["Old"])).keywords,
            ["Places/Skye"]
        );
    }

    #[test]
    fn paths_in_another_description_are_kept_with_the_rest() {
        // The flat words in one description and Lightroom's paths in
        // another: a save that changes no keyword touches neither.
        let xml = r#"<x:xmpmeta xmlns:x="adobe:ns:meta/">
 <rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#">
  <rdf:Description rdf:about="" xmlns:xmp="http://ns.adobe.com/xap/1.0/"
    xmlns:dc="http://purl.org/dc/elements/1.1/" xmp:Rating="1">
   <dc:subject><rdf:Bag><rdf:li>Skye</rdf:li></rdf:Bag></dc:subject>
  </rdf:Description>
  <rdf:Description rdf:about="" xmlns:lr="http://ns.adobe.com/lightroom/1.0/">
   <lr:hierarchicalSubject><rdf:Bag><rdf:li>Places|Skye</rdf:li></rdf:Bag></lr:hierarchicalSubject>
  </rdf:Description>
 </rdf:RDF>
</x:xmpmeta>"#;
        let mut meta = meta_of(xml);
        assert_eq!(meta.keywords, ["Places/Skye"]);
        meta.set_rating(3);
        let out = write(xml, &meta, None).unwrap();
        assert_eq!(out, xml.replace(r#"xmp:Rating="1""#, r#"xmp:Rating="3""#));
    }

    /// The fuzz target's round trip over keywords made to trip it: what
    /// a packet reads as, written fresh or back into the packet, reads
    /// back the same, in order.
    #[test]
    fn odd_keywords_read_back_as_they_were_read() {
        for words in [
            &["A|B", "X/Y"][..],
            &["A/b", "b/A"],
            &["x", "x/", "a/b"],
            &["a", "A/b"],
            &["b", "A/b"],
            &["X/A|B"],
            &["Sea", " Places / Skye ", "Places//Wales"],
            &["{&#13;/", "{&#13;x", "a/b"],
        ] {
            let xml = packet_of(&bag("dc:subject", words));
            let meta = read(&xml).unwrap().over(&Meta::default());
            let fresh = fresh(&meta, None);
            assert_eq!(meta_of(&fresh), meta, "{words:?}\n{fresh}");
            let written = write(&xml, &meta, None).unwrap();
            assert_eq!(meta_of(&written), meta, "{words:?}\n{written}");
        }
    }

    /// The exact case a build before the paths left: it adopted
    /// Lightroom's sidecar reading `dc:subject` alone, so the frame
    /// holds the leaf, `Skye`. A star pressed on it moves the rating
    /// and nothing else; the path stays in the file.
    #[test]
    fn a_frame_adopted_before_the_paths_keeps_them_through_a_save() {
        let xml = lightroom();
        let mut meta = meta_of(&xml);
        meta.set_keywords(vec!["Skye".into()]);
        meta.set_rating(5);
        let old = Adopted {
            paths: false,
            ..Adopted::of(Path::new("IMG.xmp"), xml.as_bytes())
        };
        let out = write_had(&xml, &meta, None, || None, Some(&old)).unwrap();
        assert_eq!(out, xml.replace(r#"xmp:Rating="2""#, r#"xmp:Rating="5""#));
    }

    /// The same list typed under this build's mark is the user's: the
    /// path taken off and the plain word given are written, and read
    /// back as given, so the next adoption does not undo them.
    #[test]
    fn the_flat_words_typed_under_this_builds_mark_are_written() {
        let xml = lightroom();
        let mut meta = meta_of(&xml);
        assert_eq!(meta.keywords, ["Places/Scotland/Skye"]);
        meta.set_keywords(vec!["Skye".into()]);
        let ours = Adopted::of(Path::new("IMG.xmp"), xml.as_bytes());
        for had in [Some(&ours), None] {
            let out = write_had(&xml, &meta, None, || None, had).unwrap();
            assert_eq!(meta_of(&out).keywords, ["Skye"], "{had:?}\n{out}");
            assert!(!out.contains("hierarchicalSubject"), "{out}");
        }
    }

    /// darktable's sidecar of a frame nobody tagged holds its own tags
    /// alone: no keywords said, so the frame's stand.
    #[test]
    fn other_tools_own_tags_alone_say_nothing_of_the_keywords() {
        for list in [
            &["darktable|format|cr3", "darktable|changed"][..],
            &["_Digikam_Internal_Tags_|Color Label Red"],
        ] {
            let xml = packet_of(&bag("lr:hierarchicalSubject", list));
            let packet = read(&xml).unwrap();
            assert!(!packet.says_anything(), "{list:?}");
            let mine = with_keywords(&["Sea", "Places/Skye"]);
            assert_eq!(packet.over(&mine).keywords, ["Sea", "Places/Skye"]);
        }
    }

    /// Beside a `dc:subject` with words, a path stands only when its
    /// leaf is one of them: a stale copy of the paths does not bring a
    /// keyword back. With no `dc:subject`, the paths stand.
    #[test]
    fn a_path_whose_leaf_left_the_flat_list_is_gone() {
        let xml = packet_of(&format!(
            "{}\n{}",
            bag("dc:subject", &["Places", "Skye", "AC/DC"]),
            bag(
                "lr:hierarchicalSubject",
                &["Places|Skye", "Places|Mull", "Music|AC/DC"],
            ),
        ));
        assert_eq!(meta_of(&xml).keywords, ["Places/Skye", r"Music/AC\/DC"]);
        let xml = packet_of(&bag(
            "lr:hierarchicalSubject",
            &["Places|Skye", "Places|Mull"],
        ));
        assert_eq!(meta_of(&xml).keywords, ["Places/Skye", "Places/Mull"]);
    }

    /// The same frame opened by this build: its keywords are taken again,
    /// once, with their paths, while they are still what the earlier
    /// build read; a keyword given here since keeps them as they are.
    #[test]
    fn keywords_under_an_old_mark_are_taken_again_with_their_paths() {
        let dir = tempdir("paths-mark");
        for (i, (had, want)) in [
            (&["Skye"][..], &["Places/Scotland/Skye"][..]),
            (&["Skye", "Tide"], &["Skye", "Tide"]),
        ]
        .into_iter()
        .enumerate()
        {
            let frame = dir.join(format!("IMG_030{i}.CR3"));
            std::fs::write(&frame, b"raw").unwrap();
            let text = lightroom();
            std::fs::write(short_path(&frame), &text).unwrap();
            let mut sidecar = greycard_edit::Sidecar {
                xmp: Some(Adopted {
                    paths: false,
                    ..Adopted::of(&short_path(&frame), text.as_bytes())
                }),
                ..greycard_edit::Sidecar::default()
            };
            sidecar.meta.set_keywords(keywords(had));
            let took = adopt(&frame, &mut sidecar, || None);
            assert_eq!(sidecar.meta.keywords, want, "{had:?}");
            assert_eq!(took.moved(), had != want, "{had:?}");
            assert!(sidecar.xmp.as_ref().is_some_and(|m| m.paths), "ours now");
            assert!(!adopt(&frame, &mut sidecar, || None).moved(), "once");
        }
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// Keywords as typed, spelled any way, written and read back: the
    /// meta's one form both times, the list the same.
    #[test]
    fn typed_keywords_survive_a_write_and_a_read() {
        for raw in [
            &["A|B", "Sea"][..],
            &["Places//Skye", "Places / Skye", "Places/Skye/"],
            &["Places/Skye", "places / skye", "Mull"],
            &[r"Music/AC\/DC", r"back\\slash", "Sea"],
            &["|", " / ", "Gull"],
        ] {
            let mut meta = Meta::default();
            for word in raw {
                meta.add_keyword(word);
            }
            for k in &meta.keywords {
                assert!(!k.contains("//"), "{raw:?}: {k:?}");
                assert_eq!(k.trim(), k, "{raw:?}");
            }
            let fresh = fresh(&meta, None);
            assert_eq!(meta_of(&fresh).keywords, meta.keywords, "{raw:?}\n{fresh}");
            let xml = packet_of(&bag("dc:subject", &["Old"]));
            let out = write(&xml, &meta, None).unwrap();
            assert_eq!(meta_of(&out).keywords, meta.keywords, "{raw:?}\n{out}");
        }
    }

    /// A `|` typed within a part of a path is written as it is, and
    /// read back whole by matching Lightroom's entry against the flat
    /// words. The one limit: when the pieces on either side of the `|`
    /// are keywords of their own as well, the entry reads split there.
    #[test]
    fn a_bar_within_a_part_of_a_path_comes_back_whole() {
        for typed in [
            &["Music/A|B"][..],
            &[" Sea ", "/Places|Scotland/ Skye", "sea", "Rocks"],
            &["A|B", "X/Y"],
            &["Music/A|B", "Sea/A|B|C"],
        ] {
            let mut meta = Meta::default();
            for word in typed {
                meta.add_keyword(word);
            }
            let fresh = fresh(&meta, None);
            assert_eq!(
                meta_of(&fresh).keywords,
                meta.keywords,
                "{typed:?}\n{fresh}"
            );
            let xml = packet_of(&bag("dc:subject", &["Old"]));
            let out = write(&xml, &meta, None).unwrap();
            assert_eq!(meta_of(&out).keywords, meta.keywords, "{typed:?}\n{out}");
        }
        let mut meta = Meta::default();
        meta.add_keyword("Music/A|B");
        let fresh_one = fresh(&meta, None);
        assert_eq!(bag_of(&fresh_one, LR, "hierarchicalSubject"), ["Music|A|B"]);
        assert_eq!(subjects(&fresh_one), ["Music", "A|B"]);
        // The limit.
        meta.add_keyword("A");
        meta.add_keyword("B");
        assert_eq!(
            meta_of(&fresh(&meta, None)).keywords,
            ["Music/A/B", "A", "B"]
        );
    }

    /// A part with many `|` of its own, or spaces around one, reads
    /// back whole as `A|B` does. The weekly fuzz run found 80 pieces
    /// split at every `|`, which moved the keyword to the end of the
    /// list; under a parent, that and `A | B` lost the parent.
    #[test]
    fn a_long_or_spaced_bar_within_a_part_comes_back_whole() {
        let long = (0..40)
            .map(|i| format!("p{i}"))
            .collect::<Vec<_>>()
            .join("|");
        for typed in [
            vec!["Places/Skye".to_string(), long.clone(), "Sea".to_string()],
            vec![format!("Music/{long}")],
            vec!["Music/A | B".to_string()],
            vec!["Music/A| B|".to_string(), "Sea".to_string()],
        ] {
            let mut meta = Meta::default();
            for word in &typed {
                meta.add_keyword(word);
            }
            let fresh = fresh(&meta, None);
            assert_eq!(meta_of(&fresh).keywords, meta.keywords, "{fresh}");
            let xml = packet_of(&bag("dc:subject", &["Old"]));
            let out = write(&xml, &meta, None).unwrap();
            assert_eq!(meta_of(&out).keywords, meta.keywords, "{out}");
        }
    }

    /// The flat word `A | B` is the part `A|B` of Lightroom's
    /// `Music|A|B` for every step of the read: the entry's cut, the leaf
    /// that lets the path stand, and the flat word the path implies.
    #[test]
    fn spaces_around_a_bar_match_in_every_step_of_the_read() {
        for (flat, entry, read) in [
            (["Music", "A | B"], "Music|A|B", "Music/A|B"),
            (["Music", "A|B"], "Music|A | B", "Music/A | B"),
            (["music", "a  |b"], "Music| A|B ", "Music/A|B"),
        ] {
            let body = format!(
                "{}\n{}",
                bag("dc:subject", &flat),
                bag("lr:hierarchicalSubject", &[entry]),
            );
            assert_eq!(meta_of(&packet_of(&body)).keywords, [read], "{body}");
        }
    }

    /// An entry is cut in trie steps of the packet's flat words, a few
    /// per piece, however long the pieces or the words: the shape that
    /// took seconds a read when every run was joined and hashed (1000
    /// pieces of 100 bytes beside words of up to 180 pieces) takes a
    /// step or two a piece. And a packet built to take the most steps
    /// (every run a word but the last piece) is bounded by its size,
    /// past which its entries are split at every `|`.
    #[test]
    fn an_entry_is_cut_in_steps_in_proportion_to_the_packet() {
        let piece = "a".repeat(100);
        let mut flat = vec![piece.clone()];
        flat.extend((2..=180).map(|len| vec!["x"; len].join("|")));
        let entry = vec![piece.as_str(); 1000].join("|") + "|zz";
        let tie: Vec<String> = ["A", "C", "A|B", "B|C"].map(String::from).into();
        let tied = lightroom_parts("A|B|C", &FlatIndex::new(&tie, []));
        assert_eq!(tied, ["A|B", "C"]);
        let index = FlatIndex::new(&flat, [&entry]);
        let parts = lightroom_parts(&entry, &index);
        assert_eq!(parts.len(), 1001);
        assert!(parts[..1000].iter().all(|p| *p == piece) && parts[1000] == "zz");
        assert!(
            index.steps.taken.get() <= 2 * 1001,
            "{}",
            index.steps.taken.get()
        );

        // Every run of `a` a word, up to 2000 pieces, and an entry of
        // 4000 `a` that no cut reads whole: each start walks far.
        let flat: Vec<String> = (1..=2000).map(|len| vec!["a"; len].join("|")).collect();
        let entries: Vec<String> = (0..20).map(|_| vec!["a"; 4000].join("|") + "|zz").collect();
        let index = FlatIndex::new(&flat, &entries);
        let bytes = flat.iter().chain(&entries).map(String::len).sum::<usize>();
        for entry in &entries {
            assert_eq!(lightroom_parts(entry, &index).len(), 4001);
        }
        assert!(index.steps.taken.get() <= 4 * bytes + (1 << 16));

        // Through the whole read, many such entries in one packet.
        let flat: Vec<String> = (1..=180)
            .map(|len| match len {
                1 => piece.clone(),
                _ => vec!["x"; len].join("|"),
            })
            .collect();
        let flat: Vec<&str> = flat.iter().map(String::as_str).collect();
        let entry = vec![piece.as_str(); 1000].join("|") + "|zz";
        let body = format!(
            "{}\n{}",
            bag("dc:subject", &flat),
            bag("lr:hierarchicalSubject", &[entry.as_str(); 10]),
        );
        // The steps above bound the cost; no clock here, for a slow
        // runner's sake.
        let meta = meta_of(&packet_of(&body));
        assert!(meta.keywords.len() >= 180);
    }

    /// Lightroom leaves a keyword whose Include on Export is off out of
    /// `dc:subject` and keeps its path. Read from a file Adobe's
    /// toolkit wrote last, it is a keyword, and a keyword given here
    /// leaves it in the paths and out of the flat list. In a file any
    /// other tool wrote last, the missing leaf is a keyword taken out
    /// there, and the stale path does not bring it back.
    #[test]
    fn a_keyword_lightroom_does_not_export_is_kept() {
        let body = format!(
            "{}\n{}",
            bag("dc:subject", &["Sea"]),
            bag("lr:hierarchicalSubject", &["People|Ana", "Sea"]),
        );
        let adobe = packet_of(&body).replace(
            "<x:xmpmeta ",
            r#"<x:xmpmeta x:xmptk="Adobe XMP Core 7.0-c000 1.000000" "#,
        );
        let mut meta = meta_of(&adobe);
        assert_eq!(meta.keywords, ["People/Ana", "Sea"]);
        meta.set_rating(2);
        let starred = write(&adobe, &meta, None).unwrap();
        assert_eq!(subjects(&starred), ["Sea"], "untouched");
        assert!(meta.add_keyword("Tide"));
        let out = write(&adobe, &meta, None).unwrap();
        assert_eq!(
            bag_of(&out, LR, "hierarchicalSubject"),
            ["People|Ana", "Sea", "Tide"]
        );
        assert_eq!(subjects(&out), ["Sea", "Tide"]);
        assert_eq!(meta_of(&out).keywords, meta.keywords);
        // Taken off here, it leaves the paths, and with no path left
        // the property goes.
        assert!(meta.remove_keyword("People/Ana"));
        let out = write(&out, &meta, None).unwrap();
        assert!(!out.contains("hierarchicalSubject"), "{out}");
        assert_eq!(subjects(&out), ["Sea", "Tide"]);
        // Another tool's last write: the flat list wins.
        let other = packet_of(&body).replace(
            "<x:xmpmeta ",
            r#"<x:xmpmeta x:xmptk="Image::ExifTool 13.00" "#,
        );
        assert_eq!(meta_of(&other).keywords, ["Sea"]);
        assert_eq!(meta_of(&packet_of(&body)).keywords, ["Sea"], "no toolkit");
    }

    /// A path another tool's last write left beside a flat list without
    /// its leaf is no keyword here, and it stays in the file: Lightroom
    /// may still hold it as one it does not export. What we read as a
    /// keyword and the user takes off leaves the file; a carried path
    /// whose leaf our write puts in the flat list goes, or it would read
    /// back as a keyword.
    #[test]
    fn a_path_the_read_left_out_stays_in_the_file() {
        let exiftool = |body: String| {
            packet_of(&body).replace(
                "<x:xmpmeta ",
                r#"<x:xmpmeta x:xmptk="Image::ExifTool 13.00" "#,
            )
        };
        let xml = exiftool(format!(
            "{}\n{}",
            bag("dc:subject", &["Sea"]),
            bag("lr:hierarchicalSubject", &["People|Ana", "Sea"]),
        ));
        let mut meta = meta_of(&xml);
        assert_eq!(meta.keywords, ["Sea"]);
        assert!(meta.add_keyword("Tide"));
        let out = write(&xml, &meta, None).unwrap();
        assert_eq!(bag_of(&out, LR, "hierarchicalSubject"), ["People|Ana"]);
        assert_eq!(subjects(&out), ["Sea", "Tide"]);
        assert_eq!(meta_of(&out).keywords, meta.keywords, "not read back");
        // The leaf given as a word of its own: the word is the user's.
        let mut meta = meta_of(&xml);
        assert!(meta.add_keyword("Ana"));
        let out = write(&xml, &meta, None).unwrap();
        assert!(!out.contains("People|Ana"), "{out}");
        assert_eq!(meta_of(&out).keywords, ["Sea", "Ana"]);
        // A path read as a keyword and taken off goes; the one the read
        // left out stays.
        let xml = exiftool(format!(
            "{}\n{}",
            bag("dc:subject", &["Places", "Skye", "Sea"]),
            bag(
                "lr:hierarchicalSubject",
                &["Places|Skye", "People|Ana", "Sea"]
            ),
        ));
        let mut meta = meta_of(&xml);
        assert_eq!(meta.keywords, ["Places/Skye", "Sea"]);
        assert!(meta.remove_keyword("Places/Skye"));
        let out = write(&xml, &meta, None).unwrap();
        assert_eq!(bag_of(&out, LR, "hierarchicalSubject"), ["People|Ana"]);
        assert_eq!(subjects(&out), ["Sea"]);
        assert_eq!(meta_of(&out).keywords, ["Sea"]);
    }

    /// A Lightroom file whose keywords are all kept out of the export has
    /// no `dc:subject`: every path stays out of it when a keyword is
    /// given here.
    #[test]
    fn keywords_lightroom_exports_none_of_stay_unexported() {
        let xml = packet_of(&bag("lr:hierarchicalSubject", &["People|Ana"])).replace(
            "<x:xmpmeta ",
            r#"<x:xmpmeta x:xmptk="Adobe XMP Core 7.0-c000 1.000000" "#,
        );
        let mut meta = meta_of(&xml);
        assert_eq!(meta.keywords, ["People/Ana"]);
        assert!(meta.add_keyword("Tide"));
        let out = write(&xml, &meta, None).unwrap();
        assert_eq!(subjects(&out), ["Tide"]);
        assert_eq!(
            bag_of(&out, LR, "hierarchicalSubject"),
            ["People|Ana", "Tide"]
        );
        assert_eq!(meta_of(&out).keywords, meta.keywords);
    }

    /// A word with a slash that a build before the paths adopted from
    /// another tool's file, as that file still says it, is taken again
    /// as one word: a star pressed on the frame then leaves the file's
    /// keywords as they were.
    #[test]
    fn a_slashed_word_an_old_mark_took_is_taken_again_as_one() {
        let dir = tempdir("old-slash-word");
        let frame = dir.join("IMG_0400.CR3");
        std::fs::write(&frame, b"raw").unwrap();
        let text = packet_of(&bag("dc:subject", &["AC/DC", "Sea"]));
        std::fs::write(short_path(&frame), &text).unwrap();
        let mut sidecar = greycard_edit::Sidecar {
            xmp: Some(Adopted {
                paths: false,
                ..Adopted::of(&short_path(&frame), text.as_bytes())
            }),
            ..greycard_edit::Sidecar::default()
        };
        sidecar.meta.set_keywords(keywords(&["AC/DC", "Sea"]));
        assert!(adopt(&frame, &mut sidecar, || None).moved());
        assert_eq!(sidecar.meta.keywords, [r"AC\/DC", "Sea"]);
        assert!(sidecar.xmp.as_ref().is_some_and(|m| m.paths));
        sidecar.meta.set_rating(3);
        let out = write_had(&text, &sidecar.meta, None, || None, sidecar.xmp.as_ref()).unwrap();
        assert_eq!(subjects(&out), ["AC/DC", "Sea"]);
        assert!(!out.contains("hierarchicalSubject"), "{out}");
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// The keywords' one case rule is Unicode's.
    #[test]
    fn keywords_differing_only_in_case_are_one_beyond_ascii() {
        let mut meta = Meta::default();
        assert!(meta.add_keyword("Ä/x"));
        assert!(!meta.add_keyword("ä/X"));
        assert!(meta.remove_keyword("ä/x"));
        let mut meta = Meta::default();
        meta.add_keyword("Ä/Öl");
        meta.add_keyword("Ä/Mull");
        assert_eq!(flat_words(&meta.keywords), ["Ä", "Öl", "Mull"]);
        let fresh = fresh(&meta, None);
        assert_eq!(meta_of(&fresh).keywords, meta.keywords);
    }

    /// darktable's own tags and digiKam's internal ones are no
    /// keywords: not read, not implied, and left in the file when our
    /// copy of the paths is written again.
    #[test]
    fn other_tools_own_tags_are_neither_read_nor_lost() {
        let xml = packet_of(&format!(
            "{}\n{}",
            bag("dc:subject", &["skye", "darktable"]),
            bag(
                "lr:hierarchicalSubject",
                &["places|skye", "darktable|format|cr3", "Darktable|changed"],
            ),
        ));
        let mut meta = meta_of(&xml);
        // `darktable` in dc:subject is a word of its own here, since no
        // path that counts implies it.
        assert_eq!(meta.keywords, ["places/skye", "darktable"]);
        meta.set_keywords(vec!["places/skye".into(), "Tide".into()]);
        let out = write(&xml, &meta, None).unwrap();
        assert_eq!(
            bag_of(&out, LR, "hierarchicalSubject"),
            [
                "places|skye",
                "Tide",
                "darktable|format|cr3",
                "Darktable|changed"
            ]
        );
        assert_eq!(meta_of(&out).keywords, meta.keywords);
        // Our keywords all gone: their tags stay, ours go.
        meta.set_keywords(vec!["Tide".into()]);
        let out = write(&out, &meta, None).unwrap();
        assert_eq!(
            bag_of(&out, LR, "hierarchicalSubject"),
            ["darktable|format|cr3", "Darktable|changed"]
        );
        assert_eq!(meta_of(&out).keywords, ["Tide"]);

        let xml = packet_of(&format!(
            "{}\n{}",
            bag("dc:subject", &["Skye"]),
            bag(
                "digiKam:TagsList",
                &["Places/Skye", "_Digikam_Internal_Tags_/Color Label Red"],
            ),
        ));
        let mut meta = meta_of(&xml);
        assert_eq!(meta.keywords, ["Places/Skye"]);
        meta.add_keyword("Mull");
        let out = write(&xml, &meta, None).unwrap();
        assert_eq!(
            bag_of(&out, DIGIKAM, "TagsList"),
            [
                "Places/Skye",
                "Mull",
                "_Digikam_Internal_Tags_/Color Label Red"
            ]
        );
        assert!(!fresh(&meta, None).contains("Internal"));
    }

    /// digiKam's copy is read only when Lightroom's is not there, since
    /// either may be the stale one; and an empty `dc:subject` beside
    /// paths says there are no keywords.
    #[test]
    fn a_stale_copy_of_the_paths_does_not_add_keywords() {
        let xml = packet_of(&format!(
            "{}\n{}\n{}",
            bag("dc:subject", &["Places", "Skye"]),
            bag("lr:hierarchicalSubject", &["Places|Skye"]),
            bag("digiKam:TagsList", &["Places/Skye", "Places/Mull"]),
        ));
        assert_eq!(meta_of(&xml).keywords, ["Places/Skye"]);
        let xml = packet_of(&format!(
            "   <dc:subject><rdf:Bag/></dc:subject>\n{}",
            bag("lr:hierarchicalSubject", &["Places|Skye"]),
        ));
        let packet = read(&xml).unwrap();
        assert!(packet.meta.keywords.is_empty());
        assert!(packet.over(&with_keywords(&["Old"])).keywords.is_empty());
    }
}
