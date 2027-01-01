//! What a frame is worth and what it is called: the rating, the
//! pick or reject flag, the color label, the keywords, the title and
//! the caption, and where it was taken in words (the sublocation, the
//! city, the state or province, and the country), and where on the
//! globe; and when it was taken, where the camera's clock was off, as
//! a shift of the time the camera wrote.
//!
//! This is not part of the edit and never goes through its history.
//! A rating is a judgment about the picture, not a step in
//! developing it: an undo that took a star back would be a surprise,
//! and a preset that carried one to the next frame would be a bug.
//! So the [`Meta`] sits beside [`crate::Edit`] in the sidecar, the
//! two written together and read together, neither one needed for
//! the other: a frame can be rated before it is ever developed and
//! opens at the default edit, and a frame developed for a year can
//! carry no meta at all.
//!
//! Nothing here has a schema version of its own. The edit's
//! [`crate::VERSION`] covers what the edit means; this section is
//! new, additive, and has no field whose meaning has ever changed,
//! so a sidecar written by a build with no meta in it loads with the
//! default, and one written here loads in a build that never heard
//! of it — serde drops what it does not know.
//!
//! Everything here is read loosely, and that is what pays for having
//! no version. A value this build cannot make sense of — a sixth
//! color label a later build wrote, a flag spelled by hand, a rating
//! of two hundred, a keyword list that is one word rather than a
//! list — comes back as the default for that field and nothing else
//! moves. It must never take the read down with it: the meta shares
//! a file with the edit and the history, and a whole sidecar refused
//! over one misspelled word would open the frame as a fresh one and
//! let the next slider write over a year of work.

use std::borrow::Cow;

use serde::{Deserialize, Deserializer, Serialize};

/// The most stars a frame can carry.
pub const STARS: u8 = 5;

/// A value as a file gives it: the thing it should be, or anything
/// at all. The second arm swallows what the first could not read,
/// which is how a field falls back to its default instead of failing
/// the whole read.
#[derive(Deserialize)]
#[serde(untagged)]
enum Loose<T> {
    Known(T),
    Unknown(serde::de::IgnoredAny),
}

/// Read `T`, or its default if what is there is not a `T`.
pub(crate) fn loose<'de, D, T>(d: D) -> Result<T, D::Error>
where
    D: Deserializer<'de>,
    T: Deserialize<'de> + Default,
{
    Ok(match Loose::<T>::deserialize(d)? {
        Loose::Known(value) => value,
        Loose::Unknown(_) => T::default(),
    })
}

thread_local! {
    /// Whether the file being read is a newer build's, past this one's
    /// schema ([`reading_newer`]).
    static NEWER: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// `f`, with [`newer_loose`]'s fields read loosely when `newer`: for
/// the read of a file a newer build made (§724).
pub(crate) fn reading_newer<R>(newer: bool, f: impl FnOnce() -> R) -> R {
    let was = NEWER.replace(newer);
    let r = f();
    NEWER.set(was);
    r
}

/// An enum a later build may give another value: read as written, and
/// in a file a newer build made ([`reading_newer`]) a value this build
/// does not know read as its default, so the file opens read-only
/// rather than not at all (§724). In any other file, an error as ever.
pub(crate) fn newer_loose<'de, D, T>(d: D) -> Result<T, D::Error>
where
    D: Deserializer<'de>,
    T: serde::de::DeserializeOwned + Default,
{
    let v = serde_json::Value::deserialize(d)?;
    match T::deserialize(&v) {
        Ok(t) => Ok(t),
        Err(_) if NEWER.get() => Ok(T::default()),
        Err(e) => Err(serde::de::Error::custom(e)),
    }
}

/// A whole [`Meta`], or an empty one when the section itself is
/// something this build cannot read. For the sidecar's field: the
/// last net under the per-field ones, so that nothing written under
/// `meta` can cost the edit beside it.
pub fn loose_meta<'de, D: Deserializer<'de>>(d: D) -> Result<Meta, D::Error> {
    loose::<D, Meta>(d)
}

/// A frame's quarter turns, read the same loose way and held to 0..3:
/// a turn of seven, or of "left", is no turn at all rather than a
/// sidecar refused. See [`crate::Sidecar::turn`].
pub fn loose_turn<'de, D: Deserializer<'de>>(d: D) -> Result<u8, D::Error> {
    Ok(loose::<D, u8>(d)? % 4)
}

/// The pick-or-reject flag, the culling pass's first cut.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Flag {
    #[default]
    None,
    Pick,
    Reject,
}

impl Flag {
    /// The badge a browser row draws for this flag: nothing, 1 a
    /// pick, 2 a reject. The `.slint` file matches on the number,
    /// which is why it is spelled out here rather than taken from
    /// the enum's own order.
    pub fn code(self) -> i32 {
        match self {
            Flag::None => 0,
            Flag::Pick => 1,
            Flag::Reject => 2,
        }
    }

    pub const ALL: [Flag; 3] = [Flag::None, Flag::Pick, Flag::Reject];

    pub fn name(self) -> &'static str {
        match self {
            Flag::None => "Unflagged",
            Flag::Pick => "Pick",
            Flag::Reject => "Reject",
        }
    }
}

/// The color label. The five are Lightroom's, so a folder culled
/// there and a folder culled here mean the same thing by a red.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Label {
    #[default]
    None,
    Red,
    Yellow,
    Green,
    Blue,
    Purple,
}

impl Label {
    /// The badge a browser row draws for this label, in the order
    /// the number keys set them. As [`Flag::code`], the `.slint`
    /// file matches on the number.
    pub fn code(self) -> i32 {
        match self {
            Label::None => 0,
            Label::Red => 1,
            Label::Yellow => 2,
            Label::Green => 3,
            Label::Blue => 4,
            Label::Purple => 5,
        }
    }

    pub const ALL: [Label; 6] = [
        Label::None,
        Label::Red,
        Label::Yellow,
        Label::Green,
        Label::Blue,
        Label::Purple,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Label::None => "None",
            Label::Red => "Red",
            Label::Yellow => "Yellow",
            Label::Green => "Green",
            Label::Blue => "Blue",
            Label::Purple => "Purple",
        }
    }
}

/// Whether a frame is under copyright, as `xmpRights:Marked` has it:
/// absent, `True`, or `False`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CopyrightStatus {
    #[default]
    Unknown,
    Copyrighted,
    PublicDomain,
}

impl CopyrightStatus {
    pub const ALL: [CopyrightStatus; 3] = [
        CopyrightStatus::Unknown,
        CopyrightStatus::Copyrighted,
        CopyrightStatus::PublicDomain,
    ];

    /// What `xmpRights:Marked` says for it; none for unknown.
    pub fn marked(self) -> Option<bool> {
        match self {
            CopyrightStatus::Unknown => None,
            CopyrightStatus::Copyrighted => Some(true),
            CopyrightStatus::PublicDomain => Some(false),
        }
    }

    /// The status `xmpRights:Marked` says.
    pub fn of_marked(marked: bool) -> CopyrightStatus {
        if marked {
            CopyrightStatus::Copyrighted
        } else {
            CopyrightStatus::PublicDomain
        }
    }
}

/// Who made a frame, on what terms it may be used, and how to reach
/// them: IPTC's creator and rights, each empty when unsaid. One
/// statement, so one field of a join ([`Field::Credit`]).
///
/// From Alan Chen's metadata presets (#254), with the usage terms added.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Credit {
    /// The creators in order, `dc:creator`'s sequence, each one once.
    #[serde(deserialize_with = "keywords", skip_serializing_if = "Vec::is_empty")]
    pub creator: Vec<String>,
    /// The copyright notice, `dc:rights`.
    #[serde(deserialize_with = "text", skip_serializing_if = "String::is_empty")]
    pub copyright: String,
    #[serde(deserialize_with = "loose", skip_serializing_if = "is_unknown")]
    pub status: CopyrightStatus,
    /// What the frame may be used for, `xmpRights:UsageTerms`.
    #[serde(deserialize_with = "text", skip_serializing_if = "String::is_empty")]
    pub usage_terms: String,
    /// Where the terms are on the web, `xmpRights:WebStatement`.
    #[serde(deserialize_with = "text", skip_serializing_if = "String::is_empty")]
    pub rights_url: String,
    /// The creator's e-mail and website, `CiEmailWork` and `CiUrlWork`
    /// in `Iptc4xmpCore:CreatorContactInfo`.
    #[serde(deserialize_with = "text", skip_serializing_if = "String::is_empty")]
    pub email: String,
    #[serde(deserialize_with = "text", skip_serializing_if = "String::is_empty")]
    pub website: String,
    /// The creator's phone, `CiTelWork` in the same struct.
    #[serde(deserialize_with = "text", skip_serializing_if = "String::is_empty")]
    pub phone: String,
    /// The creator's postal address there: the street, which may take
    /// several lines (`CiAdrExtadr`), the city, the state or province, the
    /// postal code, and the country (`CiAdrCity`, `CiAdrRegion`,
    /// `CiAdrPcode`, `CiAdrCtry`). Not where the frame was taken.
    #[serde(deserialize_with = "text", skip_serializing_if = "String::is_empty")]
    pub address: String,
    #[serde(deserialize_with = "text", skip_serializing_if = "String::is_empty")]
    pub contact_city: String,
    #[serde(deserialize_with = "text", skip_serializing_if = "String::is_empty")]
    pub contact_region: String,
    #[serde(deserialize_with = "text", skip_serializing_if = "String::is_empty")]
    pub contact_postcode: String,
    #[serde(deserialize_with = "text", skip_serializing_if = "String::is_empty")]
    pub contact_country: String,
    /// Whether the frame may be used for data mining, `plus:DataMining`:
    /// a URL from PLUS's vocabulary, kept as the file has it, so a value
    /// added to the vocabulary later is not lost.
    #[serde(deserialize_with = "text", skip_serializing_if = "String::is_empty")]
    pub data_mining: String,
}

fn is_unknown(status: &CopyrightStatus) -> bool {
    *status == CopyrightStatus::Unknown
}

impl Credit {
    /// Nothing said of who made it or of its rights.
    pub fn is_empty(&self) -> bool {
        *self == Credit::default()
    }

    /// Whether a field added at [`crate::levels::CONTACT_LEVEL`] is said:
    /// the phone, the address, or the data mining.
    pub fn holds_contact_level(&self) -> bool {
        [
            &self.phone,
            &self.address,
            &self.contact_city,
            &self.contact_region,
            &self.contact_postcode,
            &self.contact_country,
            &self.data_mining,
        ]
        .iter()
        .any(|text| !text.is_empty())
    }

    /// Set the creators, as a file's are read: trimmed, the empty ones
    /// dropped, each once.
    pub fn set_creator(&mut self, names: Vec<String>) {
        self.creator = normalize(names);
    }
}

/// A frame's meta, beside its edit.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Meta {
    /// Stars, 0 to [`STARS`]. Zero is unrated.
    #[serde(deserialize_with = "rating")]
    pub rating: u8,
    #[serde(deserialize_with = "loose")]
    pub flag: Flag,
    #[serde(deserialize_with = "loose")]
    pub label: Label,
    /// Keywords, in the order they were put on, each one once.
    #[serde(deserialize_with = "keywords")]
    pub keywords: Vec<String>,
    #[serde(deserialize_with = "text")]
    pub title: String,
    #[serde(deserialize_with = "text")]
    pub caption: String,
    /// Where the frame was taken, in words, as IPTC's location has it:
    /// the place within the city (a park, a street), the city, the
    /// state or province, and the country. Left out when empty, so a
    /// sidecar that says none writes as it did before they were added.
    #[serde(deserialize_with = "text", skip_serializing_if = "String::is_empty")]
    pub sublocation: String,
    #[serde(deserialize_with = "text", skip_serializing_if = "String::is_empty")]
    pub city: String,
    #[serde(deserialize_with = "text", skip_serializing_if = "String::is_empty")]
    pub state: String,
    #[serde(deserialize_with = "text", skip_serializing_if = "String::is_empty")]
    pub country: String,
    /// How far the camera's clock was off, in seconds: what is added
    /// to the capture time the file's EXIF gives, for every list,
    /// filter and export to read as when the frame was taken. A second
    /// body five minutes slow carries +300. The raw is never
    /// rewritten; the EXIF's own time is kept, and a shift of zero
    /// takes the frame back to it. Not written when zero, held to
    /// [`SHIFT_LIMIT`] either way.
    #[serde(deserialize_with = "time_shift", skip_serializing_if = "is_zero")]
    pub time_shift: i64,
    /// Where the frame was taken on the globe, as said here: a place,
    /// by a GPX track or pasted from another frame; or withheld, by
    /// Clear position, so the frame shows and exports none whatever its
    /// camera's GPS or another tool's XMP says. None when nothing is
    /// said here: then the camera's own GPS, which stays in the raw, or
    /// another tool's in an XMP, which is shown and not kept, stands.
    /// Left out when none; a build before it drops it on a write, so it
    /// raises the write floor ([`crate::levels`]).
    #[serde(deserialize_with = "loose", skip_serializing_if = "Option::is_none")]
    pub position: Option<Place>,
    /// Who made the frame and its rights. Left out when nothing is said;
    /// a build before it drops it on a write, so it raises the write
    /// floor ([`crate::levels`]).
    #[serde(deserialize_with = "loose", skip_serializing_if = "Credit::is_empty")]
    pub credit: Credit,
}

/// What a frame's position says when one is said here.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Place {
    /// At this place, over the camera's GPS and another tool's XMP.
    At(Position),
    /// Nowhere: no position shown or exported, the camera's GPS and
    /// another tool's XMP withheld with it.
    Withheld,
}

impl Place {
    /// The place, when there is one.
    pub fn at(self) -> Option<Position> {
        match self {
            Place::At(p) => Some(p),
            Place::Withheld => None,
        }
    }
}

/// The word a withheld position is written as.
const WITHHELD: &str = "withheld";

/// A place is written as a position is, `{"lat": .., "lon": ..}`; a
/// withheld one as the word `"withheld"`.
impl Serialize for Place {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        match self {
            Place::At(p) => p.serialize(s),
            Place::Withheld => s.serialize_str(WITHHELD),
        }
    }
}

impl<'de> Deserialize<'de> for Place {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let v = serde_json::Value::deserialize(d)?;
        if v.as_str() == Some(WITHHELD) {
            return Ok(Place::Withheld);
        }
        Position::deserialize(v)
            .map(Place::At)
            .map_err(serde::de::Error::custom)
    }
}

/// A place on the globe as a GPS gives it: WGS-84 latitude and
/// longitude in degrees, and the altitude above sea level in metres
/// when known. The EXIF's own position ([`greycard_core::exif::Position`],
/// whole ten-millionths of a degree and millimetres), so the meta stays
/// `Eq` and a value hashes as it is written. Written as
/// `{"lat": 50.8296124, "lon": -0.857104, "alt": 3.2}`, the `alt` left out
/// when none.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Position(greycard_core::exif::Position);

impl Position {
    /// A position at `lat` and `lon` degrees and `alt` metres, or none
    /// when the place is off the globe or not a number. An altitude
    /// that is not finite or past what is believed is none, the place
    /// kept.
    pub fn new(lat: f64, lon: f64, alt: Option<f64>) -> Option<Position> {
        greycard_core::exif::Position::new(lat, lon, alt).map(Position)
    }

    /// Degrees north, south below zero.
    pub fn lat(self) -> f64 {
        self.0.latitude()
    }

    /// Degrees east, west below zero.
    pub fn lon(self) -> f64 {
        self.0.longitude()
    }

    /// Metres above sea level, below it under zero; none when unknown.
    pub fn alt(self) -> Option<f64> {
        self.0.altitude()
    }
}

/// A position in words, as the METADATA section shows it: each angle in
/// degrees to six places, north and east above zero, and the altitude
/// in metres to a tenth when it has one.
impl std::fmt::Display for Position {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{:.6}, {:.6}", self.lat(), self.lon())?;
        match self.alt() {
            Some(alt) => write!(f, ", {alt:.1} m"),
            None => Ok(()),
        }
    }
}

/// A position as an export's GPS directory takes it.
impl From<Position> for greycard_core::exif::Position {
    fn from(p: Position) -> Self {
        p.0
    }
}

/// A position as a file's GPS directory or another tool's XMP gives it.
impl From<greycard_core::exif::Position> for Position {
    fn from(p: greycard_core::exif::Position) -> Self {
        Position(p)
    }
}

impl Serialize for Position {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeStruct;
        let mut out = s.serialize_struct("Position", 2 + usize::from(self.alt().is_some()))?;
        out.serialize_field("lat", &self.lat())?;
        out.serialize_field("lon", &self.lon())?;
        if let Some(alt) = self.alt() {
            out.serialize_field("alt", &alt)?;
        }
        out.end()
    }
}

impl<'de> Deserialize<'de> for Position {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        struct Wire {
            lat: f64,
            lon: f64,
            #[serde(default)]
            alt: serde_json::Value,
        }
        let w = Wire::deserialize(d)?;
        Position::new(w.lat, w.lon, w.alt.as_f64())
            .ok_or_else(|| serde::de::Error::custom("a position off the globe"))
    }
}

/// The meta a Lightroom import laid on a frame, field by field, at the
/// values it laid: a field the frame still holds at that value is
/// Lightroom's, and a later import may replace it; any other field (one
/// the import did not lay, or one changed here since) is ours and is
/// kept. Written in the sidecar as `lightroom`, left out when empty, and
/// read loosely.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Laid {
    #[serde(skip_serializing_if = "Option::is_none", deserialize_with = "loose")]
    pub rating: Option<u8>,
    #[serde(skip_serializing_if = "Option::is_none", deserialize_with = "loose")]
    pub flag: Option<Flag>,
    #[serde(skip_serializing_if = "Option::is_none", deserialize_with = "loose")]
    pub label: Option<Label>,
    #[serde(skip_serializing_if = "Option::is_none", deserialize_with = "loose")]
    pub keywords: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none", deserialize_with = "loose")]
    pub title: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none", deserialize_with = "loose")]
    pub caption: Option<String>,
}

impl Laid {
    /// Nothing laid.
    pub fn is_empty(&self) -> bool {
        *self == Laid::default()
    }

    /// The fields of `after` that differ from `before`, at their values
    /// in `after`: what an import laid when it took `before` to `after`.
    pub fn between(before: &Meta, after: &Meta) -> Laid {
        fn moved<T: PartialEq + Clone>(a: &T, b: &T) -> Option<T> {
            (a != b).then(|| b.clone())
        }
        Laid {
            rating: moved(&before.rating, &after.rating),
            flag: moved(&before.flag, &after.flag),
            label: moved(&before.label, &after.label),
            keywords: moved(&before.keywords, &after.keywords),
            title: moved(&before.title, &after.title),
            caption: moved(&before.caption, &after.caption),
        }
    }

    /// What `self` laid, and where it laid nothing, what `earlier` did.
    pub fn then(self, earlier: &Laid) -> Laid {
        Laid {
            rating: self.rating.or(earlier.rating),
            flag: self.flag.or(earlier.flag),
            label: self.label.or(earlier.label),
            keywords: self.keywords.or_else(|| earlier.keywords.clone()),
            title: self.title.or_else(|| earlier.title.clone()),
            caption: self.caption.or_else(|| earlier.caption.clone()),
        }
    }

    /// `theirs` laid over `ours` where the field is Lightroom's (laid,
    /// and still at the value laid) or empty in `ours`, and `ours` kept
    /// everywhere else; and what that laid, to record in its place.
    /// The capture time's shift and the location are `ours`, always: an
    /// import lays neither.
    pub fn over(&self, ours: &Meta, theirs: &Meta) -> (Meta, Laid) {
        fn pick<T: PartialEq + Clone + Default>(
            laid: &Option<T>,
            ours: &T,
            theirs: &T,
        ) -> (T, Option<T>) {
            let lightroom_s = laid.as_ref() == Some(ours) || *ours == T::default();
            if lightroom_s && ours != theirs {
                (theirs.clone(), Some(theirs.clone()))
            } else if lightroom_s {
                (ours.clone(), laid.clone())
            } else {
                (ours.clone(), None)
            }
        }
        let (rating, r) = pick(&self.rating, &ours.rating, &theirs.rating);
        let (flag, f) = pick(&self.flag, &ours.flag, &theirs.flag);
        let (label, l) = pick(&self.label, &ours.label, &theirs.label);
        let (keywords, k) = pick(&self.keywords, &ours.keywords, &theirs.keywords);
        let (title, t) = pick(&self.title, &ours.title, &theirs.title);
        let (caption, c) = pick(&self.caption, &ours.caption, &theirs.caption);
        (
            Meta {
                rating,
                flag,
                label,
                keywords,
                title,
                caption,
                time_shift: ours.time_shift,
                ..ours.clone()
            },
            Laid {
                rating: r,
                flag: f,
                label: l,
                keywords: k,
                title: t,
                caption: c,
            },
        )
    }
}

/// The most a capture time is shifted, either way: two hundred
/// years, past any clock set wrong and short of a date no reader can
/// write.
pub const SHIFT_LIMIT: i64 = 200 * 366 * 86_400;

fn is_zero(n: &i64) -> bool {
    *n == 0
}

/// A shift as a file gives it: whole seconds, held to the limit, and
/// none when it is not a count at all.
fn time_shift<'de, D: Deserializer<'de>>(d: D) -> Result<i64, D::Error> {
    Ok(loose::<D, i64>(d)?.clamp(-SHIFT_LIMIT, SHIFT_LIMIT))
}

/// A rating as a file gives it: held to [`STARS`], and none of them
/// when it is not a count at all. Read wide, so that a rating of a
/// thousand is five stars rather than nothing.
fn rating<'de, D: Deserializer<'de>>(d: D) -> Result<u8, D::Error> {
    Ok(loose::<D, u64>(d)?.min(STARS as u64) as u8)
}

/// Words as read from a file: trimmed, since a sidecar can be edited
/// by hand and a padded caption is not a different caption. Done on
/// the way in, so that the `.gcd` and an XMP saying the same thing
/// with different padding agree and neither churns a save.
fn text<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    Ok(loose::<D, String>(d)?.trim().to_string())
}

/// Keywords as read from a file: normalized, since a sidecar can be
/// edited by hand and a duplicate or a stray space is not worth
/// carrying into the session.
fn keywords<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<String>, D::Error> {
    Ok(normalize(loose::<D, Vec<String>>(d)?))
}

/// Trimmed, the empty ones dropped, the first of each kept, and
/// nothing else: a stored keyword is never rewritten as it is read, so
/// a file's word or a path written by an earlier build stays exactly as
/// it was. Two keywords that differ only in case are one keyword: a
/// folder with both "Sunset" and "sunset" in it is a mistake nobody
/// makes on purpose and nobody enjoys finding later. Typed words are
/// put in their form where they are typed ([`keyword`]).
///
/// [`same`] is equality after lowercasing, so the words already kept
/// are a set of their lowercase forms: a file's list, which is
/// untrusted and read for every frame as a folder opens, reads in time
/// in proportion to its length.
fn normalize(words: Vec<String>) -> Vec<String> {
    let mut out: Vec<String> = Vec::with_capacity(words.len());
    let mut seen = std::collections::HashSet::with_capacity(words.len());
    for word in words {
        let word = word.trim();
        if word.is_empty() || !seen.insert(word.to_lowercase()) {
            continue;
        }
        out.push(word.to_string());
    }
    out
}

/// The fields [`Meta::rebased`] found changed on both sides, ours kept,
/// and the keywords it had to choose for, each with what was chosen.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Rebased {
    pub both: Vec<&'static str>,
    pub words: Vec<String>,
}

/// The keywords `ours` and `theirs` made of `base`: what either added is
/// there, and what either took off is not. A word or a path is one under
/// [`same`]'s case rule; one whose case both changed is ours, and one
/// taken off on a side and its case changed on the other is taken off:
/// those are the choices, said in words. Ours come first and in their
/// order, unless only theirs changed.
fn merged_words(ours: &[String], base: &[String], theirs: &[String]) -> (Vec<String>, Vec<String>) {
    if ours == base || ours == theirs {
        return (theirs.to_vec(), Vec::new());
    }
    if theirs == base {
        return (ours.to_vec(), Vec::new());
    }
    type By<'a> = std::collections::HashMap<String, &'a String>;
    fn by(words: &[String]) -> By<'_> {
        words.iter().map(|w| (w.to_lowercase(), w)).collect()
    }
    let (we, was, they) = (by(ours), by(base), by(theirs));
    let (mut out, mut chosen) = (Vec::new(), Vec::new());
    let new = theirs
        .iter()
        .filter(|w| !we.contains_key(&w.to_lowercase()));
    for word in ours.iter().chain(new) {
        let key = word.to_lowercase();
        let (o, b, t) = (we.get(&key), was.get(&key), they.get(&key));
        let word = match (o, b, t) {
            _ if o == b => t,
            _ if t == b || o == t => o,
            (Some(_), _, Some(_)) => {
                chosen.push(format!("{word:?} in our case"));
                o
            }
            _ => {
                chosen.push(format!("{word:?} taken off"));
                None
            }
        };
        out.extend(word.map(|w| w.to_string()));
    }
    (normalize(out), chosen)
}

/// The frame's words that are one text each: what the METADATA
/// section's text fields set, one [`Change::Text`] a field.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Text {
    Title,
    Caption,
    Sublocation,
    City,
    /// The state or province.
    State,
    Country,
    /// The credit's creators, [`CREATORS`] between them.
    Author,
    Copyright,
    UsageTerms,
    RightsUrl,
    Email,
    Website,
}

/// What stands between a frame's creators in the one field they are
/// typed in and shown in, as Lightroom has it.
const CREATORS: &str = "; ";

impl Text {
    pub const ALL: [Text; 12] = [
        Text::Title,
        Text::Caption,
        Text::Sublocation,
        Text::City,
        Text::State,
        Text::Country,
        Text::Author,
        Text::Copyright,
        Text::UsageTerms,
        Text::RightsUrl,
        Text::Email,
        Text::Website,
    ];

    /// Its place in [`Text::ALL`].
    pub fn index(self) -> usize {
        self as usize
    }

    /// The field at `index` in [`Text::ALL`].
    pub fn at(index: usize) -> Option<Text> {
        Text::ALL.get(index).copied()
    }

    /// Whether the field is one of the location's four.
    pub fn is_place(self) -> bool {
        matches!(
            self,
            Text::Sublocation | Text::City | Text::State | Text::Country
        )
    }

    /// Whether the field is one of the [`Credit`]'s.
    pub fn is_credit(self) -> bool {
        matches!(
            self,
            Text::Author
                | Text::Copyright
                | Text::UsageTerms
                | Text::RightsUrl
                | Text::Email
                | Text::Website
        )
    }
}

/// `text` as a typed field is kept: trimmed, and every control
/// character a space, but the caption's and the usage terms' line
/// breaks, which they keep as line feeds. A field is one line in the window, which turns a pasted
/// line feed into a space itself; a carriage return or a tab pasted
/// would otherwise ride into the file and every export.
pub fn typed(field: Text, text: &str) -> String {
    let text = text.replace("\r\n", "\n");
    let flat: String = text
        .chars()
        .map(|c| match c {
            '\n' if matches!(field, Text::Caption | Text::UsageTerms) => '\n',
            c if c.is_control() => ' ',
            c => c,
        })
        .collect();
    flat.trim().to_string()
}

impl Meta {
    /// Nothing said about this frame at all.
    pub fn is_empty(&self) -> bool {
        *self == Meta::default()
    }

    /// Set the stars, held to the range.
    pub fn set_rating(&mut self, stars: u8) {
        self.rating = stars.min(STARS);
    }

    /// Put a keyword on as typed, at the end, in the form the meta keeps
    /// ([`keyword`]); false when it is already there or is nothing but
    /// space and slashes.
    pub fn add_keyword(&mut self, word: &str) -> bool {
        let word = keyword(word);
        if word.is_empty() || self.keywords.iter().any(|k| fold(k) == fold(&word)) {
            return false;
        }
        self.keywords.push(word);
        true
    }

    /// Take a keyword off, whatever its case or its path's spelling;
    /// false when it was not there.
    pub fn remove_keyword(&mut self, word: &str) -> bool {
        let word = fold(word);
        let before = self.keywords.len();
        self.keywords.retain(|k| fold(k) != word);
        self.keywords.len() != before
    }

    /// Set the title, trimmed as a file's is.
    pub fn set_title(&mut self, text: &str) {
        self.title = text.trim().to_string();
    }

    /// Set the caption, trimmed as a file's is.
    pub fn set_caption(&mut self, text: &str) {
        self.caption = text.trim().to_string();
    }

    /// One of the frame's words.
    pub fn text(&self, field: Text) -> Cow<'_, str> {
        Cow::Borrowed(match field {
            Text::Title => &self.title,
            Text::Caption => &self.caption,
            Text::Sublocation => &self.sublocation,
            Text::City => &self.city,
            Text::State => &self.state,
            Text::Country => &self.country,
            Text::Author => match self.credit.creator.as_slice() {
                [] => "",
                [one] => one,
                many => return Cow::Owned(many.join(CREATORS)),
            },
            Text::Copyright => &self.credit.copyright,
            Text::UsageTerms => &self.credit.usage_terms,
            Text::RightsUrl => &self.credit.rights_url,
            Text::Email => &self.credit.email,
            Text::Website => &self.credit.website,
        })
    }

    /// Set one of the frame's words as typed: [`typed`]'s form, trimmed.
    pub fn set_text(&mut self, field: Text, text: &str) {
        self.put_text(field, &typed(field, text));
    }

    /// Set one of the frame's words as a file gives it: trimmed, and
    /// nothing else, as the `.gcd`'s own are read. Creators are parted
    /// at each semicolon.
    pub fn put_text(&mut self, field: Text, text: &str) {
        let to = match field {
            Text::Author => {
                let names = text.split(CREATORS.trim()).map(str::to_string);
                return self.credit.set_creator(names.collect());
            }
            Text::Title => &mut self.title,
            Text::Caption => &mut self.caption,
            Text::Sublocation => &mut self.sublocation,
            Text::City => &mut self.city,
            Text::State => &mut self.state,
            Text::Country => &mut self.country,
            Text::Copyright => &mut self.credit.copyright,
            Text::UsageTerms => &mut self.credit.usage_terms,
            Text::RightsUrl => &mut self.credit.rights_url,
            Text::Email => &mut self.credit.email,
            Text::Website => &mut self.credit.website,
        };
        *to = text.trim().to_string();
    }

    /// This meta with `theirs` taken for every field still as `base` has
    /// it, and the names of the fields both changed, each to something
    /// else, where this one's stands. The keywords are merged word by
    /// word ([`merged_words`]). The stars and the flag are one field where
    /// either side made it a reject since: a frame rated here and rejected
    /// there is one or the other.
    pub fn rebased(&self, base: &Meta, theirs: &Meta) -> (Meta, Rebased) {
        let (mut out, mut both) = (self.clone(), Vec::new());
        macro_rules! fields {
            ($($f:ident),*; $words:ident) => {
                // Every field named, so a new one is placed on purpose.
                let Meta { $($f: _),*, $words: _ } = self;
                $(if self.$f == base.$f {
                    out.$f.clone_from(&theirs.$f);
                } else if theirs.$f != base.$f && theirs.$f != self.$f {
                    both.push(stringify!($f));
                })*
            };
        }
        fields!(
            rating,
            flag,
            label,
            title,
            caption,
            sublocation,
            city,
            state,
            country,
            time_shift,
            position,
            credit;
            keywords
        );
        let (keywords, words) = merged_words(&self.keywords, &base.keywords, &theirs.keywords);
        out.keywords = keywords;
        let standing = |m: &Meta| (m.rating, m.flag);
        let rejected = [self, theirs].iter().any(|m| m.flag == Flag::Reject);
        if rejected && base.flag != Flag::Reject {
            let (ours, was, now) = (standing(self), standing(base), standing(theirs));
            (out.rating, out.flag) = if ours == was { now } else { ours };
            both.retain(|f| !matches!(*f, "rating" | "flag"));
            if ours != was && now != was && now != ours {
                both.insert(0, "rating");
            }
        }
        (out, Rebased { both, words })
    }

    /// Replace the keywords, normalized as a file's are.
    pub fn set_keywords(&mut self, words: Vec<String>) {
        self.keywords = normalize(words);
    }

    /// Set the capture time's shift, in seconds, held to the limit.
    pub fn set_time_shift(&mut self, seconds: i64) {
        self.time_shift = seconds.clamp(-SHIFT_LIMIT, SHIFT_LIMIT);
    }

    /// The words `from` says (its title, caption, keywords, and label)
    /// put into each of those this meta says nothing for: what the
    /// packet a picture embeds gives a frame nothing else gave words.
    /// True when any moved.
    pub fn fill_words(&mut self, from: &Meta) -> bool {
        let mut moved = false;
        for field in [Text::Title, Text::Caption] {
            if self.text(field).is_empty() && !from.text(field).is_empty() {
                self.put_text(field, &from.text(field));
                moved = true;
            }
        }
        if self.keywords.is_empty() && !from.keywords.is_empty() {
            self.set_keywords(from.keywords.clone());
            moved = true;
        }
        if self.label == Label::None && from.label != Label::None {
            self.label = from.label;
            moved = true;
        }
        moved
    }
}

/// When a field was last set, by which save, and from what: the time
/// in seconds since the Unix epoch, 0 for never; the hash of the
/// revision the save made ([`crate::sync::Revision`]), empty when it
/// is not known; and a short hash of the value the field had before
/// ([`Field::value_hash`]), empty when it is not known. The revision
/// is what orders two copies' writes without trusting their clocks: a
/// write whose revision the other copy carries in its lineage is known
/// there, and loses to one that is not. The previous value is what
/// tells a copy that merely carries the old value from one that
/// changed it, where that copy has no revision to say so: a build from
/// before §233, or a file whose time a copy refreshed ([`join`]).
/// Written as one line, `"<seconds>"`, `"<seconds> <revision>"` or
/// `"<seconds> <revision> <was>"`, and read loosely: a number alone is
/// a time, anything else is never.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Set {
    pub at: u64,
    pub rev: String,
    pub was: String,
}

impl Set {
    /// Never set.
    pub fn is_unset(&self) -> bool {
        self.at == 0 && self.rev.is_empty()
    }

    /// A time with no save behind it: never set, or pinned from a
    /// file's time ([`Times::pin`]). A write a save stamped has its
    /// revision.
    fn is_weak(&self) -> bool {
        self.rev.is_empty()
    }
}

impl Serialize for Set {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        let mut line = self.at.to_string();
        if !self.rev.is_empty() {
            line.push(' ');
            line.push_str(&self.rev);
            if !self.was.is_empty() {
                line.push(' ');
                line.push_str(&self.was);
            }
        }
        s.serialize_str(&line)
    }
}

impl<'de> Deserialize<'de> for Set {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        Ok(match serde_json::Value::deserialize(d)? {
            serde_json::Value::Number(n) => Set {
                at: n.as_u64().unwrap_or(0),
                ..Set::default()
            },
            serde_json::Value::String(line) => {
                let mut words = line.split_whitespace();
                let at = words.next().and_then(|w| w.parse().ok()).unwrap_or(0);
                let mut hex = || {
                    words
                        .next()
                        .filter(|w| w.chars().all(|c| c.is_ascii_hexdigit()))
                        .unwrap_or("")
                        .to_string()
                };
                let rev = hex();
                let was = if rev.is_empty() { String::new() } else { hex() };
                Set { at, rev, was }
            }
            _ => Set::default(),
        })
    }
}

/// What a frame's sidecar says about the frame outside the edit, and
/// what the times are kept for: the meta and the quarter turns. A
/// save stamps each field of it that changed against the copy read
/// from the file ([`Times::stamp`]).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Facts {
    pub meta: Meta,
    pub turn: u8,
}

/// When each field of the [`Facts`] was last set, and by which save:
/// the sidecar's `meta_at`, beside the meta rather than inside it so
/// that two metas saying the same thing are equal whenever they were
/// said. The keywords are one field, so a keyword taken off on one
/// machine stays off when the two copies of a frame are joined
/// (§233), and the turn is a field of its own, so a frame turned on
/// one machine and edited on the other comes out turned. Stamped by
/// the save, against the facts the file held when it was read, so
/// nothing that sets a field has to know the time or the revision.
///
/// A sidecar from before this has none; its first read pins a time
/// on every field that says something ([`Times::pin`]), and a field
/// that says nothing is never stamped. Read loosely, a field at a
/// time.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Times {
    #[serde(deserialize_with = "loose", skip_serializing_if = "Set::is_unset")]
    pub rating: Set,
    #[serde(deserialize_with = "loose", skip_serializing_if = "Set::is_unset")]
    pub flag: Set,
    #[serde(deserialize_with = "loose", skip_serializing_if = "Set::is_unset")]
    pub label: Set,
    #[serde(deserialize_with = "loose", skip_serializing_if = "Set::is_unset")]
    pub keywords: Set,
    #[serde(deserialize_with = "loose", skip_serializing_if = "Set::is_unset")]
    pub title: Set,
    #[serde(deserialize_with = "loose", skip_serializing_if = "Set::is_unset")]
    pub caption: Set,
    #[serde(deserialize_with = "loose", skip_serializing_if = "Set::is_unset")]
    pub sublocation: Set,
    #[serde(deserialize_with = "loose", skip_serializing_if = "Set::is_unset")]
    pub city: Set,
    #[serde(deserialize_with = "loose", skip_serializing_if = "Set::is_unset")]
    pub state: Set,
    #[serde(deserialize_with = "loose", skip_serializing_if = "Set::is_unset")]
    pub country: Set,
    #[serde(deserialize_with = "loose", skip_serializing_if = "Set::is_unset")]
    pub turn: Set,
    #[serde(deserialize_with = "loose", skip_serializing_if = "Set::is_unset")]
    pub time_shift: Set,
    #[serde(deserialize_with = "loose", skip_serializing_if = "Set::is_unset")]
    pub position: Set,
    #[serde(deserialize_with = "loose", skip_serializing_if = "Set::is_unset")]
    pub credit: Set,
}

/// The fields of the facts, in one place, so that stamping, pinning
/// and joining walk the same list.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Field {
    Rating,
    Flag,
    Label,
    Keywords,
    Title,
    Caption,
    Sublocation,
    City,
    State,
    Country,
    Turn,
    /// The capture time's shift: a field of its own, joined between
    /// two copies of a frame as any other is. It is the frame's alone
    /// and nothing copies it to another frame (no preset or paste
    /// carries the meta at all).
    TimeShift,
    /// Where the frame was taken on the globe: joined as any other
    /// field, and moved to another frame only by Paste position.
    Position,
    /// Who made the frame and its rights, the whole [`Credit`] as one
    /// choice: a notice from one copy beside the terms of another would
    /// be a statement nobody made.
    Credit,
}

impl Field {
    pub const ALL: [Field; 14] = [
        Field::Rating,
        Field::Flag,
        Field::Label,
        Field::Keywords,
        Field::Title,
        Field::Caption,
        Field::Sublocation,
        Field::City,
        Field::State,
        Field::Country,
        Field::Turn,
        Field::TimeShift,
        Field::Position,
        Field::Credit,
    ];

    /// Whether `a` and `b` say the same for this field.
    pub(crate) fn same(self, a: &Facts, b: &Facts) -> bool {
        match self {
            Field::Rating => a.meta.rating == b.meta.rating,
            Field::Flag => a.meta.flag == b.meta.flag,
            Field::Label => a.meta.label == b.meta.label,
            Field::Keywords => a.meta.keywords == b.meta.keywords,
            Field::Title => a.meta.title == b.meta.title,
            Field::Caption => a.meta.caption == b.meta.caption,
            Field::Sublocation => a.meta.sublocation == b.meta.sublocation,
            Field::City => a.meta.city == b.meta.city,
            Field::State => a.meta.state == b.meta.state,
            Field::Country => a.meta.country == b.meta.country,
            Field::Turn => a.turn == b.turn,
            Field::TimeShift => a.meta.time_shift == b.meta.time_shift,
            Field::Position => a.meta.position == b.meta.position,
            Field::Credit => a.meta.credit == b.meta.credit,
        }
    }

    /// Whether `facts` says nothing for this field.
    pub(crate) fn is_default(self, facts: &Facts) -> bool {
        self.same(facts, &Facts::default())
    }

    /// Put `from`'s value of this field into `into`.
    fn copy(self, from: &Facts, into: &mut Facts) {
        match self {
            Field::Rating => into.meta.rating = from.meta.rating,
            Field::Flag => into.meta.flag = from.meta.flag,
            Field::Label => into.meta.label = from.meta.label,
            Field::Keywords => into.meta.keywords = from.meta.keywords.clone(),
            Field::Title => into.meta.title = from.meta.title.clone(),
            Field::Caption => into.meta.caption = from.meta.caption.clone(),
            Field::Sublocation => into.meta.sublocation = from.meta.sublocation.clone(),
            Field::City => into.meta.city = from.meta.city.clone(),
            Field::State => into.meta.state = from.meta.state.clone(),
            Field::Country => into.meta.country = from.meta.country.clone(),
            Field::Turn => into.turn = from.turn,
            Field::TimeShift => into.meta.time_shift = from.meta.time_shift,
            Field::Position => into.meta.position = from.meta.position,
            Field::Credit => into.meta.credit = from.meta.credit.clone(),
        }
    }

    /// A short hash of this field's value in `facts`, as it is
    /// written: blake3 of the value's JSON, the first eight hex
    /// characters. [`Set::was`] holds it for the value a stamp
    /// replaced.
    pub fn value_hash(self, facts: &Facts) -> String {
        let json = match self {
            Field::Rating => serde_json::to_string(&facts.meta.rating),
            Field::Flag => serde_json::to_string(&facts.meta.flag),
            Field::Label => serde_json::to_string(&facts.meta.label),
            Field::Keywords => serde_json::to_string(&facts.meta.keywords),
            Field::Title => serde_json::to_string(&facts.meta.title),
            Field::Caption => serde_json::to_string(&facts.meta.caption),
            Field::Sublocation => serde_json::to_string(&facts.meta.sublocation),
            Field::City => serde_json::to_string(&facts.meta.city),
            Field::State => serde_json::to_string(&facts.meta.state),
            Field::Country => serde_json::to_string(&facts.meta.country),
            // By where it stands: a baseline a whole turn round
            // (`Sidecar::owed_taken_off`) was the turn it stands at.
            Field::Turn => serde_json::to_string(&(facts.turn % 4)),
            Field::TimeShift => serde_json::to_string(&facts.meta.time_shift),
            Field::Position => serde_json::to_string(&facts.meta.position),
            Field::Credit => serde_json::to_string(&facts.meta.credit),
        }
        .expect("a value serializes");
        blake3::hash(json.as_bytes()).to_hex()[..8].to_string()
    }

    pub(crate) fn of(self, times: &Times) -> &Set {
        match self {
            Field::Rating => &times.rating,
            Field::Flag => &times.flag,
            Field::Label => &times.label,
            Field::Keywords => &times.keywords,
            Field::Title => &times.title,
            Field::Caption => &times.caption,
            Field::Sublocation => &times.sublocation,
            Field::City => &times.city,
            Field::State => &times.state,
            Field::Country => &times.country,
            Field::Turn => &times.turn,
            Field::TimeShift => &times.time_shift,
            Field::Position => &times.position,
            Field::Credit => &times.credit,
        }
    }

    fn of_mut(self, times: &mut Times) -> &mut Set {
        match self {
            Field::Rating => &mut times.rating,
            Field::Flag => &mut times.flag,
            Field::Label => &mut times.label,
            Field::Keywords => &mut times.keywords,
            Field::Title => &mut times.title,
            Field::Caption => &mut times.caption,
            Field::Sublocation => &mut times.sublocation,
            Field::City => &mut times.city,
            Field::State => &mut times.state,
            Field::Country => &mut times.country,
            Field::Turn => &mut times.turn,
            Field::TimeShift => &mut times.time_shift,
            Field::Position => &mut times.position,
            Field::Credit => &mut times.credit,
        }
    }
}

impl Times {
    /// When one of the frame's words was last set.
    pub fn text(&self, field: Text) -> &Set {
        let field = match field {
            Text::Title => Field::Title,
            Text::Caption => Field::Caption,
            Text::Sublocation => Field::Sublocation,
            Text::City => Field::City,
            Text::State => Field::State,
            Text::Country => Field::Country,
            _ => Field::Credit,
        };
        field.of(self)
    }

    /// No field ever stamped.
    pub fn is_empty(&self) -> bool {
        *self == Times::default()
    }

    /// Stamp every field of `after` that differs from `before` with
    /// the time `at`, the revision `rev`, and the value it had in
    /// `before`.
    pub fn stamp(&mut self, before: &Facts, after: &Facts, at: u64, rev: &str) {
        for field in Field::ALL {
            if !field.same(before, after) {
                *field.of_mut(self) = Set {
                    at,
                    rev: rev.to_string(),
                    was: field.value_hash(before),
                };
            }
        }
    }

    /// Give every field of `facts` that says something and has never
    /// been stamped the time `at`, with no revision: a sidecar from
    /// before the times, taken as set when its file was last written.
    /// Done once, on the first read, and kept from then on, so the
    /// time does not move. A field that says nothing stays unstamped,
    /// so that it loses to any value set on another copy. True when
    /// anything was pinned.
    pub fn pin(&mut self, facts: &Facts, at: u64) -> bool {
        let mut pinned = false;
        for field in Field::ALL {
            let set = field.of_mut(self);
            if set.is_unset() && !field.is_default(facts) {
                *set = Set {
                    at,
                    ..Set::default()
                };
                pinned = true;
            }
        }
        pinned
    }

    /// These times with every field of `facts` that differs from
    /// `other` and has no save behind it given the time `at`: for a
    /// copy with no revisions, one a build from before §233 wrote
    /// last, whose file's time is all it has to say when its fields
    /// were set. A field that says nothing takes the time only where
    /// the other copy's has a save behind it (`other_times`), so that
    /// a clear by an older build is a change against this build's
    /// stamp; against another copy with no save behind its value,
    /// the value survives over none, since nothing says the field was
    /// ever cleared rather than never set. Made for a join and not
    /// written.
    pub fn as_of(&self, facts: &Facts, other: &Facts, other_times: &Times, at: u64) -> Times {
        let mut times = self.clone();
        for field in Field::ALL {
            let set = field.of_mut(&mut times);
            if !set.is_weak() || field.same(facts, other) {
                continue;
            }
            if !field.is_default(facts) || !field.of(other_times).rev.is_empty() {
                set.at = set.at.max(at);
            }
        }
        times
    }
}

/// One side of a [`join`]: what a copy says, when each field was set,
/// and which revisions the copy carries.
pub struct Side<'a> {
    pub facts: &'a Facts,
    pub times: &'a Times,
    /// The hashes of the copy's revisions.
    pub knows: &'a [&'a str],
}

/// Two copies' facts joined field by field (§233). For each field,
/// in order: the same value on both is kept. A value a save stamped,
/// against which the other copy's value has no save behind it and is
/// exactly the value the stamp replaced, wins: the other copy carries
/// the old value, whatever its file's time says. A value whose
/// stamping revision the other copy carries is known there, and loses
/// to the other copy's, since that copy went on from it, when that copy
/// has a stamp of its own for the field (one with none never wrote it:
/// an older build that does not know the field drops it on a save, and
/// its lineage says nothing of it). Otherwise,
/// both having set the field since they were last the same, or
/// neither side knowing which save set it, the later time wins; on a
/// tie a value over none, and then `a`'s, so the caller puts the
/// newer copy first. The joined times are the winner's.
pub fn join(a: Side, b: Side) -> (Facts, Times) {
    let mut facts = a.facts.clone();
    let mut times = a.times.clone();
    for field in Field::ALL {
        if field.same(a.facts, b.facts) {
            continue;
        }
        let (sa, sb) = (field.of(a.times), field.of(b.times));
        let b_carries_old = sb.is_weak()
            && !sa.rev.is_empty()
            && !sa.was.is_empty()
            && sa.was == field.value_hash(b.facts);
        let a_carries_old = sa.is_weak()
            && !sb.rev.is_empty()
            && !sb.was.is_empty()
            && sb.was == field.value_hash(a.facts);
        // A copy that went on from the other's write wrote the field
        // itself since: a stamp of its own. One with none never wrote
        // the field at all (a clear stamps like any other value, and a
        // value from before the times is pinned), so it has gone on from
        // nothing: a build that does not know the field dropped it with
        // its time, and the lineage it carries says nothing of it.
        let a_knows_b = !sa.is_unset() && !sb.rev.is_empty() && a.knows.contains(&sb.rev.as_str());
        let b_knows_a = !sb.is_unset() && !sa.rev.is_empty() && b.knows.contains(&sa.rev.as_str());
        let b_wins = match (b_carries_old, a_carries_old, a_knows_b, b_knows_a) {
            (true, _, _, _) => false,
            (false, true, _, _) => true,
            (false, false, true, false) => false,
            (false, false, false, true) => true,
            _ => match sa.at.cmp(&sb.at) {
                std::cmp::Ordering::Greater => false,
                std::cmp::Ordering::Less => true,
                std::cmp::Ordering::Equal => {
                    field.is_default(a.facts) && !field.is_default(b.facts)
                }
            },
        };
        if b_wins {
            field.copy(b.facts, &mut facts);
            *field.of_mut(&mut times) = sb.clone();
        }
    }
    (facts, times)
}

/// What one key press, or one entry in the panel's text and Keywords
/// fields, does to the meta of the frames it is aimed at.
///
/// A change carries a whole selection: every frame chosen takes it,
/// as a rating key gives every one of them the same stars.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Change {
    /// Stars, 0 for none.
    Rating(u8),
    /// A rating key with the setting that makes it a toggle on: these
    /// stars, or none when every frame has them ([`Change::settled`]).
    RatingToggle(u8),
    Flag(Flag),
    /// A label key, which is a toggle: see [`Change::settled`].
    Label(Label),
    /// Keywords put on every frame, at the end of each one's list; a
    /// frame that has one already, in any case, keeps its own.
    AddKeywords(Vec<String>),
    /// A keyword taken off every frame, whatever its case there.
    RemoveKeyword(String),
    /// One of the frame's words (a title, a caption, a part of the
    /// location or the credit), the same on every frame; empty for none.
    Text(Text, String),
    /// The credit's copyright status, the same on every frame.
    Status(CopyrightStatus),
    /// Move the capture time by this many seconds, on top of whatever
    /// shift each frame already carries: a selection of frames from
    /// one body, some shifted before and some not, all move by the
    /// same difference. No key makes it; the shift sheet does.
    TimeShift(i64),
    /// Put each frame back to the time its camera wrote.
    ClearTimeShift,
    /// Where the frame was taken, the same on every frame: a position
    /// pasted, or none for Clear position, which withholds the camera's
    /// GPS and another tool's XMP with it ([`Place::Withheld`]). A
    /// geotag gives each frame its own, a change a frame
    /// (`frames::meta_each_into`).
    Position(Option<Position>),
}

impl Change {
    /// The change a key stands for: 1 to 5 the stars and 0 none of
    /// them, P a pick, X a reject, U neither, 6 to 9 red, yellow,
    /// green and blue.
    ///
    /// Purple has no key. Lightroom gives it none either — 0 is the
    /// rating's zero there, and taking it for the sixth label would
    /// cost the one key that clears a rating. It is in the schema
    /// and it reads back; nothing in the browser sets it yet.
    pub fn from_key(key: &str) -> Option<Change> {
        Some(match key {
            "0" => Change::Rating(0),
            "1" => Change::Rating(1),
            "2" => Change::Rating(2),
            "3" => Change::Rating(3),
            "4" => Change::Rating(4),
            "5" => Change::Rating(5),
            "6" => Change::Label(Label::Red),
            "7" => Change::Label(Label::Yellow),
            "8" => Change::Label(Label::Green),
            "9" => Change::Label(Label::Blue),
            "p" | "P" => Change::Flag(Flag::Pick),
            "x" | "X" => Change::Flag(Flag::Reject),
            "u" | "U" => Change::Flag(Flag::None),
            _ => return None,
        })
    }

    /// The change as the user's setting has the rating keys: with
    /// `clears`, a key for one star or more is a toggle, as a label's
    /// is. Every other change is itself.
    pub fn rating_key_clears(self, clears: bool) -> Change {
        match self {
            Change::Rating(stars) if clears && stars > 0 => Change::RatingToggle(stars),
            other => other,
        }
    }

    /// The same change, with a label key settled against the frames
    /// it is about to be applied to: a label key clears the label
    /// when every one of them already carries it, and sets it
    /// otherwise. A [`Change::RatingToggle`] settles the same way, to
    /// the [`Change::Rating`] it comes to.
    ///
    /// That is the rule that makes one press on a mixed selection
    /// mean something. Deciding frame by frame would leave the set
    /// half red and half bare, which is neither of the two things
    /// the press could have meant. [`Change::Rating`] and flags
    /// are not toggles: they name the value they write.
    ///
    /// Keywords and a title are settled to the form a file holds them
    /// in: trimmed, the empty ones dropped, and each keyword once.
    pub fn settled<'a>(self, frames: impl IntoIterator<Item = &'a Meta>) -> Change {
        let label = match self {
            Change::Label(label) => label,
            Change::RatingToggle(stars) => {
                let mut frames = frames.into_iter().peekable();
                let clear = frames.peek().is_some() && frames.all(|m| m.rating == stars);
                return Change::Rating(if clear { 0 } else { stars });
            }
            Change::AddKeywords(words) => {
                return Change::AddKeywords(normalize(words.iter().map(|w| keyword(w)).collect()));
            }
            Change::RemoveKeyword(word) => return Change::RemoveKeyword(keyword(&word)),
            Change::Text(field, text) => return Change::Text(field, typed(field, &text)),
            _ => return self,
        };
        if label == Label::None {
            return self;
        }
        let mut any = false;
        let all = frames.into_iter().all(|m| {
            any = true;
            m.label == label
        });
        if any && all {
            Change::Label(Label::None)
        } else {
            self
        }
    }

    /// Put this change into one frame's meta; true when it changed
    /// anything.
    pub fn apply(&self, meta: &mut Meta) -> bool {
        let before = meta.rating;
        match self {
            Change::Rating(stars) | Change::RatingToggle(stars) => {
                meta.set_rating(*stars);
                meta.rating != before
            }
            Change::Flag(flag) => std::mem::replace(&mut meta.flag, *flag) != *flag,
            Change::Label(label) => std::mem::replace(&mut meta.label, *label) != *label,
            // Each word tried, so that one already there does not
            // keep the next from going on.
            Change::AddKeywords(words) => {
                let mut moved = false;
                for word in words {
                    moved |= meta.add_keyword(word);
                }
                moved
            }
            Change::RemoveKeyword(word) => meta.remove_keyword(word),
            Change::Text(field, text) => {
                let was = meta.text(*field).to_string();
                meta.set_text(*field, text);
                meta.text(*field) != was
            }
            Change::Status(to) => std::mem::replace(&mut meta.credit.status, *to) != *to,
            Change::TimeShift(by) => {
                let was = meta.time_shift;
                meta.set_time_shift(was.saturating_add(*by));
                meta.time_shift != was
            }
            Change::ClearTimeShift => std::mem::take(&mut meta.time_shift) != 0,
            Change::Position(to) => {
                let to = Some(to.map_or(Place::Withheld, Place::At));
                std::mem::replace(&mut meta.position, to) != to
            }
        }
    }

    /// Whether this is one of the culling keys' changes, a rating, a
    /// flag or a label, rather than words typed in the panel.
    pub fn is_key(&self) -> bool {
        matches!(
            self,
            Change::Rating(_) | Change::RatingToggle(_) | Change::Flag(_) | Change::Label(_)
        )
    }
}

/// What a selection's frames say together, for the panel's text and
/// Keywords fields over all of them at once.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Shared {
    /// Every keyword on any of the frames, once whatever its case, in
    /// the order first met, with whether every frame carries it.
    pub keywords: Vec<(String, bool)>,
    /// Each of [`Text::ALL`] as they all have it, empty included;
    /// `None` when two of them differ.
    pub texts: [Option<String>; 12],
    /// The copyright status they all have; `None` when two differ.
    pub status: Option<CopyrightStatus>,
    /// The place set here they all have, none (nothing said, or
    /// withheld) included; `None` when two differ.
    pub position: Option<Option<Position>>,
}

impl Shared {
    /// The `field` they all have, or `None` when two differ.
    pub fn text(&self, field: Text) -> Option<&str> {
        self.texts[field.index()].as_deref()
    }
}

/// What `frames` say together ([`Shared`]). No frames at all share an
/// empty title and no keywords.
///
/// One pass over every frame's keywords, each counted under its
/// [`fold`]: a word is on every frame when its count is the number of
/// frames, since a frame's keywords are each once under that fold.
/// So a selection of thousands costs what reading its words does.
pub fn shared<'a>(frames: impl IntoIterator<Item = &'a Meta>) -> Shared {
    let mut seen: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
    let mut words: Vec<(String, usize)> = Vec::new();
    let mut count = 0usize;
    let mut texts: [Option<Option<Cow<'_, str>>>; 12] = Default::default();
    let mut status: Option<Option<CopyrightStatus>> = None;
    // None before the first frame; then Some of the one they share, or
    // Some(None) once two differ.
    let mut position: Option<Option<Option<Position>>> = None;
    for meta in frames {
        count += 1;
        let at = meta.position.and_then(Place::at);
        position = Some(match position {
            None => Some(at),
            Some(p) => p.filter(|p| *p == at),
        });
        let theirs = meta.credit.status;
        status = Some(status.map_or(Some(theirs), |s| s.filter(|s| *s == theirs)));
        for word in &meta.keywords {
            match seen.entry(fold(word)) {
                std::collections::hash_map::Entry::Occupied(e) => words[*e.get()].1 += 1,
                std::collections::hash_map::Entry::Vacant(e) => {
                    e.insert(words.len());
                    words.push((word.clone(), 1));
                }
            }
        }
        for field in Text::ALL {
            let slot = &mut texts[field.index()];
            let theirs = meta.text(field);
            *slot = Some(match slot.take() {
                None => Some(theirs),
                Some(t) => t.filter(|t| *t == theirs),
            });
        }
    }
    Shared {
        keywords: words
            .into_iter()
            .map(|(word, n)| (word, n == count))
            .collect(),
        texts: texts.map(|t| t.map_or(Some(String::new()), |t| t.map(Cow::into_owned))),
        status: status.unwrap_or(Some(CopyrightStatus::Unknown)),
        position: position.unwrap_or(Some(None)),
    }
}

/// A keyword under the rule that keeps two of them apart: in its
/// typed form ([`keyword`]), its case folded ([`same`]), as
/// [`Meta::add_keyword`] compares them, and nothing else, so a word met
/// here and a word on a frame agree on whether they are one.
pub fn fold(word: &str) -> String {
    keyword(word).to_lowercase()
}

/// Whether two keywords, words, or paths are one under the keywords'
/// one case rule: Unicode's lower case, so `Ä` and `ä` are one, as the
/// exports' caps (`greycard_core::exif::hierarchy`) and the index's
/// filter (`ulower`) have them.
pub fn same(a: &str, b: &str) -> bool {
    a == b || a.to_lowercase() == b.to_lowercase()
}

/// A keyword's parts, as the meta keeps a path (§72): the string split
/// at each `/` that is not escaped, `\/` within a part a slash of its
/// own and `\\` a backslash, each part trimmed and the empty ones
/// dropped. `Places/Scotland/Skye` is three parts; `AC\/DC` is one,
/// `AC/DC`. A backslash before anything else is itself.
pub fn parts(keyword: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut part = String::new();
    let mut chars = keyword.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\\' if matches!(chars.peek(), Some('/' | '\\')) => {
                part.push(chars.next().unwrap_or('\\'));
            }
            '/' => out.push(std::mem::take(&mut part)),
            c => part.push(c),
        }
    }
    out.push(part);
    out.into_iter()
        .map(|p| p.trim().to_string())
        .filter(|p| !p.is_empty())
        .collect()
}

/// Parts into one keyword as the meta keeps it: each trimmed, the empty
/// ones dropped, a `\` or a `/` within one escaped, joined with `/`.
/// [`parts`] the other way.
pub fn join_parts<S: AsRef<str>>(parts: impl IntoIterator<Item = S>) -> String {
    parts
        .into_iter()
        .map(|p| p.as_ref().trim().replace('\\', "\\\\").replace('/', "\\/"))
        .filter(|p| !p.is_empty())
        .collect::<Vec<_>>()
        .join("/")
}

/// A keyword as typed into one of our fields, in the form the meta
/// keeps: `/` makes levels, `\/` is a slash within one and `\\` a
/// backslash, the parts trimmed and the empty ones dropped.
/// `Places / Skye/` and `Places//Skye` are both `Places/Skye`. Empty for
/// nothing but space and slashes. Only what is typed is read so; a word
/// from a file is one part whatever it holds ([`literal`]).
pub fn keyword(typed: &str) -> String {
    join_parts(parts(typed))
}

/// A word from a file as one keyword of one part, whatever slashes it
/// holds: `AC/DC`, `f/2.8`, and `https://example.com` each stay a word,
/// kept escaped (`AC\/DC`).
pub fn literal(word: &str) -> String {
    join_parts([word])
}

/// A keyword as it is shown: its escapes read, so `AC\/DC` shows as
/// `AC/DC` and `Places/Skye` as itself.
pub fn shown(keyword: &str) -> String {
    let mut out = String::with_capacity(keyword.len());
    let mut chars = keyword.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\\' if matches!(chars.peek(), Some('/' | '\\')) => {
                out.push(chars.next().unwrap_or('\\'));
            }
            c => out.push(c),
        }
    }
    out
}

/// The flat words of a keyword list, as `dc:subject` and every tool
/// that knows no hierarchy want them: each part of each keyword, the
/// ancestors as well as the leaf, its escapes read, once each under
/// [`fold`]'s case rule, in the order first met. `Places/Scotland/Skye`
/// and `AC\/DC` are `Places`, `Scotland`, `Skye`, and `AC/DC`.
pub fn flat_words(keywords: &[String]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for word in keywords.iter().flat_map(|k| parts(k)) {
        if !out.iter().any(|w| same(w, &word)) {
            out.push(word);
        }
    }
    out
}

/// Whether a keyword list needs its paths written beside the flat
/// words: a keyword with a parent, or a part holding a slash of its
/// own, which `dc:subject` alone cannot tell from a path.
pub fn has_paths(keywords: &[String]) -> bool {
    keywords.iter().any(|k| {
        let p = parts(k);
        p.len() > 1 || p.iter().any(|part| part.contains('/'))
    })
}

/// The keywords as Lightroom keeps their paths (`lr:hierarchicalSubject`):
/// none unless [`has_paths`], so a list of plain words is written as it
/// always was; and then every keyword, in the keywords' order, its
/// parts joined with `|` and a plain word as itself. The plain words go
/// in too so the list reads back whole and in order: a plain word that
/// is also a part of a path would otherwise read as implied by it. An
/// ancestor is not an entry of its own unless it is a keyword of its
/// own. Once each under [`same`]'s case rule. A part holding `|` is
/// written as it is, and read back by matching the entry against the
/// flat words, which hold the part whole (`Music|A|B` beside `A|B`); a
/// part with a `|` whose pieces are also words of their own reads back
/// split there (`crate::xmp`'s reader, in greycard-edit-io).
pub fn lightroom_paths(keywords: &[String]) -> Vec<String> {
    if !has_paths(keywords) {
        return Vec::new();
    }
    let mut out: Vec<String> = Vec::new();
    for keyword in keywords {
        let entry = parts(keyword).join("|");
        if !entry.is_empty() && !out.iter().any(|e| same(e, &entry)) {
            out.push(entry);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Two programs' keywords made of the same list: words and whole
    /// paths alike, what either added is there and what either took off is
    /// not, and only a word both changed is chosen for, by name.
    #[test]
    fn keywords_changed_on_both_sides_are_merged_by_word() {
        let words = |w: &[&str]| w.iter().map(|w| w.to_string()).collect::<Vec<_>>();
        let base = ["harbor", "Places/Skye", "Sea"];
        for (ours, theirs, want, chosen) in [
            // One each.
            (
                &["harbor", "Places/Skye", "Sea", "fog"][..],
                &["harbor", "Places/Skye", "Sea", "dawn", "Places/Mull"][..],
                &["harbor", "Places/Skye", "Sea", "fog", "dawn", "Places/Mull"][..],
                &[][..],
            ),
            // One off on each, one on.
            (
                &["Places/Skye", "Sea", "fog"],
                &["harbor", "Sea"],
                &["Sea", "fog"],
                &[],
            ),
            // The same on both, in two cases; the case alone changed there.
            (
                &["harbor", "Places/Skye", "Sea", "Fog"],
                &["harbor", "Places/Skye", "sea", "fog"],
                &["harbor", "Places/Skye", "sea", "Fog"],
                &["\"Fog\" in our case"],
            ),
            // Taken off by one, its case changed by the other.
            (
                &["harbor", "Places/Skye", "SEA"],
                &["harbor"],
                &["harbor"],
                &["\"SEA\" taken off"],
            ),
            (
                &["harbor", "fog"],
                &["harbor", "places/skye"],
                &["harbor", "fog"],
                &["\"places/skye\" taken off"],
            ),
            // Only theirs changed: theirs, in their order. Only ours: ours.
            (&base, &["Sea", "harbor"], &["Sea", "harbor"], &[]),
            (&["Sea", "harbor"], &base, &["Sea", "harbor"], &[]),
        ] {
            let meta = |w: &[&str]| Meta {
                keywords: words(w),
                ..Meta::default()
            };
            let (merged, said) = meta(ours).rebased(&meta(&base), &meta(theirs));
            assert_eq!(merged.keywords, want, "{ours:?} {theirs:?}");
            assert_eq!(said.words, chosen, "{ours:?} {theirs:?}");
            assert!(said.both.is_empty());
        }
    }

    /// [`normalize`] as it was before the set: every word against
    /// every kept one.
    fn normalize_pairwise(words: Vec<String>) -> Vec<String> {
        let mut out: Vec<String> = Vec::with_capacity(words.len());
        for word in words {
            let word = word.trim();
            if word.is_empty() || out.iter().any(|k| same(k, word)) {
                continue;
            }
            out.push(word.to_string());
        }
        out
    }

    /// A small deterministic generator, so the lists are the same on
    /// every run.
    struct Rng(u64);

    impl Rng {
        fn below(&mut self, n: usize) -> usize {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            (self.0 % n as u64) as usize
        }
    }

    /// Pieces whose case forms collide in every way we know of: plain
    /// ASCII, ß, the dotted and dotless i, the final sigma, bars,
    /// slashes, escapes, padding, and nothing at all.
    const PIECES: &[&str] = &[
        "Sunset",
        "sunset",
        "SUNSET",
        "Straße",
        "STRASSE",
        "strasse",
        "straße",
        "İstanbul",
        "i̇stanbul",
        "istanbul",
        "ISTANBUL",
        "ıI",
        "ΟΔΟΣ",
        "οδος",
        "οδοσ",
        "Οδός",
        "a|b",
        "A|B",
        "a | b",
        "AC\\/DC",
        "ac\\/dc",
        "x/y",
        "X / y",
        " ",
        "",
        "\t",
        "  pad  ",
        "Pad",
        "Places",
        "places",
        "Skye",
        "SKYE",
    ];

    fn generated(rng: &mut Rng, len: usize) -> Vec<String> {
        (0..len)
            .map(|_| {
                let levels = 1 + rng.below(4);
                let parts: Vec<&str> = (0..levels)
                    .map(|_| PIECES[rng.below(PIECES.len())])
                    .collect();
                let sep = [" / ", "/", "|"][rng.below(3)];
                parts.join(sep)
            })
            .collect()
    }

    /// The set keeps exactly what the pairwise scan kept: the same
    /// words, in the same order, each in the spelling met first.
    #[test]
    fn normalize_keeps_what_the_pairwise_scan_kept() {
        let mut rng = Rng(0x9E37_79B9_7F4A_7C15);
        for round in 0..4000 {
            let len = rng.below(40);
            let words = generated(&mut rng, len);
            assert_eq!(
                normalize(words.clone()),
                normalize_pairwise(words.clone()),
                "round {round}: {words:?}"
            );
        }
    }

    /// A list of two hundred thousand words, more than any real file
    /// holds, normalizes: the pairwise scan took minutes at a tenth of
    /// that.
    #[test]
    fn normalize_reads_a_huge_list() {
        let words: Vec<String> = (0..200_000)
            .map(|n| {
                if n % 3 == 0 {
                    format!("Word {n}")
                } else {
                    format!("word {}", n - n % 3)
                }
            })
            .collect();
        let out = normalize(words);
        assert_eq!(out.len(), 200_000 / 3 + 1);
        assert_eq!(out[1], "Word 3");
    }

    /// The browser's badges are drawn from these numbers in
    /// `app.slint`, so they are part of the meta's contract and not
    /// the enum's declaration order.
    #[test]
    fn the_badges_number_the_flags_and_the_labels() {
        assert_eq!(Flag::None.code(), 0);
        assert_eq!(Flag::Pick.code(), 1);
        assert_eq!(Flag::Reject.code(), 2);
        assert_eq!(Label::None.code(), 0);
        assert_eq!(Label::Red.code(), 1);
        assert_eq!(Label::Yellow.code(), 2);
        assert_eq!(Label::Green.code(), 3);
        assert_eq!(Label::Blue.code(), 4);
        assert_eq!(Label::Purple.code(), 5);
        // Nothing is nothing for both, and the rest are distinct.
        let codes: Vec<i32> = Label::ALL.iter().map(|l| l.code()).collect();
        let mut sorted = codes.clone();
        sorted.sort_unstable();
        sorted.dedup();
        assert_eq!(sorted.len(), codes.len(), "{codes:?}");
    }

    fn words(list: &[&str]) -> Vec<String> {
        list.iter().map(|w| w.to_string()).collect()
    }

    #[test]
    fn a_path_splits_and_joins_with_its_parts_trimmed() {
        assert_eq!(
            parts(" Places / Scotland//Skye/ "),
            ["Places", "Scotland", "Skye"]
        );
        assert_eq!(parts("Sea"), ["Sea"]);
        assert!(parts(" / ").is_empty());
        assert_eq!(parts(r"Music/AC\/DC"), ["Music", "AC/DC"]);
        assert_eq!(parts(r"a\\/b"), [r"a\", "b"]);
        assert_eq!(parts(r"a\b|c"), [r"a\b|c"]);
        assert_eq!(join_parts([" Places", "", "Skye "]), "Places/Skye");
        assert_eq!(join_parts(["Music", "AC/DC", r"a\b"]), r"Music/AC\/DC/a\\b");
        for k in [r"Music/AC\/DC", r"x\\y/z", "Sea"] {
            assert_eq!(join_parts(parts(k)), k);
        }
        assert_eq!(shown(r"Music/AC\/DC"), "Music/AC/DC");
        assert_eq!(literal("https://example.com"), r"https:\/\/example.com");
        assert_eq!(
            parts(&literal("https://example.com")),
            ["https://example.com"]
        );
    }

    #[test]
    fn a_keyword_is_kept_in_one_form_whatever_was_typed() {
        for typed in [
            "Places/Skye",
            "Places//Skye",
            " Places / Skye ",
            "Places/Skye/",
            "/Places/Skye",
        ] {
            assert_eq!(keyword(typed), "Places/Skye", "{typed:?}");
        }
        assert_eq!(keyword("  Sea "), "Sea");
        assert_eq!(keyword(r"AC\/DC"), r"AC\/DC");
        assert_eq!(keyword("A|B"), "A|B", "only a slash makes levels");
        assert_eq!(keyword(" / "), "");
        let mut meta = Meta::default();
        assert!(meta.add_keyword(" Places / Skye "));
        assert!(!meta.add_keyword("PLACES//skye"));
        assert!(meta.add_keyword(r"AC\/DC"));
        assert!(meta.add_keyword(" Places / Mull/ "));
        assert_eq!(meta.keywords, ["Places/Skye", r"AC\/DC", "Places/Mull"]);
        assert!(meta.remove_keyword("places // mull"));
        assert!(!meta.remove_keyword("AC/DC"), "a path, not the word");
        assert!(meta.remove_keyword(r"ac\/dc"));
        assert_eq!(meta.keywords, ["Places/Skye"]);
        // A batch's words are settled to the same form.
        let settled = Change::RemoveKeyword(" Places / Skye ".into()).settled(std::iter::empty());
        assert_eq!(settled, Change::RemoveKeyword("Places/Skye".into()));
        let settled =
            Change::AddKeywords(words(&["a / b", "A/B", "c"])).settled(std::iter::empty());
        assert_eq!(settled, Change::AddKeywords(words(&["a/b", "c"])));
        assert_eq!(fold(" Places / SKYE "), fold("places/skye"));
        // What a file held is kept as it was: only trimmed.
        let mut meta = Meta::default();
        meta.set_keywords(words(&[" Places / Skye ", "AC/DC", "ac/dc"]));
        assert_eq!(meta.keywords, ["Places / Skye", "AC/DC"]);
        let json = r#"{"keywords":["Places//Skye","f/2.8 "]}"#;
        let read: Meta = serde_json::from_str(json).unwrap();
        assert_eq!(read.keywords, ["Places//Skye", "f/2.8"]);
    }

    #[test]
    fn flat_words_are_every_part_once_whatever_its_case() {
        let keywords = words(&[
            "Places/Scotland/Skye",
            "Sea",
            "places/Wales",
            "SKYE",
            r"AC\/DC",
        ]);
        assert_eq!(
            flat_words(&keywords),
            ["Places", "Scotland", "Skye", "Sea", "Wales", "AC/DC"]
        );
        // A keyword with no parent is its own one word.
        assert_eq!(flat_words(&words(&["Sea"])), ["Sea"]);
    }

    #[test]
    fn lightroom_paths_are_every_keyword_once_one_has_a_parent() {
        let keywords = words(&["Sea", "Places/Scotland/Skye", "places/scotland/skye"]);
        assert_eq!(lightroom_paths(&keywords), ["Sea", "Places|Scotland|Skye"]);
        let keywords = words(&["Places", "Places/Skye"]);
        assert_eq!(lightroom_paths(&keywords), ["Places", "Places|Skye"]);
        // A slash within a word needs the paths too, or the flat word
        // could not be told from a path.
        assert_eq!(
            lightroom_paths(&words(&[r"AC\/DC", "Sea"])),
            ["AC/DC", "Sea"]
        );
        // With no parent anywhere, none: plain words are written as
        // they always were.
        assert!(lightroom_paths(&words(&["Sea", "Rocks"])).is_empty());
    }

    #[test]
    fn the_default_meta_says_nothing() {
        let meta = Meta::default();
        assert!(meta.is_empty());
        assert_eq!(meta.rating, 0);
        assert_eq!(meta.flag, Flag::None);
        assert_eq!(meta.label, Label::None);
        assert!(meta.keywords.is_empty());
        assert!(meta.title.is_empty() && meta.caption.is_empty());
    }

    #[test]
    fn meta_round_trips_through_json() {
        let mut meta = Meta {
            rating: 4,
            flag: Flag::Pick,
            label: Label::Yellow,
            title: "Low tide".into(),
            caption: "Third of the morning's set.".into(),
            ..Meta::default()
        };
        meta.set_keywords(vec!["Sea".into(), "Rocks".into()]);
        let json = serde_json::to_string(&meta).unwrap();
        assert_eq!(serde_json::from_str::<Meta>(&json).unwrap(), meta);
        // The words on the wire are the words a person would write.
        assert!(json.contains(r#""flag":"pick""#), "{json}");
        assert!(json.contains(r#""label":"yellow""#), "{json}");
    }

    #[test]
    fn a_meta_with_fields_missing_reads_as_the_default() {
        let meta: Meta = serde_json::from_str(r#"{"rating":3}"#).unwrap();
        assert_eq!(meta.rating, 3);
        assert_eq!(meta.flag, Flag::None);
        assert_eq!(meta.label, Label::None);
        assert_eq!(Meta::default(), serde_json::from_str("{}").unwrap());
    }

    #[test]
    fn keywords_are_ordered_and_each_one_is_there_once() {
        let mut meta = Meta::default();
        assert!(meta.add_keyword("sea"));
        assert!(meta.add_keyword("rocks"));
        assert!(!meta.add_keyword("Sea"));
        assert!(!meta.add_keyword("  "));
        assert_eq!(meta.keywords, ["sea", "rocks"]);
        assert!(meta.remove_keyword("SEA"));
        assert!(!meta.remove_keyword("sea"));
        assert_eq!(meta.keywords, ["rocks"]);
        // A file edited by hand is tidied on the way in.
        let meta: Meta =
            serde_json::from_str(r#"{"keywords":[" sea ","sea","","Sea","rocks"]}"#).unwrap();
        assert_eq!(meta.keywords, ["sea", "rocks"]);
    }

    #[test]
    fn a_rating_is_held_to_five_stars() {
        let mut meta = Meta::default();
        meta.set_rating(9);
        assert_eq!(meta.rating, STARS);
        // And from a file, whatever is written there.
        let stars = |json: &str| serde_json::from_str::<Meta>(json).unwrap().rating;
        assert_eq!(stars(r#"{"rating":200}"#), STARS);
        assert_eq!(stars(r#"{"rating":100000}"#), STARS);
        assert_eq!(stars(r#"{"rating":3}"#), 3);
        assert_eq!(stars(r#"{"rating":-1}"#), 0);
        assert_eq!(stars(r#"{"rating":"four"}"#), 0);
    }

    #[test]
    fn a_value_this_build_cannot_read_costs_that_field_and_nothing_else() {
        // A later build's sixth label, a flag spelled by hand, a
        // keyword list that is one word: the field defaults, the rest
        // of the section stands, and the read does not fail.
        let meta: Meta = serde_json::from_str(
            r#"{"label":"grey","flag":"picked","keywords":"sea","rating":4,"title":"Low tide"}"#,
        )
        .unwrap();
        assert_eq!(meta.label, Label::None);
        assert_eq!(meta.flag, Flag::None);
        assert!(meta.keywords.is_empty());
        assert_eq!(meta.rating, 4);
        assert_eq!(meta.title, "Low tide");
        // A title that is not words, and a whole section that is not
        // a section: an empty meta, not an error.
        let meta: Meta = serde_json::from_str(r#"{"title":7,"caption":[]}"#).unwrap();
        assert!(meta.is_empty());
        assert_eq!(
            loose_meta(&mut serde_json::Deserializer::from_str("42")).unwrap(),
            Meta::default()
        );
        let nested: Meta =
            loose_meta(&mut serde_json::Deserializer::from_str(r#"{"rating":2}"#)).unwrap();
        assert_eq!(nested.rating, 2);
    }

    #[test]
    fn the_keys_are_the_ones_a_culler_knows() {
        assert_eq!(Change::from_key("3"), Some(Change::Rating(3)));
        assert_eq!(Change::from_key("0"), Some(Change::Rating(0)));
        assert_eq!(Change::from_key("P"), Some(Change::Flag(Flag::Pick)));
        assert_eq!(Change::from_key("x"), Some(Change::Flag(Flag::Reject)));
        assert_eq!(Change::from_key("u"), Some(Change::Flag(Flag::None)));
        assert_eq!(Change::from_key("6"), Some(Change::Label(Label::Red)));
        assert_eq!(Change::from_key("9"), Some(Change::Label(Label::Blue)));
        assert_eq!(Change::from_key("g"), None);
        assert_eq!(Change::from_key(""), None);
    }

    #[test]
    fn a_change_writes_the_value_its_key_names() {
        let mut meta = Meta::default();
        assert!(Change::Rating(4).apply(&mut meta));
        assert_eq!(meta.rating, 4);
        assert!(!Change::Rating(4).apply(&mut meta));
        assert!(Change::Rating(0).apply(&mut meta));
        assert!(Change::Flag(Flag::Reject).apply(&mut meta));
        assert_eq!(meta.flag, Flag::Reject);
        assert!(Change::Flag(Flag::None).apply(&mut meta));
        // The stars and the flag are not each other's business.
        meta.rating = 2;
        Change::Flag(Flag::Pick).apply(&mut meta);
        assert_eq!(meta.rating, 2);
    }

    #[test]
    fn a_time_shift_is_kept_beside_the_rating_and_left_out_when_zero() {
        let mut meta = Meta {
            rating: 3,
            ..Meta::default()
        };
        // Zero is the camera's own time, and is not written.
        let json = serde_json::to_string(&meta).unwrap();
        assert!(!json.contains("time_shift"), "{json}");
        meta.set_time_shift(300);
        assert!(!meta.is_empty());
        let json = serde_json::to_string(&meta).unwrap();
        assert!(json.contains(r#""time_shift":300"#), "{json}");
        assert_eq!(serde_json::from_str::<Meta>(&json).unwrap(), meta);
        // Read loosely and held to the limit, as the rating is.
        let shift = |json: &str| serde_json::from_str::<Meta>(json).unwrap().time_shift;
        assert_eq!(shift(r#"{"time_shift":-90}"#), -90);
        assert_eq!(shift(r#"{"time_shift":"five minutes"}"#), 0);
        assert_eq!(shift(r#"{"time_shift":1e300}"#), 0);
        assert_eq!(shift(r#"{"time_shift":9223372036854775807}"#), SHIFT_LIMIT);
        assert_eq!(shift(r#"{"rating":2}"#), 0);
        meta.set_time_shift(i64::MIN);
        assert_eq!(meta.time_shift, -SHIFT_LIMIT);
    }

    #[test]
    fn a_time_shift_adds_to_what_each_frame_carries_and_a_clear_takes_it_off() {
        let mut slow = Meta::default();
        let mut moved = Meta {
            time_shift: 60,
            rating: 4,
            ..Meta::default()
        };
        assert!(Change::TimeShift(300).apply(&mut slow));
        assert!(Change::TimeShift(300).apply(&mut moved));
        assert_eq!((slow.time_shift, moved.time_shift), (300, 360));
        assert!(!Change::TimeShift(0).apply(&mut slow));
        assert!(Change::TimeShift(-300).apply(&mut slow));
        assert_eq!(slow.time_shift, 0);
        // A clear is the camera's time again, and nothing else moves.
        assert!(Change::ClearTimeShift.apply(&mut moved));
        assert_eq!((moved.time_shift, moved.rating), (0, 4));
        assert!(!Change::ClearTimeShift.apply(&mut moved));
        // Not a toggle, and not a key: the culling pass does not move
        // on after it.
        let all = [moved.clone()];
        assert_eq!(
            Change::TimeShift(5).settled(all.iter()),
            Change::TimeShift(5)
        );
        assert!(!Change::TimeShift(5).is_key() && !Change::ClearTimeShift.is_key());
        assert!(Change::Rating(1).is_key() && Change::Label(Label::Red).is_key());
        assert!(Change::Flag(Flag::Pick).is_key());
    }

    #[test]
    fn two_copies_join_the_time_shift_as_a_field_of_its_own() {
        // One copy shifted the frame, the other rated it: both stand.
        let shifted = Facts {
            meta: Meta {
                time_shift: 300,
                ..Meta::default()
            },
            turn: 0,
        };
        let rated = Facts {
            meta: Meta {
                rating: 4,
                ..Meta::default()
            },
            turn: 0,
        };
        let mut a_times = Times::default();
        a_times.stamp(&Facts::default(), &shifted, 200, "aa");
        let mut b_times = Times::default();
        b_times.stamp(&Facts::default(), &rated, 100, "bb");
        assert_eq!(a_times.time_shift.at, 200);
        assert!(b_times.time_shift.is_unset());
        let (joined, _) = join(
            Side {
                facts: &shifted,
                times: &a_times,
                knows: &[],
            },
            Side {
                facts: &rated,
                times: &b_times,
                knows: &[],
            },
        );
        assert_eq!((joined.meta.time_shift, joined.meta.rating), (300, 4));
        assert!(!Field::TimeShift.same(&shifted, &rated));
    }

    #[test]
    fn a_position_is_written_to_seven_places_and_left_out_when_none() {
        let mut meta = Meta::default();
        let json = serde_json::to_string(&meta).unwrap();
        assert!(!json.contains("position"), "{json}");
        meta.position = Position::new(50.829_612_4, -0.857_104, Some(3.2)).map(Place::At);
        assert!(!meta.is_empty());
        let json = serde_json::to_string(&meta).unwrap();
        assert!(
            json.contains(r#""position":{"lat":50.8296124,"lon":-0.857104,"alt":3.2}"#),
            "{json}"
        );
        assert_eq!(serde_json::from_str::<Meta>(&json).unwrap(), meta);
        // No altitude is none written.
        meta.position = Position::new(-33.856_784, 151.215_297, None).map(Place::At);
        let json = serde_json::to_string(&meta).unwrap();
        assert!(
            json.contains(r#""position":{"lat":-33.856784,"lon":151.215297}"#),
            "{json}"
        );
        assert_eq!(serde_json::from_str::<Meta>(&json).unwrap(), meta);
        // Withheld is its word, and reads back as itself.
        meta.position = Some(Place::Withheld);
        let json = serde_json::to_string(&meta).unwrap();
        assert!(json.contains(r#""position":"withheld""#), "{json}");
        assert_eq!(serde_json::from_str::<Meta>(&json).unwrap(), meta);
    }

    #[test]
    fn a_position_is_read_loosely_and_held_to_the_globe() {
        let at = |json: &str| {
            serde_json::from_str::<Meta>(json)
                .unwrap()
                .position
                .and_then(Place::at)
        };
        assert_eq!(
            at(r#"{"position":{"lat":1.5,"lon":2.5,"alt":-10}}"#),
            Position::new(1.5, 2.5, Some(-10.0))
        );
        // Off the globe, or not numbers, is no position, and nothing
        // else moves.
        for bad in [
            r#"{"rating":2,"position":{"lat":91,"lon":0}}"#,
            r#"{"rating":2,"position":{"lat":0,"lon":-180.5}}"#,
            r#"{"rating":2,"position":{"lat":"north","lon":0}}"#,
            r#"{"rating":2,"position":{"lon":0}}"#,
            r#"{"rating":2,"position":"50.8,-0.85"}"#,
            r#"{"rating":2,"position":"hidden"}"#,
        ] {
            let meta: Meta = serde_json::from_str(bad).unwrap();
            assert_eq!((meta.position, meta.rating), (None, 2), "{bad}");
        }
        // An altitude that is not one is none, the place kept.
        let p = at(r#"{"position":{"lat":1,"lon":2,"alt":"high"}}"#).unwrap();
        assert_eq!((p.lat(), p.lon(), p.alt()), (1.0, 2.0, None));
        let p = at(r#"{"position":{"lat":1,"lon":2,"alt":1e12}}"#).unwrap();
        assert_eq!(p.alt(), None);
        // The poles and the date line are on it.
        assert!(Position::new(90.0, 180.0, None).is_some());
        assert!(Position::new(-90.0, -180.0, None).is_some());
        assert!(Position::new(f64::NAN, 0.0, None).is_none());
    }

    #[test]
    fn a_position_goes_to_a_gps_directory_and_back_as_itself() {
        let p = Position::new(-33.856784, 151.215297, Some(-2.5)).unwrap();
        let g = greycard_core::exif::Position::from(p);
        assert_eq!(
            (g.latitude(), g.longitude(), g.altitude()),
            (-33.856784, 151.215297, Some(-2.5))
        );
        assert_eq!(Position::from(g), p);
    }

    /// A position set, pasted or cleared over a selection: each frame
    /// takes the same one, a frame that has it already does not move,
    /// and nothing else of the meta does; a clear withholds, so the
    /// camera's GPS does not stand in. Not a key, and not settled.
    #[test]
    fn a_position_change_sets_or_clears_it_and_nothing_else() {
        let here = Position::new(50.829612, -0.857104, Some(3.2));
        let mut meta = Meta {
            rating: 3,
            ..Meta::default()
        };
        assert!(Change::Position(here).apply(&mut meta));
        assert_eq!((meta.position, meta.rating), (here.map(Place::At), 3));
        assert!(!Change::Position(here).apply(&mut meta));
        assert!(Change::Position(None).apply(&mut meta));
        assert_eq!(meta.position, Some(Place::Withheld));
        assert!(!Change::Position(None).apply(&mut meta));
        // A frame with nothing said here is withheld by a clear too.
        let mut plain = Meta::default();
        assert!(Change::Position(None).apply(&mut plain));
        assert_eq!(plain.position, Some(Place::Withheld));
        let change = Change::Position(here);
        assert_eq!(change.clone().settled([&meta]), change);
        assert!(!change.is_key());
    }

    /// Over a selection, the place every frame has, none (nothing said
    /// or withheld) included; none at all when two differ.
    #[test]
    fn a_selection_shares_its_position_or_says_it_is_mixed() {
        let here = Position::new(1.0, 2.0, None);
        let at = |position| Meta {
            position,
            ..Meta::default()
        };
        let (a, b, none) = (at(here.map(Place::At)), at(here.map(Place::At)), at(None));
        let withheld = at(Some(Place::Withheld));
        assert_eq!(shared([&a, &b]).position, Some(here));
        assert_eq!(shared([&none, &none]).position, Some(None));
        assert_eq!(shared([&none, &withheld]).position, Some(None));
        assert_eq!(shared([&a, &none]).position, None);
        assert_eq!(shared(std::iter::empty::<&Meta>()).position, Some(None));
    }

    /// A position in words: six places of each angle, and the altitude
    /// in metres to a tenth when it has one.
    #[test]
    fn a_position_reads_as_its_angles_and_its_altitude() {
        let p = |lat, lon, alt| Position::new(lat, lon, alt).unwrap().to_string();
        assert_eq!(p(50.829612, -0.857104, None), "50.829612, -0.857104");
        assert_eq!(
            p(-33.5, 151.25, Some(-2.3)),
            "-33.500000, 151.250000, -2.3 m"
        );
        assert_eq!(p(0.0, 0.0, Some(3.0)), "0.000000, 0.000000, 3.0 m");
    }

    #[test]
    fn two_copies_join_the_position_as_a_field_of_its_own() {
        let placed = Facts {
            meta: Meta {
                position: Position::new(1.0, 2.0, None).map(Place::At),
                ..Meta::default()
            },
            turn: 0,
        };
        let rated = Facts {
            meta: Meta {
                rating: 4,
                ..Meta::default()
            },
            turn: 0,
        };
        let mut a_times = Times::default();
        a_times.stamp(&Facts::default(), &placed, 200, "aa");
        let mut b_times = Times::default();
        b_times.stamp(&Facts::default(), &rated, 100, "bb");
        assert_eq!(a_times.position.at, 200);
        assert!(b_times.position.is_unset());
        let (joined, times) = join(
            Side {
                facts: &placed,
                times: &a_times,
                knows: &[],
            },
            Side {
                facts: &rated,
                times: &b_times,
                knows: &[],
            },
        );
        assert_eq!(joined.meta.position, placed.meta.position);
        assert_eq!(joined.meta.rating, 4);
        assert_eq!(times.position.at, 200);
        assert!(!Field::Position.same(&placed, &rated));
        let json = serde_json::to_string(&times).unwrap();
        assert!(json.contains(r#""position":"200 aa "#), "{json}");
    }

    #[test]
    fn a_label_key_clears_the_label_the_whole_selection_carries() {
        let red = Meta {
            label: Label::Red,
            ..Meta::default()
        };
        let bare = Meta::default();
        // All red already: the press takes it off.
        let all_red = [red.clone(), red.clone()];
        assert_eq!(
            Change::Label(Label::Red).settled(all_red.iter()),
            Change::Label(Label::None)
        );
        // Mixed, or all some other label: the press puts it on.
        let mixed = [red.clone(), bare.clone()];
        assert_eq!(
            Change::Label(Label::Red).settled(mixed.iter()),
            Change::Label(Label::Red)
        );
        assert_eq!(
            Change::Label(Label::Blue).settled(all_red.iter()),
            Change::Label(Label::Blue)
        );
        // An empty selection settles to itself, and a rating key is
        // never a toggle.
        assert_eq!(
            Change::Label(Label::Red).settled(std::iter::empty()),
            Change::Label(Label::Red)
        );
        assert_eq!(Change::Rating(0).settled(all_red.iter()), Change::Rating(0));
    }

    #[test]
    fn a_rating_toggle_clears_the_stars_the_whole_selection_has() {
        let rated = |rating| Meta {
            rating,
            ..Meta::default()
        };
        let three = [rated(3), rated(3)];
        let mixed = [rated(3), rated(1)];
        let press = Change::RatingToggle(3);
        assert_eq!(press.clone().settled(three.iter()), Change::Rating(0));
        assert_eq!(press.clone().settled(mixed.iter()), Change::Rating(3));
        assert_eq!(
            Change::RatingToggle(4).settled(three.iter()),
            Change::Rating(4)
        );
        assert_eq!(press.clone().settled(std::iter::empty()), Change::Rating(3));
        assert!(press.is_key());
        // Only a rating of one star or more becomes one, and only when
        // asked for.
        assert_eq!(Change::Rating(3).rating_key_clears(true), press);
        assert_eq!(
            Change::Rating(3).rating_key_clears(false),
            Change::Rating(3)
        );
        assert_eq!(Change::Rating(0).rating_key_clears(true), Change::Rating(0));
        let red = Change::Label(Label::Red);
        assert_eq!(red.clone().rating_key_clears(true), red);
        // Without it, a rating names the value it writes.
        assert_eq!(Change::Rating(3).settled(three.iter()), Change::Rating(3));
    }

    /// The panel's words: keywords go on at the end and once whatever
    /// their case, come off whatever their case, and a title is
    /// trimmed; each says whether it moved the frame.
    #[test]
    fn typed_words_go_on_and_come_off_as_a_file_holds_them() {
        let mut meta = Meta::default();
        meta.set_keywords(vec!["Harbor".into()]);
        let add = Change::AddKeywords(vec![
            " sea ".into(),
            "SEA".into(),
            "harbor".into(),
            "".into(),
        ])
        .settled(std::iter::empty());
        assert_eq!(
            add,
            Change::AddKeywords(vec!["sea".into(), "harbor".into()])
        );
        assert!(add.apply(&mut meta));
        assert_eq!(
            meta.keywords,
            ["Harbor", "sea"],
            "the frame's own spelling kept"
        );
        assert!(!add.apply(&mut meta), "nothing new the second time");

        assert!(Change::RemoveKeyword("HARBOR".into()).apply(&mut meta));
        assert_eq!(meta.keywords, ["sea"]);
        assert!(!Change::RemoveKeyword("harbor".into()).apply(&mut meta));

        let title = Change::Text(Text::Title, "  Evening tide ".into()).settled(std::iter::empty());
        assert_eq!(title, Change::Text(Text::Title, "Evening tide".into()));
        assert!(title.apply(&mut meta));
        assert_eq!(meta.title, "Evening tide");
        assert!(!title.apply(&mut meta));
        assert!(Change::Text(Text::Title, String::new()).apply(&mut meta));
        assert_eq!(meta.title, "");

        // Only the culling keys' changes are keys.
        assert!(Change::Rating(3).is_key() && Change::Label(Label::Red).is_key());
        assert!(!add.is_key() && !title.is_key());
    }

    /// A selection's keywords are the union, each marked for whether
    /// every frame has it, and its title is the one they share or
    /// none when two differ.
    #[test]
    fn a_selection_shares_the_union_of_its_keywords_and_a_title_or_none() {
        let frame = |words: &[&str], title: &str| {
            let mut m = Meta::default();
            m.set_keywords(words.iter().map(|w| w.to_string()).collect());
            m.set_title(title);
            m
        };
        let frames = [
            frame(&["Harbor", "sea"], "Dusk"),
            frame(&["harbor", "boat"], "Dusk"),
        ];
        let s = shared(frames.iter());
        assert_eq!(
            s.keywords,
            vec![
                ("Harbor".to_string(), true),
                ("sea".to_string(), false),
                ("boat".to_string(), false)
            ]
        );
        assert_eq!(s.text(Text::Title), Some("Dusk"));
        assert_eq!(s.text(Text::City), Some(""), "none on either is shared");

        let mut frames = [frame(&[], "Dusk"), frame(&[], "")];
        assert_eq!(shared(frames.iter()).text(Text::Title), None, "mixed");
        frames[0].set_text(Text::City, "Oslo");
        frames[1].set_text(Text::City, "Oslo");
        frames[1].set_text(Text::Country, "Norway");
        let s = shared(frames.iter());
        assert_eq!(s.text(Text::City), Some("Oslo"));
        assert_eq!(s.text(Text::Country), None);
        assert_eq!(
            shared(std::iter::empty()),
            Shared {
                keywords: Vec::new(),
                texts: std::array::from_fn(|_| Some(String::new())),
                status: Some(CopyrightStatus::Unknown),
                position: Some(None),
            }
        );
    }

    /// The credit's fields are typed as the other words are: the
    /// creators in one field, a semicolon between them, each once; and
    /// frames that differ share neither the text nor the status.
    #[test]
    fn the_credit_is_typed_and_shared_as_the_other_words() {
        let mut m = Meta::default();
        for field in Text::ALL.into_iter().filter(|f| f.is_credit()) {
            assert!(Change::Text(field, format!(" {field:?}\t")).apply(&mut m));
            assert_eq!(m.text(field), format!("{field:?}"));
            assert!(!Change::Text(field, format!("{field:?}")).apply(&mut m));
        }
        m.set_text(Text::Author, "Åsa;Jo ; åsa;");
        assert_eq!(m.credit.creator, ["Åsa", "Jo"]);
        assert_eq!(m.text(Text::Author), "Åsa; Jo");
        m.set_text(Text::UsageTerms, "One use\r\nonly");
        assert_eq!(m.credit.usage_terms, "One use\nonly");
        assert!(Change::Status(CopyrightStatus::Copyrighted).apply(&mut m));

        let same = shared([&m, &m]);
        assert_eq!(same.text(Text::Author), Some("Åsa; Jo"));
        assert_eq!(same.status, Some(CopyrightStatus::Copyrighted));
        let mixed = shared([&m, &Meta::default()]);
        assert_eq!(mixed.text(Text::Author), None);
        assert_eq!(mixed.status, None);
        m.set_text(Text::Author, "");
        assert!(m.credit.creator.is_empty());
    }

    /// The location's four are kept beside the title and the caption,
    /// read loosely and trimmed as they are, and left out of the file
    /// when empty, so a meta that says none writes as it did before
    /// they were added.
    #[test]
    fn the_location_is_kept_and_left_out_when_empty() {
        let meta = Meta {
            rating: 2,
            title: "Low tide".into(),
            ..Meta::default()
        };
        let json = serde_json::to_string(&meta).unwrap();
        assert_eq!(
            json,
            r#"{"rating":2,"flag":"none","label":"none","keywords":[],"title":"Low tide","caption":""}"#
        );
        let mut meta = meta;
        meta.set_text(Text::Sublocation, " Aker Brygge ");
        meta.set_text(Text::City, "Oslo");
        meta.set_text(Text::State, "Oslo");
        meta.set_text(Text::Country, "Norge & \"Noreg\" <NO>");
        let json = serde_json::to_string(&meta).unwrap();
        assert!(json.contains(r#""sublocation":"Aker Brygge""#), "{json}");
        let back: Meta = serde_json::from_str(&json).unwrap();
        assert_eq!(back, meta);
        assert_eq!(back.text(Text::Country), "Norge & \"Noreg\" <NO>");
        // Not text: that field none, the rest standing.
        let meta: Meta = serde_json::from_str(r#"{"city":7,"country":" Japan "}"#).unwrap();
        assert_eq!((meta.city.as_str(), meta.country.as_str()), ("", "Japan"));
    }

    /// A typed field is one line, but the caption, which keeps its line
    /// breaks; a control character is a space either way.
    #[test]
    fn a_typed_field_is_one_line_but_the_caption() {
        assert_eq!(typed(Text::Title, " a\tb\r\nc "), "a b c");
        assert_eq!(typed(Text::City, "a\nb"), "a b");
        assert_eq!(
            typed(Text::Caption, "one\r\ntwo\n\nthree\u{0}"),
            "one\ntwo\n\nthree"
        );
        let mut meta = Meta::default();
        let caption =
            Change::Text(Text::Caption, " Rocks,\nat dusk ".into()).settled(std::iter::empty());
        assert!(caption.apply(&mut meta));
        assert_eq!(meta.caption, "Rocks,\nat dusk");
        assert!(!caption.apply(&mut meta), "nothing new the second time");
        assert!(!caption.is_key());
        assert_eq!(Text::at(Text::Country.index()), Some(Text::Country));
        assert!(Text::State.is_place() && !Text::Caption.is_place());
    }

    /// The credit is read loosely, a part at a time, kept in order, and
    /// left out of the file, whole and part by part, when unsaid.
    #[test]
    fn the_credit_is_kept_and_left_out_when_empty() {
        let read = |json: &str| serde_json::from_str::<Meta>(json).unwrap();
        let m = read(
            r#"{"rating": 2, "credit": {"creator": [" B ", "A", "", "b"],
                "copyright": " © A ", "status": "public_domain", "usage_terms": 7,
                "email": "a@example.com", "phone": " 1 ", "address": "Quay\n2",
                "contact_city": "Bergen", "contact_region": "Vestland",
                "contact_postcode": "5003", "contact_country": "Norway",
                "data_mining": "DMI", "later": true}}"#,
        );
        assert_eq!(m.rating, 2);
        assert_eq!(m.credit.creator, ["B", "A"]);
        assert_eq!(m.credit.copyright, "© A");
        assert_eq!(m.credit.status, CopyrightStatus::PublicDomain);
        assert_eq!(m.credit.usage_terms, "");
        assert_eq!(m.credit.email, "a@example.com");
        assert_eq!((&*m.credit.phone, &*m.credit.address), ("1", "Quay\n2"));
        assert_eq!(m.credit.contact_city, "Bergen");
        assert_eq!(m.credit.contact_region, "Vestland");
        assert_eq!(m.credit.contact_postcode, "5003");
        assert_eq!(m.credit.contact_country, "Norway");
        assert_eq!(m.credit.data_mining, "DMI");
        let json = serde_json::to_string(&m).unwrap();
        assert_eq!(read(&json), m);
        assert!(
            !json.contains("website") && !json.contains("usage"),
            "{json}"
        );
        let none = serde_json::to_string(&Meta::default()).unwrap();
        assert!(!none.contains("credit"), "{none}");
        for broken in [
            r#"{"rating": 3, "credit": 5}"#,
            r#"{"rating": 3, "credit": {"status": "x"}}"#,
        ] {
            let m = read(broken);
            assert_eq!(m.rating, 3);
            assert!(m.credit.is_empty());
        }
    }

    /// A city set on one copy and a copyright on the other both survive a
    /// join; two credits are one choice, the later, never a mix.
    #[test]
    fn two_copies_join_the_credit_whole_and_apart_from_the_location() {
        let facts = |f: &dyn Fn(&mut Meta)| {
            let mut facts = Facts::default();
            f(&mut facts.meta);
            facts
        };
        let joined = |a: &Facts, b: &Facts| {
            let (mut ta, mut tb) = (Times::default(), Times::default());
            ta.stamp(&Facts::default(), a, 10, "aa");
            tb.stamp(&Facts::default(), b, 20, "bb");
            let side = |facts, times| Side {
                facts,
                times,
                knows: &[],
            };
            join(side(a, &ta), side(b, &tb)).0.meta
        };
        let city = facts(&|m| m.city = "Bergen".into());
        let ours = facts(&|m| m.credit.copyright = "© A".into());
        let both = joined(&city, &ours);
        assert_eq!((&*both.city, &*both.credit.copyright), ("Bergen", "© A"));
        let theirs = facts(&|m| m.credit.email = "b@example.com".into());
        assert_eq!(joined(&ours, &theirs).credit, theirs.meta.credit);
        assert_eq!(joined(&theirs, &ours).credit, ours.meta.credit);
    }

    /// Another program's credit is taken where ours is as it was, and
    /// ours stands, and is said, where both changed.
    #[test]
    fn a_credit_another_program_changed_is_rebased_as_one_field() {
        let of = |text: &str| Meta {
            credit: Credit {
                copyright: text.into(),
                ..Credit::default()
            },
            ..Meta::default()
        };
        let (out, both) = of("a").rebased(&of("a"), &of("b"));
        assert_eq!((out, both.both.len()), (of("b"), 0));
        let (out, both) = of("c").rebased(&of("a"), &of("b"));
        assert_eq!((out, both.both), (of("c"), vec!["credit"]));
    }

    /// Two copies of a frame join each of the location's four as a
    /// field of its own: one machine's city and the other's country
    /// both stand, and where both set the city the later one wins, as
    /// for the title.
    #[test]
    fn two_copies_join_each_part_of_the_location_on_its_own() {
        let facts = |city: &str, country: &str| Facts {
            meta: Meta {
                city: city.into(),
                country: country.into(),
                ..Meta::default()
            },
            turn: 0,
        };
        let (a, b) = (facts("Oslo", ""), facts("", "Norway"));
        let mut a_times = Times::default();
        a_times.stamp(&Facts::default(), &a, 200, "aa");
        let mut b_times = Times::default();
        b_times.stamp(&Facts::default(), &b, 100, "bb");
        assert!(a_times.country.is_unset() && b_times.city.is_unset());
        let side = |facts, times| Side {
            facts,
            times,
            knows: &[],
        };
        let (joined, _) = join(side(&a, &a_times), side(&b, &b_times));
        assert_eq!(
            (joined.meta.city.as_str(), joined.meta.country.as_str()),
            ("Oslo", "Norway")
        );

        // Both set the city since they were last the same: the later,
        // whichever side it is on.
        let (c, d) = (facts("Bergen", ""), facts("Oslo", ""));
        let mut c_times = Times::default();
        c_times.stamp(&Facts::default(), &c, 300, "cc");
        let mut d_times = Times::default();
        d_times.stamp(&Facts::default(), &d, 400, "dd");
        let (one, _) = join(side(&c, &c_times), side(&d, &d_times));
        let (two, _) = join(side(&d, &d_times), side(&c, &c_times));
        assert_eq!(
            (one.meta.city.as_str(), two.meta.city.as_str()),
            ("Oslo", "Oslo")
        );
        // The times are written under the field's own key.
        let json = serde_json::to_string(&a_times).unwrap();
        assert!(json.contains(r#""city":"200 aa"#), "{json}");
    }

    /// A copy an older build wrote over, which knows no location and so
    /// dropped the city and its time, joined with a copy that set the
    /// city: the older copy carries the value the stamp replaced, with
    /// nothing behind it, so the city stands, whatever the older copy's
    /// times say of the rest.
    #[test]
    fn a_city_an_older_build_dropped_comes_back_from_the_other_copy() {
        let ours = Facts {
            meta: Meta {
                rating: 3,
                city: "Oslo".into(),
                ..Meta::default()
            },
            turn: 0,
        };
        let mut our_times = Times::default();
        our_times.stamp(&Facts::default(), &ours, 100, "aa");
        // The older build's rewrite: the rating moved there later, the
        // city and its time gone with the keys it does not know.
        let older = Facts {
            meta: Meta {
                rating: 5,
                ..Meta::default()
            },
            turn: 0,
        };
        let mut older_times = our_times.clone();
        older_times.city = Set::default();
        let mut as_it_read = ours.clone();
        as_it_read.meta.city.clear();
        older_times.stamp(&as_it_read, &older, 200, "bb");
        let json: serde_json::Value = serde_json::to_value(&older_times).unwrap();
        assert!(json.get("city").is_none(), "{json}");
        for (a, b) in [
            (
                Side {
                    facts: &ours,
                    times: &our_times,
                    knows: &["aa"],
                },
                Side {
                    facts: &older,
                    times: &older_times,
                    knows: &["aa", "bb"],
                },
            ),
            (
                Side {
                    facts: &older,
                    times: &older_times,
                    knows: &["aa", "bb"],
                },
                Side {
                    facts: &ours,
                    times: &our_times,
                    knows: &["aa"],
                },
            ),
        ] {
            let (joined, _) = join(a, b);
            assert_eq!(joined.meta.rating, 5, "the older build's rating");
            assert_eq!(joined.meta.city, "Oslo", "the city back");
        }
    }

    /// The four location parts, each set, then changed, on this build
    /// (two saves), beside a copy an older build wrote over after both,
    /// which dropped the part and its time and rated the frame: the
    /// changed value stands from either side, and the older build's
    /// stars too. An older copy carries every revision of ours, so only
    /// its having no stamp of its own for the part says it never wrote
    /// it.
    #[test]
    fn a_changed_location_an_older_build_dropped_stands_from_either_side() {
        for field in [
            Field::Sublocation,
            Field::City,
            Field::State,
            Field::Country,
        ] {
            let with = |text: &str| {
                let mut f = Facts::default();
                let mut meta = Meta::default();
                for t in Text::ALL {
                    if format!("{t:?}") == format!("{field:?}") {
                        meta.set_text(t, text);
                    }
                }
                f.meta = meta;
                f
            };
            let (first, changed) = (with("Bergen"), with("Oslo"));
            let mut ours = Times::default();
            ours.stamp(&Facts::default(), &first, 100, "r1");
            ours.stamp(&first, &changed, 200, "r2");
            // The older build: read the file without the part, rated.
            let mut older = Facts::default();
            older.meta.rating = 5;
            let mut older_times = ours.clone();
            *field.of_mut(&mut older_times) = Set::default();
            older_times.stamp(&Facts::default(), &older, 300, "r3");
            let ours_side = Side {
                facts: &changed,
                times: &ours,
                knows: &["r1", "r2"],
            };
            let older_side = Side {
                facts: &older,
                times: &older_times,
                knows: &["r1", "r2", "r3"],
            };
            for (joined, _) in [
                join(Side { ..ours_side }, Side { ..older_side }),
                join(older_side, ours_side),
            ] {
                assert!(field.same(&joined, &changed), "{field:?}");
                assert_eq!(joined.meta.rating, 5, "{field:?}: the older build's stars");
            }
        }
    }

    /// A part erased on a current build, which knows the other copy's
    /// write, still wins from either side: the clear is stamped.
    #[test]
    fn a_location_erased_on_a_current_build_wins() {
        let set = Facts {
            meta: Meta {
                city: "Oslo".into(),
                ..Meta::default()
            },
            turn: 0,
        };
        let mut set_times = Times::default();
        set_times.stamp(&Facts::default(), &set, 100, "r1");
        let cleared = Facts::default();
        let mut cleared_times = set_times.clone();
        cleared_times.stamp(&set, &cleared, 50, "r2");
        let a = Side {
            facts: &set,
            times: &set_times,
            knows: &["r1"],
        };
        let b = Side {
            facts: &cleared,
            times: &cleared_times,
            knows: &["r1", "r2"],
        };
        for (joined, _) in [join(Side { ..a }, Side { ..b }), join(b, a)] {
            assert_eq!(
                joined.meta.city, "",
                "the clear, though its clock is behind"
            );
        }
    }
}
