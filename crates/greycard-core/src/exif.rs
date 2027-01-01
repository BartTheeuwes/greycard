//! EXIF for the pictures the engine's consumers write.
//!
//! An export is a new picture of an old exposure. What the camera said
//! about the exposure (the lens, the shutter, the aperture, the ISO,
//! the time, the place) is still true of it and travels with it; what
//! describes the file (its size, its orientation, what wrote it, when)
//! is the export's own and is set here. What the edit did is the
//! export's own too, and goes in an XMP packet beside the EXIF: the
//! source file's name, what the output was asked to be, and the edit
//! itself as its consumer wrote it, so a picture can say where it came
//! from and be made again. The source's name is in the EXIF as well,
//! as `OriginalRawFileName`.
//!
//! The tags are laid out as a TIFF structure, which is what every
//! container carries: a JPEG in an APP1 segment, a PNG in an `eXIf`
//! chunk, a TIFF as its own directories. [`payload`] builds the first
//! two; [`write_rgb16_tiff`] writes the third whole, since the image
//! crate's TIFF encoder takes no tags of its own. The XMP goes into a
//! JPEG or PNG the image crate has written by [`with_xmp`], since its
//! encoders take none, and into the TIFF as tag 700.
//!
//! Who made the picture and who holds its rights are the user's to
//! say ([`Rights`]): when said, `Artist` and `Copyright` carry them
//! over whatever the camera wrote, and the XMP says the same as
//! `dc:creator` and `dc:rights`. Unsaid, the camera's (when not blank)
//! travel as the rest of its tags do, and the XMP says nothing of
//! them. A frame's own title, caption, and location ride with them
//! ([`Rights::with_frame`]): `dc:title` and `dc:description` (with
//! `XPTitle` and `ImageDescription` in the EXIF), its keywords
//! ([`Rights::with_keywords`]) as `dc:subject` (with `XPKeywords`),
//! and their paths, when the consumer has some, as Lightroom's
//! `lr:hierarchicalSubject` ([`Rights::with_hierarchy`]),
//! `photoshop:City`, `photoshop:State`, `photoshop:Country`, and
//! `Iptc4xmpCore:Location`; its creator and copyright over the
//! settings', and the rest of its rights and its creator's contact
//! ([`Rights::with_credit`]), in the XMP alone;
//! and its stars and color label ([`Rights::with_marks`]), `xmp:Rating`
//! and `xmp:Label`, in the XMP alone. They are what an export with no
//! source's tags still carries ([`rights_payload`], [`rights_xmp`]):
//! statements the user made, not details of the exposure.
//!
//! A position the frame's sidecar holds ([`Position`], a geotagger's
//! after the shoot) is such a statement too: it goes into the EXIF's
//! GPS directory in place of the camera's whole directory, as the
//! user's author goes over the camera's `Artist`.

use std::io::{Cursor, Seek, Write};
use std::time::{SystemTime, UNIX_EPOCH};

use ::rawler::formats::tiff::{DirectoryWriter, Rational, TiffWriter, Value};
use ::rawler::imgop::Dim2;
use ::rawler::tags::{ExifTag, TiffCommonTag};

use crate::decode::rawler_backend::RawMetadata;
use crate::error::{Error, Result};

/// What an exported picture says about where it came from and what it is.
#[derive(Debug, Clone, Copy)]
pub struct Provenance<'a> {
    /// The source file's metadata, as rawler read it, with the names
    /// an export says it by: the body's as the camera wrote them
    /// ([`name_camera`]), and the lens's ([`name_lens`]).
    pub metadata: &'a RawMetadata,
    /// The `Software` tag: what wrote the picture.
    pub software: &'a str,
    /// The picture's size as written, after any resize.
    pub width: u32,
    pub height: u32,
    /// Whether the samples are sRGB. Anything else is marked
    /// uncalibrated, and the embedded profile says which space it is.
    pub srgb: bool,
    /// When the picture was written. None leaves the modify date out.
    pub written: Option<SystemTime>,
    /// The source file's name, for `OriginalRawFileName` and the XMP.
    pub source_name: Option<&'a str>,
    /// What the output was asked to be, in words, for the XMP.
    pub output: Option<&'a str>,
    /// The edit as its consumer serializes it, for the XMP; the engine
    /// takes no schema and passes it through untouched.
    pub edit: Option<&'a str>,
    /// The user's author and copyright, over the camera's.
    pub rights: &'a Rights,
    /// The 35 mm equivalent focal length (`FocalLengthIn35mmFormat`,
    /// `0xA405`) from the source file, in millimeters: `None` when the
    /// source had none or was zero, and carried as shot even when
    /// cropped.
    pub focal_length_35mm: Option<u16>,
}

/// Who made a picture and who holds its rights, as the user says
/// them, and what the user says the picture is, where it was taken,
/// and how it is marked: each none when unsaid, and then the camera's
/// tag, if any, stands. [`Rights::new`] reads typed text as
/// [`statement`] does. The author and the copyright are the settings'
/// (set once for every export), unless a frame has its own; the rest
/// are a frame's own ([`Rights::with_credit`], [`Rights::with_frame`], [`Rights::with_marks`],
/// [`Rights::with_position`]), laid over them by [`Rights::over`].
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Rights {
    /// EXIF `Artist`, XMP `dc:creator`. Several people go in as one
    /// text split by `;`, as the Metadata Working Group has it: the
    /// EXIF tag keeps the text, the XMP's sequence takes each name.
    pub author: Option<String>,
    /// EXIF `Copyright`, XMP `dc:rights` in its default language.
    pub copyright: Option<String>,
    /// XMP `xmpRights:Marked`: under copyright, or in the public domain.
    pub marked: Option<bool>,
    /// XMP `xmpRights:UsageTerms` in its default language.
    pub usage_terms: Option<String>,
    /// XMP `xmpRights:WebStatement`: where the terms are on the web.
    pub web_statement: Option<String>,
    /// The creator's e-mail and website, `CiEmailWork` and `CiUrlWork`
    /// in XMP's `Iptc4xmpCore:CreatorContactInfo`.
    pub email: Option<String>,
    pub website: Option<String>,
    /// The creator's phone and postal address there: `CiTelWork`,
    /// `CiAdrExtadr` (which may take several lines), `CiAdrCity`,
    /// `CiAdrRegion`, `CiAdrPcode`, and `CiAdrCtry`.
    pub phone: Option<String>,
    pub address: Option<String>,
    pub contact_city: Option<String>,
    pub contact_region: Option<String>,
    pub contact_postcode: Option<String>,
    pub contact_country: Option<String>,
    /// XMP `plus:DataMining`: a URL from PLUS's vocabulary that says
    /// whether the picture may be used for data mining.
    pub data_mining: Option<String>,
    /// XMP `dc:title` in its default language, and EXIF `XPTitle`.
    pub title: Option<String>,
    /// XMP `dc:description` in its default language, and EXIF
    /// `ImageDescription`. Its line breaks are kept ([`passage`]).
    pub caption: Option<String>,
    /// XMP `dc:subject`, a bag of flat keywords, and EXIF `XPKeywords`
    /// (`;` between them). Empty for none ([`keywords`]).
    pub keywords: Vec<String>,
    /// XMP `lr:hierarchicalSubject`, Lightroom's keyword paths with
    /// `|` between the parts, in the XMP alone. Empty for none
    /// ([`hierarchy`]).
    pub hierarchy: Vec<String>,
    /// The location in words, IPTC's: `Iptc4xmpCore:Location`,
    /// `photoshop:City`, `photoshop:State`, `photoshop:Country`.
    pub sublocation: Option<String>,
    pub city: Option<String>,
    pub state: Option<String>,
    pub country: Option<String>,
    /// XMP `xmp:Rating`: the frame's stars, 1 to 5.
    pub rating: Option<u8>,
    /// XMP `xmp:Label`: the frame's color label by name, as Lightroom
    /// writes it.
    pub label: Option<String>,
    /// Where the frame was taken, the EXIF's GPS directory over the
    /// camera's: the position set here, else the one another tool
    /// wrote into the frame's XMP.
    pub position: Option<Position>,
    /// Whether the user withheld the frame's position (Clear position):
    /// with no `position`, the camera's GPS directory is left out of the
    /// EXIF rather than carried.
    pub position_withheld: bool,
}

/// Where a frame was taken, as a sidecar says it: whole units, so a
/// position compares and hashes exactly. Made only by
/// [`Position::from_xmp`] and [`Position::new`], which hold every
/// value in range.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Position {
    /// Ten-millionths of a degree, north positive.
    latitude: i64,
    /// Ten-millionths of a degree, east positive.
    longitude: i64,
    /// Millimeters above sea level, below it negative.
    altitude: Option<i64>,
}

/// Ten-millionths of a degree in one: about a centimeter at the
/// equator.
const PER_DEGREE: f64 = 1e7;

/// The altitudes believed, in meters: the deepest trench to past where
/// balloons go. Anything outside is a typo or a forgery.
const ALTITUDE_RANGE: std::ops::RangeInclusive<f64> = -12_000.0..=100_000.0;

impl Position {
    /// A position in degrees and meters; None when either coordinate is
    /// not finite or out of range. An altitude out of
    /// [`ALTITUDE_RANGE`] or not finite is left off.
    pub fn new(latitude: f64, longitude: f64, altitude: Option<f64>) -> Option<Self> {
        let inside = |v: f64, most: f64| v.is_finite() && v.abs() <= most;
        if !inside(latitude, 90.0) || !inside(longitude, 180.0) {
            return None;
        }
        Some(Self {
            latitude: (latitude * PER_DEGREE).round() as i64,
            longitude: (longitude * PER_DEGREE).round() as i64,
            altitude: altitude
                .filter(|a| a.is_finite() && ALTITUDE_RANGE.contains(a))
                .map(|a| (a * 1000.0).round() as i64),
        })
    }

    /// A position from XMP's properties: `exif:GPSLatitude` and
    /// `exif:GPSLongitude` in XMP's `GPSCoordinate` forms
    /// (`DDD,MM,SSk` or `DDD,MM.mmk`, `k` the hemisphere), and
    /// `exif:GPSAltitude`, a rational (`1234/10`) or a plain number,
    /// with `exif:GPSAltitudeRef` (0 above sea level, the default; 1
    /// below). None when either coordinate is missing or will not read;
    /// an altitude that will not read is left off and the rest kept.
    pub fn from_xmp(
        latitude: Option<&str>,
        longitude: Option<&str>,
        altitude: Option<&str>,
        altitude_ref: Option<&str>,
    ) -> Option<Self> {
        let latitude = coordinate(latitude?, ['N', 'S'], 90.0)?;
        let longitude = coordinate(longitude?, ['E', 'W'], 180.0)?;
        let altitude = altitude.and_then(|a| {
            let below = match altitude_ref.map(str::trim) {
                None | Some("0") => false,
                Some("1") => true,
                Some(_) => return None,
            };
            let meters = unsigned_rational(a)?;
            Some(if below { -meters } else { meters })
        });
        Self::new(latitude, longitude, altitude)
    }

    /// The latitude in degrees, north positive.
    pub fn latitude(&self) -> f64 {
        self.latitude as f64 / PER_DEGREE
    }

    /// The longitude in degrees, east positive.
    pub fn longitude(&self) -> f64 {
        self.longitude as f64 / PER_DEGREE
    }

    /// The altitude in meters, below sea level negative.
    pub fn altitude(&self) -> Option<f64> {
        self.altitude.map(|mm| mm as f64 / 1000.0)
    }
}

/// The most bytes of a coordinate read.
const COORDINATE_MAX: usize = 64;

/// An XMP `GPSCoordinate`, `DDD,MM,SSk` or `DDD,MM.mmk`, in signed
/// degrees: the degrees whole, the minutes and seconds under 60, `k`
/// one of `hemispheres` (the first positive) in either case, the whole
/// at most `most`. None for anything else.
fn coordinate(text: &str, hemispheres: [char; 2], most: f64) -> Option<f64> {
    let text = text.trim();
    // The longest a coordinate needs is twenty-odd bytes: a sidecar's
    // longer one is refused before anything is made of it.
    if text.len() > COORDINATE_MAX {
        return None;
    }
    let k = text.chars().last()?;
    let sign = if k.eq_ignore_ascii_case(&hemispheres[0]) {
        1.0
    } else if k.eq_ignore_ascii_case(&hemispheres[1]) {
        -1.0
    } else {
        return None;
    };
    let parts: Vec<&str> = text[..text.len() - k.len_utf8()].splitn(4, ',').collect();
    let (degrees, minutes, seconds) = match parts[..] {
        [d, m] => (d, m, None),
        [d, m, s] if !m.contains('.') => (d, m, Some(s)),
        _ => return None,
    };
    if degrees.contains('.') {
        return None;
    }
    let degrees = unsigned(degrees)?;
    let minutes = unsigned(minutes)?;
    let seconds = seconds.map_or(Some(0.0), unsigned)?;
    if minutes >= 60.0 || seconds >= 60.0 {
        return None;
    }
    let value = degrees + minutes / 60.0 + seconds / 3600.0;
    (value <= most).then_some(sign * value)
}

/// Digits with at most one point among them, as a number: no sign, no
/// exponent, no space.
fn unsigned(text: &str) -> Option<f64> {
    let digits = text.bytes().filter(u8::is_ascii_digit).count();
    let points = text.bytes().filter(|&b| b == b'.').count();
    (digits > 0 && points <= 1 && digits + points == text.len())
        .then(|| text.parse().ok())
        .flatten()
}

/// XMP's `Rational`, `n/d` of whole numbers, `d` not zero; or a plain
/// [`unsigned`] number.
fn unsigned_rational(text: &str) -> Option<f64> {
    let text = text.trim();
    match text.split_once('/') {
        Some((n, d)) if !n.contains('.') && !d.contains('.') => {
            let d = unsigned(d)?;
            (d > 0.0).then_some(unsigned(n)? / d)
        }
        Some(_) => None,
        None => unsigned(text),
    }
}

/// What a frame says of its terms and its creator's contact, each empty
/// when unsaid, for [`Rights::with_credit`]: the fields of [`Rights`] of
/// the same names.
#[derive(Debug, Clone, Copy, Default)]
pub struct Terms<'a> {
    pub usage_terms: &'a str,
    pub web_statement: &'a str,
    pub email: &'a str,
    pub website: &'a str,
    pub phone: &'a str,
    pub address: &'a str,
    pub contact_city: &'a str,
    pub contact_region: &'a str,
    pub contact_postcode: &'a str,
    pub contact_country: &'a str,
    pub data_mining: &'a str,
}

/// No author and no copyright: a picture the user said nothing of,
/// which carries the camera's own.
pub static NO_RIGHTS: Rights = Rights {
    author: None,
    copyright: None,
    marked: None,
    usage_terms: None,
    web_statement: None,
    email: None,
    website: None,
    phone: None,
    address: None,
    contact_city: None,
    contact_region: None,
    contact_postcode: None,
    contact_country: None,
    data_mining: None,
    title: None,
    caption: None,
    keywords: Vec::new(),
    hierarchy: Vec::new(),
    sublocation: None,
    city: None,
    state: None,
    country: None,
    rating: None,
    label: None,
    position: None,
    position_withheld: false,
};

impl Rights {
    pub fn new(author: &str, copyright: &str) -> Self {
        Self {
            // A list of no names is no author.
            author: statement(author).filter(|a| a.split(';').any(|n| !n.trim().is_empty())),
            copyright: statement(copyright),
            ..Rights::default()
        }
    }

    /// These with a frame's own creators and rights: `creators` as one
    /// author, split by `;`; the notice; the copyright's status, true
    /// under copyright and false in the public domain; and `terms`. Each
    /// is read as [`statement`] does, but the usage terms and the postal
    /// address, which are a [`passage`]; an empty one is unsaid. Of
    /// `terms`, what goes past [`TERMS_BYTES`] is left out, each whole,
    /// and the postal address as one: half an address or half the terms
    /// says something else.
    pub fn with_credit(
        mut self,
        creators: &[String],
        copyright: &str,
        marked: Option<bool>,
        terms: Terms<'_>,
    ) -> Self {
        let Rights {
            author, copyright, ..
        } = Rights::new(&creators.join("; "), copyright);
        let mut left = TERMS_BYTES;
        let fits =
            |left: &mut usize, given: &str, read: fn(&str) -> Option<String>, most: usize| {
                let text = read(given).filter(|_| given.trim().len() <= most)?;
                *left = left.checked_sub(escape(&text).len())?;
                Some(text)
            };
        self.author = author;
        self.copyright = copyright;
        self.marked = marked;
        // The short ones first: long terms do not cost the addresses.
        self.data_mining = fits(&mut left, terms.data_mining, statement, STATEMENT_MAX);
        self.web_statement = fits(&mut left, terms.web_statement, statement, STATEMENT_MAX);
        self.email = fits(&mut left, terms.email, statement, STATEMENT_MAX);
        self.website = fits(&mut left, terms.website, statement, STATEMENT_MAX);
        self.phone = fits(&mut left, terms.phone, statement, STATEMENT_MAX);
        let postal = [
            terms.address,
            terms.contact_city,
            terms.contact_region,
            terms.contact_postcode,
            terms.contact_country,
        ];
        // One left out takes no room from the terms.
        let parts = postal.map(passage);
        let size: usize = parts.iter().flatten().map(|text| escape(text).len()).sum();
        if postal.iter().all(|text| text.trim().len() <= STATEMENT_MAX) && size <= left {
            left -= size;
            [
                self.address,
                self.contact_city,
                self.contact_region,
                self.contact_postcode,
                self.contact_country,
            ] = parts;
        }
        self.usage_terms = fits(&mut left, terms.usage_terms, passage, PASSAGE_MAX);
        self
    }

    /// These with a frame's own words: its title, its caption, and
    /// its location's four (the sublocation, the city, the state or
    /// province, and the country), each read as [`statement`] does but
    /// the caption, which is a [`passage`]. An empty one is unsaid.
    pub fn with_frame(mut self, title: &str, caption: &str, place: [&str; 4]) -> Self {
        let [sublocation, city, state, country] = place;
        self.title = statement(title);
        self.caption = passage(caption);
        self.sublocation = statement(sublocation);
        self.city = statement(city);
        self.state = statement(state);
        self.country = statement(country);
        self
    }

    /// These with a frame's keywords, as [`keywords`] reads them.
    pub fn with_keywords<'a>(mut self, words: impl IntoIterator<Item = &'a str>) -> Self {
        self.keywords = keywords(words);
        self
    }

    /// These with a frame's keyword paths in Lightroom's form, as
    /// [`hierarchy`] reads them against the keywords these already
    /// hold: given after [`Rights::with_keywords`].
    pub fn with_hierarchy<'a>(mut self, paths: impl IntoIterator<Item = &'a str>) -> Self {
        self.hierarchy = hierarchy(paths, &self.keywords);
        self
    }

    /// These with a frame's stars and the name of its color label: the
    /// stars 1 to 5, none for 0 (unrated) or past 5; the label read as
    /// [`statement`] does, empty for none. A reject is the consumer's
    /// to leave out: it has no place here, and no `-1`.
    pub fn with_marks(mut self, stars: u8, label: &str) -> Self {
        self.rating = (1..=5).contains(&stars).then_some(stars);
        self.label = statement(label);
        self
    }

    /// These with where the frame was taken; none leaves the camera's
    /// GPS, if any, to stand.
    pub fn with_position(mut self, position: Option<Position>) -> Self {
        self.position = position;
        self.position_withheld = false;
        self
    }

    /// These with the frame's position withheld: no GPS directory, the
    /// camera's left out with it.
    pub fn with_position_withheld(mut self) -> Self {
        self.position = None;
        self.position_withheld = true;
        self
    }

    /// Each field of these, and where one is unsaid, `under`'s: a
    /// frame's words over the settings' author and copyright.
    pub fn over(self, under: &Rights) -> Rights {
        let or = |a: Option<String>, b: &Option<String>| a.or_else(|| b.clone());
        let says_where = self.says_where();
        Rights {
            author: or(self.author, &under.author),
            copyright: or(self.copyright, &under.copyright),
            marked: self.marked.or(under.marked),
            usage_terms: or(self.usage_terms, &under.usage_terms),
            web_statement: or(self.web_statement, &under.web_statement),
            email: or(self.email, &under.email),
            website: or(self.website, &under.website),
            phone: or(self.phone, &under.phone),
            address: or(self.address, &under.address),
            contact_city: or(self.contact_city, &under.contact_city),
            contact_region: or(self.contact_region, &under.contact_region),
            contact_postcode: or(self.contact_postcode, &under.contact_postcode),
            contact_country: or(self.contact_country, &under.contact_country),
            data_mining: or(self.data_mining, &under.data_mining),
            title: or(self.title, &under.title),
            caption: or(self.caption, &under.caption),
            // The paths go with the flat words they belong to.
            hierarchy: if self.keywords.is_empty() {
                under.hierarchy.clone()
            } else {
                self.hierarchy
            },
            keywords: if self.keywords.is_empty() {
                under.keywords.clone()
            } else {
                self.keywords
            },
            sublocation: or(self.sublocation, &under.sublocation),
            city: or(self.city, &under.city),
            state: or(self.state, &under.state),
            country: or(self.country, &under.country),
            rating: self.rating.or(under.rating),
            label: or(self.label, &under.label),
            // The frame's word on where, a place or withheld, else
            // `under`'s.
            position: if says_where {
                self.position
            } else {
                under.position
            },
            position_withheld: if says_where {
                self.position_withheld
            } else {
                under.position_withheld
            },
        }
    }

    /// Whether a place or a withheld position is said.
    pub fn says_where(&self) -> bool {
        self.position.is_some() || self.position_withheld
    }

    /// Whether nothing is said that a file can carry: a withheld
    /// position alone is nothing to write, only a camera's GPS to leave
    /// out where there is one.
    pub fn is_empty(&self) -> bool {
        Rights {
            position_withheld: false,
            ..self.clone()
        } == NO_RIGHTS
    }

    /// Whether any `dc:` property is said: the author, the copyright,
    /// the title, the caption, or the keywords.
    fn says_dc(&self) -> bool {
        self.author.is_some()
            || self.copyright.is_some()
            || self.title.is_some()
            || self.caption.is_some()
            || !self.keywords.is_empty()
    }

    /// Whether any of the city, the state, and the country is said,
    /// which are `photoshop:` properties.
    fn says_photoshop(&self) -> bool {
        self.city.is_some() || self.state.is_some() || self.country.is_some()
    }

    /// Whether the status, the usage terms, or where they are is said,
    /// which are `xmpRights:` properties.
    fn says_xmp_rights(&self) -> bool {
        self.marked.is_some() || self.usage_terms.is_some() || self.web_statement.is_some()
    }

    /// Whether the creator's contact is said.
    fn says_contact(&self) -> bool {
        self.contact().iter().any(|(_, text)| text.is_some())
    }

    /// The creator's contact, by the names of its fields in
    /// `Iptc4xmpCore:CreatorContactInfo`.
    fn contact(&self) -> [(&'static str, &Option<String>); 8] {
        [
            ("CiEmailWork", &self.email),
            ("CiUrlWork", &self.website),
            ("CiTelWork", &self.phone),
            ("CiAdrExtadr", &self.address),
            ("CiAdrCity", &self.contact_city),
            ("CiAdrRegion", &self.contact_region),
            ("CiAdrPcode", &self.contact_postcode),
            ("CiAdrCtry", &self.contact_country),
        ]
    }

    /// Whether the stars or the label is said, which are `xmp:`
    /// properties.
    fn says_xmp(&self) -> bool {
        self.rating.is_some() || self.label.is_some()
    }

    /// Only what the EXIF carries: the author, the copyright, the
    /// title, the caption, the keywords, and the position. The location
    /// in words, the stars, the label, the status, the terms, and the
    /// contact are the XMP's alone.
    fn in_exif(&self) -> Rights {
        Rights {
            author: self.author.clone(),
            copyright: self.copyright.clone(),
            title: self.title.clone(),
            caption: self.caption.clone(),
            keywords: self.keywords.clone(),
            position: self.position,
            // Nothing to write: with no source, there is no camera's
            // GPS to leave out.
            position_withheld: false,
            ..Rights::default()
        }
    }

    /// The names `author` lists, for `dc:creator`'s sequence.
    fn creators(&self) -> Vec<&str> {
        self.author
            .as_deref()
            .map(|a| {
                a.split(';')
                    .map(str::trim)
                    .filter(|n| !n.is_empty())
                    .collect()
            })
            .unwrap_or_default()
    }
}

/// The most of a statement kept, in bytes: a notice is a line, and
/// both tags, in the EXIF and the XMP, still leave a JPEG's 64 KB
/// segments room.
pub const STATEMENT_MAX: usize = 1024;

/// Text the user gave for an author or a copyright, as it is written:
/// control characters (a newline, a tab, a NUL that would end the EXIF
/// string early) and the two XML has no place for (U+FFFE, U+FFFF) as
/// spaces, trimmed, and cut on a character's boundary
/// at [`STATEMENT_MAX`] bytes. None for nothing left. UTF-8 throughout:
/// the XMP is, and the EXIF's ASCII tags carry the same bytes, which
/// exiv2 and the image crate read back as written.
pub fn statement(text: &str) -> Option<String> {
    let spaced: String = text
        .chars()
        .map(|c| {
            if c.is_control() || !xml_char(c) {
                ' '
            } else {
                c
            }
        })
        .collect();
    cut(&spaced, STATEMENT_MAX)
}

/// The most bytes of a frame's usage terms and addresses kept, all told,
/// as the XMP writes them escaped ([`Rights::with_credit`]): room left
/// in a JPEG's 64 KB segment beside every other field at its most.
pub const TERMS_BYTES: usize = 2500;

/// The most of a caption kept, in bytes: IPTC's own limit for a
/// description, and still room in a JPEG's 64 KB segments for the
/// EXIF's copy and the XMP's.
pub const PASSAGE_MAX: usize = 2000;

/// A caption the user gave, as it is written: [`statement`]'s rules,
/// but its line breaks kept, each a line feed (a carriage return before
/// one dropped), and cut at [`PASSAGE_MAX`] bytes. None for nothing left.
pub fn passage(text: &str) -> Option<String> {
    let text = text.replace("\r\n", "\n");
    let spaced: String = text
        .chars()
        .map(|c| {
            if c == '\n' {
                c
            } else if c.is_control() || !xml_char(c) {
                ' '
            } else {
                c
            }
        })
        .collect();
    cut(&spaced, PASSAGE_MAX)
}

/// The most of one keyword kept, in bytes: IPTC's own limit for a
/// keyword.
pub const KEYWORD_MAX: usize = 64;

/// The most keywords kept.
pub const KEYWORDS_MAX: usize = 200;

/// The most bytes of keywords kept, all told, as the XMP writes them
/// escaped: with `XPKeywords`' UTF-16 copy, still room in a JPEG's
/// 64 KB segments.
pub const KEYWORDS_BYTES: usize = 4000;

/// A frame's keywords, as they are written: each as [`statement`] reads
/// it but cut at [`KEYWORD_MAX`] bytes, the empty ones dropped, each
/// once whatever its case, in order; and no more than [`KEYWORDS_MAX`]
/// of them or [`KEYWORDS_BYTES`] all told, escaped, the rest left off
/// whole. A hand-edited sidecar cannot bloat an export: an `&` is five
/// bytes in the packet, and counted as five.
pub fn keywords<'a>(words: impl IntoIterator<Item = &'a str>) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut bytes = 0;
    for word in words {
        let Some(word) = statement(word).and_then(|w| cut(&w, KEYWORD_MAX)) else {
            continue;
        };
        if out.iter().any(|k| k.to_lowercase() == word.to_lowercase()) {
            continue;
        }
        let size = escape(&word).len();
        if out.len() == KEYWORDS_MAX || bytes + size > KEYWORDS_BYTES {
            break;
        }
        bytes += size;
        out.push(word);
    }
    out
}

/// A frame's keyword paths in Lightroom's form, as they are written:
/// each as [`statement`] reads it, the empty ones dropped, each once
/// whatever its case (the rule [`keywords`] keeps), in order; only
/// those whose every part is among `words`, the flat words as
/// [`keywords`] kept them, so a path never says a word its caps cut or
/// left off `dc:subject`; and as [`keywords`] holds the flat words, no
/// more than [`KEYWORDS_MAX`] of them or [`KEYWORDS_BYTES`] all told,
/// escaped. A path is not cut, since half a path is another keyword.
pub fn hierarchy<'a>(paths: impl IntoIterator<Item = &'a str>, words: &[String]) -> Vec<String> {
    let same = |a: &str, b: &str| a.to_lowercase() == b.to_lowercase();
    let mut out: Vec<String> = Vec::new();
    let mut bytes = 0;
    for path in paths {
        let Some(path) = statement(path) else {
            continue;
        };
        if !said_by(&path, words) || out.iter().any(|k| same(k, &path)) {
            continue;
        }
        let size = escape(&path).len();
        if out.len() == KEYWORDS_MAX || bytes + size > KEYWORDS_BYTES {
            break;
        }
        bytes += size;
        out.push(path);
    }
    out
}

/// Whether a path's parts are all among `words`, a part holding a `|`
/// of its own (`Music|A|B` beside the word `A|B`) matched whole: the
/// path's `|`-pieces covered by runs that each, joined back with `|`,
/// are a word, whatever the spaces around a `|` (`A | B`). Words are
/// matched whatever their case. greycard-edit-io's XMP reader splits an
/// entry the same way.
fn said_by(path: &str, words: &[String]) -> bool {
    let bare = |w: &str| {
        w.split('|')
            .map(str::trim)
            .collect::<Vec<_>>()
            .join("|")
            .to_lowercase()
    };
    let words: Vec<String> = words.iter().map(|w| bare(w)).collect();
    let pieces: Vec<&str> = path.split('|').map(str::trim).collect();
    let mut lengths: Vec<usize> = words.iter().map(|w| w.split('|').count()).collect();
    lengths.sort_unstable();
    lengths.dedup();
    // reach[i]: the first i pieces are covered.
    let mut reach = vec![false; pieces.len() + 1];
    reach[0] = true;
    for end in 1..=pieces.len() {
        reach[end] = lengths.iter().take_while(|&&len| len <= end).any(|&len| {
            reach[end - len] && {
                let run = pieces[end - len..end].join("|").to_lowercase();
                words.contains(&run)
            }
        });
    }
    reach[pieces.len()]
}

/// `s`, trimmed, cut at `max` bytes on a character's boundary; None
/// when nothing is left.
fn cut(s: &str, max: usize) -> Option<String> {
    let mut s = s.trim();
    if s.len() > max {
        let mut end = max;
        while !s.is_char_boundary(end) {
            end -= 1;
        }
        s = s[..end].trim_end();
    }
    (!s.is_empty()).then(|| s.to_string())
}

/// The Dublin Core namespace, `dc:creator`'s and `dc:rights`'.
const DC: &str = "http://purl.org/dc/elements/1.1/";
/// Photoshop's, for the city, the state, and the country.
const PHOTOSHOP: &str = "http://ns.adobe.com/photoshop/1.0/";
/// IPTC Core's, for the sublocation (`Iptc4xmpCore:Location`).
const IPTC_CORE: &str = "http://iptc.org/std/Iptc4xmpCore/1.0/xmlns/";
/// The PLUS Coalition's, for the data mining (`plus:DataMining`).
pub const PLUS: &str = "http://ns.useplus.org/ldf/xmp/1.0/";
/// XMP basic's, for the stars and the label.
const XMP_NS: &str = "http://ns.adobe.com/xap/1.0/";
/// XMP's rights management, for the status and the terms.
const XMP_RIGHTS: &str = "http://ns.adobe.com/xap/1.0/rights/";
/// Lightroom's, for the keyword paths (`lr:hierarchicalSubject`).
const LIGHTROOM: &str = "http://ns.adobe.com/lightroom/1.0/";

/// The properties for `rights`, at the packet's indent: the `dc:`
/// ones, the rights' and the contact's, the location's, and the stars
/// and the label; empty for none.
fn dc_properties(rights: &Rights) -> String {
    let mut p = String::new();
    let creators = rights.creators();
    if !creators.is_empty() {
        p.push_str("   <dc:creator>\n    <rdf:Seq>\n");
        for c in creators {
            p.push_str(&format!("     <rdf:li>{}</rdf:li>\n", escape(c)));
        }
        p.push_str("    </rdf:Seq>\n   </dc:creator>\n");
    }
    if let Some(c) = &rights.copyright {
        p.push_str("   <dc:rights>\n    <rdf:Alt>\n");
        p.push_str(&format!(
            "     <rdf:li xml:lang=\"x-default\">{}</rdf:li>\n",
            escape(c)
        ));
        p.push_str("    </rdf:Alt>\n   </dc:rights>\n");
    }
    for (name, text) in [
        ("xmpRights:UsageTerms", &rights.usage_terms),
        ("dc:title", &rights.title),
        ("dc:description", &rights.caption),
    ] {
        if let Some(t) = text {
            p.push_str(&format!("   <{name}>\n    <rdf:Alt>\n"));
            p.push_str(&format!(
                "     <rdf:li xml:lang=\"x-default\">{}</rdf:li>\n",
                escape(t)
            ));
            p.push_str(&format!("    </rdf:Alt>\n   </{name}>\n"));
        }
    }
    if let Some(marked) = rights.marked {
        let marked = if marked { "True" } else { "False" };
        p.push_str(&format!(
            "   <xmpRights:Marked>{marked}</xmpRights:Marked>\n"
        ));
    }
    if rights.says_contact() {
        p.push_str("   <Iptc4xmpCore:CreatorContactInfo rdf:parseType=\"Resource\">\n");
        for (name, text) in rights.contact() {
            if let Some(t) = text {
                p.push_str(&format!(
                    "    <Iptc4xmpCore:{name}>{}</Iptc4xmpCore:{name}>\n",
                    escape(t)
                ));
            }
        }
        p.push_str("   </Iptc4xmpCore:CreatorContactInfo>\n");
    }
    if !rights.keywords.is_empty() {
        p.push_str("   <dc:subject>\n    <rdf:Bag>\n");
        for k in &rights.keywords {
            p.push_str(&format!("     <rdf:li>{}</rdf:li>\n", escape(k)));
        }
        p.push_str("    </rdf:Bag>\n   </dc:subject>\n");
    }
    if !rights.hierarchy.is_empty() {
        p.push_str("   <lr:hierarchicalSubject>\n    <rdf:Bag>\n");
        for k in &rights.hierarchy {
            p.push_str(&format!("     <rdf:li>{}</rdf:li>\n", escape(k)));
        }
        p.push_str("    </rdf:Bag>\n   </lr:hierarchicalSubject>\n");
    }
    for (name, text) in [
        ("xmpRights:WebStatement", &rights.web_statement),
        ("plus:DataMining", &rights.data_mining),
        ("photoshop:City", &rights.city),
        ("photoshop:State", &rights.state),
        ("photoshop:Country", &rights.country),
        ("Iptc4xmpCore:Location", &rights.sublocation),
    ] {
        if let Some(t) = text {
            p.push_str(&format!("   <{name}>{}</{name}>\n", escape(t)));
        }
    }
    if let Some(r) = rights.rating {
        p.push_str(&format!("   <xmp:Rating>{r}</xmp:Rating>\n"));
    }
    if let Some(l) = &rights.label {
        p.push_str(&format!("   <xmp:Label>{}</xmp:Label>\n", escape(l)));
    }
    p
}

/// The namespaces [`dc_properties`] uses for `rights`, each on a line
/// of its own at the packet's indent; all but `xmp:`, which [`xmp`]
/// declares whatever it carries.
fn rights_namespaces(rights: &Rights) -> String {
    let mut p = String::new();
    if rights.says_dc() {
        p.push_str(&format!("\n    xmlns:dc=\"{DC}\""));
    }
    if rights.says_photoshop() {
        p.push_str(&format!("\n    xmlns:photoshop=\"{PHOTOSHOP}\""));
    }
    if rights.says_xmp_rights() {
        p.push_str(&format!("\n    xmlns:xmpRights=\"{XMP_RIGHTS}\""));
    }
    if rights.sublocation.is_some() || rights.says_contact() {
        p.push_str(&format!("\n    xmlns:Iptc4xmpCore=\"{IPTC_CORE}\""));
    }
    if rights.data_mining.is_some() {
        p.push_str(&format!("\n    xmlns:plus=\"{PLUS}\""));
    }
    if !rights.hierarchy.is_empty() {
        p.push_str(&format!("\n    xmlns:lr=\"{LIGHTROOM}\""));
    }
    p
}

/// The XMP packet of an export that carries nothing else: what the
/// user said alone. None when nothing is.
pub fn rights_xmp(rights: &Rights) -> Option<String> {
    // The position is the EXIF's alone: by itself it makes no packet.
    let in_xmp = Rights {
        position: None,
        ..rights.clone()
    };
    if in_xmp.is_empty() {
        return None;
    }
    let mut p = String::new();
    p.push_str("<?xpacket begin=\"\u{feff}\" id=\"W5M0MpCehiHzreSzNTczkc9d\"?>\n");
    p.push_str("<x:xmpmeta xmlns:x=\"adobe:ns:meta/\">\n");
    p.push_str(" <rdf:RDF xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\">\n");
    p.push_str("  <rdf:Description rdf:about=\"\"");
    if rights.says_xmp() {
        p.push_str(&format!("\n    xmlns:xmp=\"{XMP_NS}\""));
    }
    p.push_str(&rights_namespaces(rights));
    p.push_str(">\n");
    p.push_str(&dc_properties(rights));
    p.push_str("  </rdf:Description>\n </rdf:RDF>\n</x:xmpmeta>\n<?xpacket end=\"w\"?>");
    Some(p)
}

/// The EXIF payload of an export that carries nothing else, laid out
/// as [`payload`]'s: `Artist`, `Copyright`, `ImageDescription`,
/// `XPTitle`, and `XPKeywords` in the root directory, as said, the
/// position in a GPS directory, and the export's resolution
/// ([`EXPORT_PPI`]). None when none of them is said; a location in
/// words alone makes no EXIF.
pub fn rights_payload(rights: &Rights) -> Result<Option<Vec<u8>>> {
    if rights.in_exif().is_empty() {
        return Ok(None);
    }
    let mut buffer = Cursor::new(Vec::new());
    {
        let mut tiff = TiffWriter::new(&mut buffer).map_err(encode)?;
        let mut root = DirectoryWriter::new();
        put_rights(&mut root, rights);
        put_position(&mut tiff, &mut root, rights.position)?;
        put_resolution(&mut root);
        tiff.build(root).map_err(encode)?;
    }
    Ok(Some(buffer.into_inner()))
}

/// The resolution every export says it is, in pixels per inch: what a
/// print shop or an upload form expects, where a file that says nothing
/// is read at a viewer's own 72 or 96. The pixels are as they are; only
/// the number changes.
pub const EXPORT_PPI: u16 = 300;

/// [`EXPORT_PPI`] in pixels per meter, as PNG's `pHYs` says it: 11811.
pub const EXPORT_PPM: u32 = (EXPORT_PPI as u32 * 10_000 + 127) / 254;

/// [`EXPORT_PPI`] into a root directory: `XResolution` and
/// `YResolution` as it over one, `ResolutionUnit` 2, inches.
fn put_resolution(root: &mut DirectoryWriter) {
    let ppi = Value::Rational(vec![Rational::new(EXPORT_PPI.into(), 1)]);
    root.add_tag(ExifTag::XResolution, ppi.clone());
    root.add_tag(ExifTag::YResolution, ppi);
    root.add_tag(ExifTag::ResolutionUnit, 2u16);
}

/// The said author and copyright into the root directory, over
/// whatever is there; the caption as `ImageDescription`; and the
/// title and the keywords as Windows' `XPTitle` and `XPKeywords`
/// (UTF-16, little-endian, ended by a NUL; the keywords split by `;`).
/// The location has no EXIF tag of its own.
fn put_rights(root: &mut DirectoryWriter, rights: &Rights) {
    if let Some(a) = &rights.author {
        root.add_tag(ExifTag::Artist, a.as_str());
    }
    if let Some(c) = &rights.copyright {
        root.add_tag(ExifTag::Copyright, c.as_str());
    }
    if let Some(c) = &rights.caption {
        root.add_tag(ExifTag::ImageDescription, c.as_str());
    }
    let ucs2 = |t: &str| -> Vec<u8> {
        t.encode_utf16()
            .chain([0])
            .flat_map(u16::to_le_bytes)
            .collect()
    };
    if let Some(t) = &rights.title {
        root.add_tag(ExifTag::XPTitle, Value::Byte(ucs2(t)));
    }
    if !rights.keywords.is_empty() {
        let words = rights.keywords.join(";");
        root.add_tag(ExifTag::XPKeywords, Value::Byte(ucs2(&words)));
    }
}

/// A position into a GPS directory of its own, pointed to from the
/// root: the version (2.3), the latitude and longitude as degrees,
/// minutes, and seconds with their hemispheres, and the altitude when
/// there is one. Nothing for none.
fn put_position<W: Write + Seek>(
    tiff: &mut TiffWriter<W>,
    root: &mut DirectoryWriter,
    position: Option<Position>,
) -> Result<()> {
    use ::rawler::tags::ExifGpsTag;
    let Some(p) = position else {
        return Ok(());
    };
    let mut gps = DirectoryWriter::new();
    gps.add_tag(ExifGpsTag::GPSVersionID, [2u8, 3, 0, 0]);
    gps.add_tag(
        ExifGpsTag::GPSLatitudeRef,
        if p.latitude < 0 { "S" } else { "N" },
    );
    gps.add_tag(ExifGpsTag::GPSLatitude, dms(p.latitude));
    gps.add_tag(
        ExifGpsTag::GPSLongitudeRef,
        if p.longitude < 0 { "W" } else { "E" },
    );
    gps.add_tag(ExifGpsTag::GPSLongitude, dms(p.longitude));
    if let Some(mm) = p.altitude {
        gps.add_tag(ExifGpsTag::GPSAltitudeRef, u8::from(mm < 0));
        // In range, at most 1e8 mm: a u32 holds it.
        gps.add_tag(
            ExifGpsTag::GPSAltitude,
            Rational::new(mm.unsigned_abs() as u32, 1000),
        );
    }
    let offset = gps.build(tiff).map_err(encode)?;
    root.add_tag(ExifTag::GPSInfo, [offset]);
    Ok(())
}

/// Whether `gps` puts the camera within a millionth of a degree of
/// `p` in latitude and longitude both.
fn same_place(p: &Position, gps: Option<&::rawler::exif::ExifGPS>) -> bool {
    gps.and_then(gps_of).is_some_and(|c| {
        (c.latitude() - p.latitude()).abs() <= 1e-6 && (c.longitude() - p.longitude()).abs() <= 1e-6
    })
}

/// Ten-millionths of a degree as EXIF's three rationals, unsigned:
/// whole degrees, whole minutes, and seconds to a ten-thousandth, cut
/// rather than rounded so the seconds never reach 60.
fn dms(v: i64) -> [Rational; 3] {
    const UNIT: u64 = 10_000_000;
    let a = v.unsigned_abs();
    let minutes = (a % UNIT) * 60;
    let seconds = (minutes % UNIT) * 60;
    [
        Rational::new((a / UNIT) as u32, 1),
        Rational::new((minutes / UNIT) as u32, 1),
        Rational::new((seconds / 1000) as u32, 10_000),
    ]
}

/// The XMP namespace an export's own properties are in.
pub const NAMESPACE: &str = "https://greycard.org/ns/1.0/";

/// The most a JPEG's APP1 segment holds of a packet, past its own
/// header: the segment's length field is sixteen bits.
const JPEG_PACKET_LIMIT: usize = 65_533 - XMP_HEADER.len();
const XMP_HEADER: &[u8] = b"http://ns.adobe.com/xap/1.0/\0";

/// The XMP packet: the creator tool and the time, then the export's
/// own properties. With `limit`, the edit is left out when the packet
/// would not fit (a JPEG's segment), and the packet says so.
pub fn xmp(provenance: &Provenance<'_>, limit: Option<usize>) -> String {
    let build = |edit: Option<&str>, note: Option<&str>| {
        let mut p = String::new();
        p.push_str("<?xpacket begin=\"\u{feff}\" id=\"W5M0MpCehiHzreSzNTczkc9d\"?>\n");
        p.push_str("<x:xmpmeta xmlns:x=\"adobe:ns:meta/\">\n");
        p.push_str(" <rdf:RDF xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\">\n");
        p.push_str("  <rdf:Description rdf:about=\"\"\n");
        p.push_str(&format!("    xmlns:xmp=\"{XMP_NS}\""));
        p.push_str(&rights_namespaces(provenance.rights));
        p.push_str(&format!("\n    xmlns:greycard=\"{NAMESPACE}\">\n"));
        p.push_str(&format!(
            "   <xmp:CreatorTool>{}</xmp:CreatorTool>\n",
            escape(provenance.software)
        ));
        if let Some(t) = provenance
            .written
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        {
            let d = date_time(t.as_secs());
            // EXIF's `YYYY:MM:DD HH:MM:SS` to ISO 8601, in UTC.
            p.push_str(&format!(
                "   <xmp:ModifyDate>{}-{}-{}T{}Z</xmp:ModifyDate>\n",
                &d[0..4],
                &d[5..7],
                &d[8..10],
                &d[11..]
            ));
        }
        p.push_str(&dc_properties(provenance.rights));
        if let Some(name) = provenance.source_name {
            p.push_str(&format!(
                "   <greycard:Source>{}</greycard:Source>\n",
                escape(name)
            ));
        }
        if let Some(o) = provenance.output {
            p.push_str(&format!(
                "   <greycard:Output>{}</greycard:Output>\n",
                escape(o)
            ));
        }
        if let Some(e) = edit {
            p.push_str(&format!(
                "   <greycard:Edit>{}</greycard:Edit>\n",
                escape(e)
            ));
        }
        if let Some(n) = note {
            p.push_str(&format!(
                "   <greycard:Note>{}</greycard:Note>\n",
                escape(n)
            ));
        }
        p.push_str("  </rdf:Description>\n </rdf:RDF>\n</x:xmpmeta>\n<?xpacket end=\"w\"?>");
        p
    };
    let whole = build(provenance.edit, None);
    match limit {
        Some(limit) if whole.len() > limit && provenance.edit.is_some() => build(
            None,
            Some("the edit was too long for this container's packet"),
        ),
        _ => whole,
    }
}

/// XML's text escaping.
/// A character XML 1.0 has no place for (a C0 control but the tab, the
/// line feed, and the carriage return; U+FFFE; U+FFFF) is a space: one
/// would make the whole packet ill-formed, and a reader drop all of it.
fn escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            c if !xml_char(c) => out.push(' '),
            c => out.push(c),
        }
    }
    out
}

/// Whether XML 1.0's `Char` production takes `c`. A Rust `char` holds
/// no surrogate, so what it leaves out is the C0 controls but tab, line
/// feed, and carriage return, and U+FFFE and U+FFFF.
fn xml_char(c: char) -> bool {
    matches!(c, '\t' | '\n' | '\r' | '\u{20}'..='\u{FFFD}' | '\u{10000}'..)
}

/// The picture with its XMP packet in: a JPEG's APP1 segment after
/// the ones the encoder wrote, or a PNG's `iTXt` chunk after its
/// header. Anything else comes back as it was.
pub fn with_xmp(picture: Vec<u8>, provenance: &Provenance<'_>) -> Vec<u8> {
    with_packet(picture, |limit| xmp(provenance, limit))
}

/// [`with_xmp`] of the packet `packet` makes, which is handed the most
/// the container holds (a JPEG's segment) or none. A packet past what
/// the segment holds is left out, and the log says so: its length would
/// wrap round in the segment's sixteen bits and damage the file.
pub fn with_packet(picture: Vec<u8>, packet: impl FnOnce(Option<usize>) -> String) -> Vec<u8> {
    if picture.starts_with(&[0xFF, 0xD8]) {
        let packet = packet(Some(JPEG_PACKET_LIMIT));
        if packet.len() > JPEG_PACKET_LIMIT {
            log::warn!(
                "an XMP packet of {} bytes is left out: a JPEG holds {JPEG_PACKET_LIMIT}",
                packet.len()
            );
            return picture;
        }
        // Past the SOI, over every APPn segment.
        let mut at = 2;
        while at + 4 <= picture.len()
            && picture[at] == 0xFF
            && (0xE0..=0xEF).contains(&picture[at + 1])
        {
            let len = u16::from_be_bytes([picture[at + 2], picture[at + 3]]) as usize;
            at += 2 + len;
        }
        let mut segment = vec![0xFF, 0xE1];
        let len = 2 + XMP_HEADER.len() + packet.len();
        segment.extend((len as u16).to_be_bytes());
        segment.extend(XMP_HEADER);
        segment.extend(packet.as_bytes());
        let mut out = Vec::with_capacity(picture.len() + segment.len());
        out.extend(&picture[..at]);
        out.extend(segment);
        out.extend(&picture[at..]);
        out
    } else if picture.starts_with(b"\x89PNG\r\n\x1a\n") && picture.len() >= 33 {
        let packet = packet(None);
        let mut data = b"XML:com.adobe.xmp\0\0\0\0\0".to_vec();
        data.extend(packet.as_bytes());
        let mut chunk = (data.len() as u32).to_be_bytes().to_vec();
        chunk.extend(b"iTXt");
        chunk.extend(&data);
        chunk.extend(crc32(&chunk[4..]).to_be_bytes());
        // After the IHDR chunk: the signature and its 13 bytes of data
        // with the framing.
        let at = 8 + 4 + 4 + 13 + 4;
        let mut out = Vec::with_capacity(picture.len() + chunk.len());
        out.extend(&picture[..at]);
        out.extend(chunk);
        out.extend(&picture[at..]);
        out
    } else {
        picture
    }
}

/// A PNG with a `pHYs` chunk after its header saying [`EXPORT_PPM`] on
/// both axes, the unit meters: the image crate's encoder writes none.
/// Anything but a PNG comes back as it was.
pub fn with_png_resolution(picture: Vec<u8>) -> Vec<u8> {
    if !picture.starts_with(b"\x89PNG\r\n\x1a\n") || picture.len() < 33 {
        return picture;
    }
    let mut chunk = 9u32.to_be_bytes().to_vec();
    chunk.extend(b"pHYs");
    chunk.extend(EXPORT_PPM.to_be_bytes());
    chunk.extend(EXPORT_PPM.to_be_bytes());
    chunk.push(1);
    chunk.extend(crc32(&chunk[4..]).to_be_bytes());
    // After the IHDR chunk, as `with_packet` puts the XMP.
    let at = 8 + 4 + 4 + 13 + 4;
    let mut out = Vec::with_capacity(picture.len() + chunk.len());
    out.extend(&picture[..at]);
    out.extend(chunk);
    out.extend(&picture[at..]);
    out
}

/// PNG's CRC, over the chunk's type and data.
fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for &b in bytes {
        crc ^= b as u32;
        for _ in 0..8 {
            crc = if crc & 1 == 1 {
                (crc >> 1) ^ 0xEDB8_8320
            } else {
                crc >> 1
            };
        }
    }
    !crc
}

/// The EXIF payload for a JPEG's APP1 segment or a PNG's `eXIf` chunk:
/// a TIFF structure with the tags in their directories, no image.
pub fn payload(provenance: &Provenance<'_>) -> Result<Vec<u8>> {
    let mut buffer = Cursor::new(Vec::new());
    {
        let mut tiff = TiffWriter::new(&mut buffer).map_err(encode)?;
        let mut root = DirectoryWriter::new();
        let mut exif = DirectoryWriter::new();
        fill(&mut tiff, &mut root, &mut exif, provenance)?;
        let exif_offset = exif.build(&mut tiff).map_err(encode)?;
        root.add_tag(TiffCommonTag::ExifIFDPointer, exif_offset);
        tiff.build(root).map_err(encode)?;
    }
    Ok(buffer.into_inner())
}

/// Write an interleaved 16-bit RGB picture as a TIFF, LZW compressed
/// under the horizontal predictor (without it LZW makes a photograph's
/// 16-bit samples larger, not smaller), with the profile and the
/// provenance's tags when given.
///
/// The samples are as they are: the caller has already encoded them for
/// the space the profile names.
pub fn write_rgb16_tiff<W: Write + Seek>(
    out: W,
    width: u32,
    height: u32,
    data: &[u16],
    icc: Option<&[u8]>,
    provenance: Option<&Provenance<'_>>,
) -> Result<()> {
    let tags = match provenance {
        Some(p) => Tags::Provenance(p),
        None => Tags::Nothing,
    };
    write_rgb16_tiff_tagged(out, width, height, data, icc, tags)
}

/// What a file says beside its pixels and profile.
#[derive(Debug, Clone, Copy)]
pub enum Tags<'a> {
    /// No EXIF, no XMP.
    Nothing,
    /// The source's tags and the export's own, with the user's rights
    /// over them ([`payload`], [`xmp`]).
    Provenance(&'a Provenance<'a>),
    /// The user's author and copyright and nothing else
    /// ([`rights_payload`], [`rights_xmp`]).
    Rights(&'a Rights),
}

/// [`write_rgb16_tiff`] with the file's tags as [`Tags`] says.
pub fn write_rgb16_tiff_tagged<W: Write + Seek>(
    out: W,
    width: u32,
    height: u32,
    data: &[u16],
    icc: Option<&[u8]>,
    tags: Tags<'_>,
) -> Result<()> {
    write_tiff(out, (width, height), 3, Samples::Sixteen(data), icc, tags)
}

/// [`write_rgb16_tiff_tagged`] of one channel, black at 0.
pub fn write_grey16_tiff_tagged<W: Write + Seek>(
    out: W,
    width: u32,
    height: u32,
    data: &[u16],
    icc: Option<&[u8]>,
    tags: Tags<'_>,
) -> Result<()> {
    write_tiff(out, (width, height), 1, Samples::Sixteen(data), icc, tags)
}

/// [`write_rgb16_tiff_tagged`] of 8-bit samples: the same file, its
/// strips, predictor, profile, and tags, but for the samples' size.
pub fn write_rgb8_tiff_tagged<W: Write + Seek>(
    out: W,
    width: u32,
    height: u32,
    data: &[u8],
    icc: Option<&[u8]>,
    tags: Tags<'_>,
) -> Result<()> {
    write_tiff(out, (width, height), 3, Samples::Eight(data), icc, tags)
}

/// [`write_rgb8_tiff_tagged`] of one channel, black at 0.
pub fn write_grey8_tiff_tagged<W: Write + Seek>(
    out: W,
    width: u32,
    height: u32,
    data: &[u8],
    icc: Option<&[u8]>,
    tags: Tags<'_>,
) -> Result<()> {
    write_tiff(out, (width, height), 1, Samples::Eight(data), icc, tags)
}

/// A TIFF's samples, of one size or the other.
#[derive(Clone, Copy)]
enum Samples<'a> {
    Eight(&'a [u8]),
    Sixteen(&'a [u16]),
}

/// The rows in a strip of an 8-bit TIFF, as rawler strips a 16-bit one.
const STRIP_ROWS: usize = 256;

/// A TIFF of three channels, RGB, or of one, 8 or 16 bits a sample.
fn write_tiff<W: Write + Seek>(
    out: W,
    (width, height): (u32, u32),
    channels: usize,
    data: Samples<'_>,
    icc: Option<&[u8]>,
    tags: Tags<'_>,
) -> Result<()> {
    let (w, h) = (width as usize, height as usize);
    let (len, bits) = match data {
        Samples::Eight(d) => (d.len(), 8u16),
        Samples::Sixteen(d) => (d.len(), 16),
    };
    if len != w * h * channels {
        return Err(Error::Encode(format!(
            "{}x{} {}{bits} wants {} samples, got {len}",
            width,
            height,
            if channels == 1 { "grey" } else { "RGB" },
            w * h * channels,
        )));
    }
    if w == 0 || h == 0 {
        return Err(Error::Encode("an empty picture".into()));
    }
    let mut tiff = TiffWriter::new(out).map_err(encode)?;
    let mut root = DirectoryWriter::new();
    let mut exif = DirectoryWriter::new();

    let (rows_per_strip, strips) = match data {
        Samples::Sixteen(data) => {
            let differenced = horizontal_differences(data, w * channels, channels);
            tiff.write_strips_lzw(&differenced, channels, Dim2 { w, h }, 0)
                .map_err(encode)?
        }
        Samples::Eight(data) => {
            let differenced = horizontal_differences(data, w * channels, channels);
            write_strips_lzw8(&mut tiff, &differenced, w * channels, h)?
        }
    };
    let offsets: Vec<u32> = strips.iter().map(|s| s.0).collect();
    let counts: Vec<u32> = strips.iter().map(|s| s.1).collect();
    root.add_tag(TiffCommonTag::ImageWidth, width);
    root.add_tag(TiffCommonTag::ImageLength, height);
    root.add_tag(TiffCommonTag::BitsPerSample, &[bits; 3][..channels]);
    // 5 is LZW; 2 is RGB, and 1 grey with black at 0.
    root.add_tag(TiffCommonTag::Compression, 5u16);
    root.add_tag(
        TiffCommonTag::PhotometricInt,
        if channels == 1 { 1u16 } else { 2 },
    );
    root.add_tag(TiffCommonTag::StripOffsets, &offsets);
    root.add_tag(TiffCommonTag::SamplesPerPixel, channels as u16);
    root.add_tag(TiffCommonTag::RowsPerStrip, rows_per_strip);
    root.add_tag(TiffCommonTag::StripByteCounts, &counts);
    root.add_tag(ExifTag::PlanarConfiguration, 1u16);
    root.add_tag(TiffCommonTag::Predictor, 2u16);
    if let Some(icc) = icc {
        root.add_tag_undefined(ExifTag::IccProfile, icc.to_vec());
    }

    match tags {
        Tags::Nothing => {}
        Tags::Provenance(provenance) => {
            fill(&mut tiff, &mut root, &mut exif, provenance)?;
            let exif_offset = exif.build(&mut tiff).map_err(encode)?;
            root.add_tag(TiffCommonTag::ExifIFDPointer, exif_offset);
            root.add_untyped_tag(XMP_TAG, Value::Byte(xmp(provenance, None).into_bytes()));
        }
        Tags::Rights(rights) => {
            put_rights(&mut root, rights);
            put_position(&mut tiff, &mut root, rights.position)?;
            if let Some(packet) = rights_xmp(rights) {
                root.add_untyped_tag(XMP_TAG, Value::Byte(packet.into_bytes()));
            }
        }
    }
    // With tags or without them, as a JPEG's JFIF and a PNG's pHYs say
    // it whether or not the file has EXIF.
    put_resolution(&mut root);
    tiff.build(root).map_err(encode)
}

/// TIFF's tag for an XMP packet.
pub const XMP_TAG: u16 = 700;
/// DNG's tag for the source file's name, at home in any TIFF structure.
pub const ORIGINAL_RAW_FILE_NAME: u16 = 0xC68B;

/// TIFF's horizontal predictor: each sample as its difference from the
/// same channel one pixel to the left, wrapping, rows of `row` samples
/// with `channels` to a pixel.
fn horizontal_differences<S: Wrapping>(data: &[S], row: usize, channels: usize) -> Vec<S> {
    let mut out = data.to_vec();
    for line in out.chunks_exact_mut(row) {
        for i in (channels..line.len()).rev() {
            line[i] = line[i].wrapping_less(line[i - channels]);
        }
    }
    out
}

/// A sample the predictor takes differences of, wrapping.
trait Wrapping: Copy {
    fn wrapping_less(self, other: Self) -> Self;
}

impl Wrapping for u8 {
    fn wrapping_less(self, other: Self) -> Self {
        self.wrapping_sub(other)
    }
}

impl Wrapping for u16 {
    fn wrapping_less(self, other: Self) -> Self {
        self.wrapping_sub(other)
    }
}

/// 8-bit samples into LZW strips of [`STRIP_ROWS`] rows of `row` bytes,
/// as rawler's `write_strips_lzw` writes 16-bit ones: TIFF's LZW, the
/// code size switched early, each strip on its own. The rows a strip
/// holds, and each strip's offset and length.
fn write_strips_lzw8<W: Write + Seek>(
    tiff: &mut TiffWriter<W>,
    data: &[u8],
    row: usize,
    height: usize,
) -> Result<(u32, Vec<(u32, u32)>)> {
    use rayon::prelude::*;
    let rows = STRIP_ROWS.min(height);
    let encoded = data
        .par_chunks(row * rows)
        .map(|strip| {
            weezl::encode::Encoder::with_tiff_size_switch(weezl::BitOrder::Msb, 8).encode(strip)
        })
        .collect::<std::result::Result<Vec<_>, _>>()
        .map_err(|e| Error::Encode(e.to_string()))?;
    let mut strips = Vec::with_capacity(encoded.len());
    for strip in encoded {
        let offset = tiff.write_data(&strip).map_err(encode)?;
        strips.push((offset, strip.len() as u32));
    }
    Ok((rows as u32, strips))
}

/// The source's tags into the directories, then the export's own over
/// them. rawler writes the GPS directory itself, into `tiff`; a
/// position the user gave ([`Rights::position`]) elsewhere than the
/// camera's stands in for the source's whole directory, whose time,
/// heading, and accuracy were of the camera's own fix.
fn fill<W: Write + Seek>(
    tiff: &mut TiffWriter<W>,
    root: &mut DirectoryWriter,
    exif: &mut DirectoryWriter,
    provenance: &Provenance<'_>,
) -> Result<()> {
    // A position withheld leaves the camera's directory out. One given
    // that is the camera's own (Lightroom and darktable copy the
    // camera's into the XMP) leaves the camera's directory whole, its
    // time, heading, and accuracy with it; any other stands in for it.
    let rights = provenance.rights;
    let position = rights
        .position
        .filter(|p| !same_place(p, provenance.metadata.exif.gps.as_ref()));
    let without_gps;
    let metadata = if position.is_some() || rights.position_withheld {
        let mut m = provenance.metadata.clone();
        m.exif.gps = None;
        without_gps = m;
        &without_gps
    } else {
        provenance.metadata
    };
    metadata.write_exif_tags(tiff, root, exif).map_err(encode)?;
    put_position(tiff, root, position)?;

    // rawler copies these even when the source left them blank.
    if metadata.exif.artist.as_deref().is_none_or(str::is_empty) {
        root.remove_tag(ExifTag::Artist);
    }
    if metadata.exif.copyright.as_deref().is_none_or(str::is_empty) {
        root.remove_tag(ExifTag::Copyright);
    }
    if metadata
        .exif
        .owner_name
        .as_deref()
        .is_none_or(str::is_empty)
    {
        exif.remove_tag(ExifTag::OwnerName);
    }
    // The user's word over the camera's.
    put_rights(root, provenance.rights);
    put_camera(root, &metadata.make, &metadata.model);

    // The picture is written the way up it is shown.
    root.add_tag(ExifTag::Orientation, 1u16);
    put_resolution(root);
    root.add_tag(ExifTag::Software, provenance.software);
    match provenance
        .written
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
    {
        Some(since_epoch) => {
            root.add_tag(ExifTag::ModifyDate, date_time(since_epoch.as_secs()));
            exif.add_tag(ExifTag::OffsetTime, "+00:00");
        }
        None => {
            root.remove_tag(ExifTag::ModifyDate);
            exif.remove_tag(ExifTag::OffsetTime);
        }
    }

    if let Some(name) = provenance.source_name {
        root.add_untyped_tag(ORIGINAL_RAW_FILE_NAME, name);
    }
    exif.add_tag_undefined(ExifTag::ExifVersion, b"0232".to_vec());
    exif.add_tag(
        ExifTag::ColorSpace,
        if provenance.srgb { 1u16 } else { 0xFFFF },
    );
    exif.add_untyped_tag(PIXEL_X_DIMENSION, Value::Long(vec![provenance.width]));
    exif.add_untyped_tag(PIXEL_Y_DIMENSION, Value::Long(vec![provenance.height]));
    if let Some(focal) = provenance.focal_length_35mm.filter(|&f| f > 0) {
        exif.add_tag(ExifTag::FocalLengthIn35mmFormat, focal);
    }
    Ok(())
}

/// `Make` and `Model`, each where there is one.
pub(crate) fn put_camera(root: &mut DirectoryWriter, make: &str, model: &str) {
    for (tag, text) in [(ExifTag::Make, make), (ExifTag::Model, model)] {
        if !text.trim().is_empty() {
            root.add_tag(tag, text.trim_end());
        }
    }
}

/// The EXIF tags for the picture's size, which rawler's tag table lacks.
pub const PIXEL_X_DIMENSION: u16 = 0xa002;
pub const PIXEL_Y_DIMENSION: u16 = 0xa003;

/// Seconds since the epoch as the EXIF date format, `YYYY:MM:DD
/// HH:MM:SS`, in UTC.
pub fn date_time(secs: u64) -> String {
    date_time_at(secs.min(i64::MAX as u64) as i64)
}

/// [`date_time`] for a time either side of the epoch: what a capture
/// time moved by a shift is written back as.
pub fn date_time_at(secs: i64) -> String {
    let (y, m, d) = civil_from_days(secs.div_euclid(86_400));
    let rem = secs.rem_euclid(86_400);
    format!(
        "{y:04}:{m:02}:{d:02} {:02}:{:02}:{:02}",
        rem / 3600,
        (rem / 60) % 60,
        rem % 60
    )
}

/// A capture time as seconds since the epoch, the wall clock read as
/// though it were UTC: a camera's clock keeps no zone, and a shift of
/// it is a count of seconds whatever the zone was. Takes EXIF's
/// `YYYY:MM:DD HH:MM:SS`, and the index's and ISO 8601's dashes with a
/// space or a `T` before the time; whatever follows the seconds (a
/// fraction, a zone) is not read, and a caller that wants none checks
/// the length. A date with no time is its midnight. None for anything
/// that is not a date: a day the month has not got, a date spelled
/// with one colon and one dash.
pub fn seconds_of(date: &str) -> Option<i64> {
    let s = date.trim().as_bytes();
    let digits = |from: usize, len: usize| -> Option<i64> {
        let part = s.get(from..from + len)?;
        part.iter()
            .all(u8::is_ascii_digit)
            .then(|| part.iter().fold(0i64, |n, d| n * 10 + i64::from(d - b'0')))
    };
    let sep = |at: usize, allowed: &[u8]| s.get(at).is_some_and(|c| allowed.contains(c));
    // The date's two separators one spelling: EXIF's colons or the
    // dashes, never one of each.
    if !sep(4, b":-") || s.get(7) != s.get(4) {
        return None;
    }
    let (y, m, d) = (digits(0, 4)?, digits(5, 2)?, digits(8, 2)?);
    if y == 0 || !(1..=12).contains(&m) || d < 1 || d > days_in_month(y, m as u32) {
        return None;
    }
    let (hh, mm, ss) = if s.len() == 10 {
        (0, 0, 0)
    } else {
        if !sep(10, b" T") || !sep(13, b":") || !sep(16, b":") {
            return None;
        }
        (digits(11, 2)?, digits(14, 2)?, digits(17, 2)?)
    };
    if hh > 23 || mm > 59 || ss > 59 {
        return None;
    }
    Some(days_from_civil(y, m as u32, d as u32) * 86_400 + hh * 3600 + mm * 60 + ss)
}

/// A zone `minutes` east of UTC as EXIF's `OffsetTime` tags spell it:
/// `+HH:MM` or `-HH:MM`, UTC itself `+00:00`.
pub fn zone_text(minutes: i32) -> String {
    let sign = if minutes < 0 { '-' } else { '+' };
    let m = minutes.unsigned_abs();
    format!("{sign}{:02}:{:02}", m / 60, m % 60)
}

/// The place a file's GPS directory gives; none when it gives no
/// latitude and longitude, or one off the globe, or marks its fix void
/// (`GPSStatus` V), or gives 0,0 exactly, which is what a body with a
/// GPS and no fix writes rather than a place in the Gulf of Guinea. A
/// missing `Ref` reads as north or east; an altitude that will not read
/// is none, the place kept.
pub fn gps_of(gps: &::rawler::exif::ExifGPS) -> Option<Position> {
    if gps
        .gps_status
        .as_deref()
        .is_some_and(|s| s.trim().eq_ignore_ascii_case("v"))
    {
        return None;
    }
    let ratio =
        |r: &::rawler::formats::tiff::Rational| (r.d != 0).then(|| f64::from(r.n) / f64::from(r.d));
    let angle = |dms: &[::rawler::formats::tiff::Rational; 3], limit: f64| {
        let (d, m, s) = (ratio(&dms[0])?, ratio(&dms[1])?, ratio(&dms[2])?);
        let a = d + m / 60.0 + s / 3600.0;
        (a <= limit).then_some(a)
    };
    let side = |r: &Option<String>, neg: &str| {
        if r.as_deref()
            .is_some_and(|r| r.trim().eq_ignore_ascii_case(neg))
        {
            -1.0
        } else {
            1.0
        }
    };
    let lat = angle(gps.gps_latitude.as_ref()?, 90.0)? * side(&gps.gps_latitude_ref, "S");
    let lon = angle(gps.gps_longitude.as_ref()?, 180.0)? * side(&gps.gps_longitude_ref, "W");
    if lat == 0.0 && lon == 0.0 {
        return None;
    }
    let alt = gps.gps_altitude.as_ref().and_then(ratio).map(|a| {
        if gps.gps_altitude_ref == Some(1) {
            -a
        } else {
            a
        }
    });
    Position::new(lat, lon, alt)
}

/// The GPS directory a camera writes for `place`, as rawler reads
/// one: EXIF 2.3's version, the two angles as [`put_position`] writes
/// them, the altitude when known, and the datum.
pub fn gps_directory(place: Position) -> ::rawler::exif::ExifGPS {
    let side = |v: i64, pos: &str, neg: &str| if v < 0 { neg } else { pos }.to_string();
    ::rawler::exif::ExifGPS {
        gps_version_id: Some([2, 3, 0, 0]),
        gps_latitude_ref: Some(side(place.latitude, "N", "S")),
        gps_latitude: Some(dms(place.latitude)),
        gps_longitude_ref: Some(side(place.longitude, "E", "W")),
        gps_longitude: Some(dms(place.longitude)),
        gps_altitude_ref: place.altitude.map(|mm| u8::from(mm < 0)),
        gps_altitude: place
            .altitude
            .map(|mm| Rational::new(mm.unsigned_abs() as u32, 1000)),
        gps_map_datum: Some("WGS-84".into()),
        ..Default::default()
    }
}

/// `date` (as [`seconds_of`] reads it) moved by `by` seconds, in
/// EXIF's form. None when `date` is not a date.
pub fn shifted(date: &str, by: i64) -> Option<String> {
    Some(date_time_at(seconds_of(date)?.saturating_add(by)))
}

/// EXIF's `YYYY:MM:DD HH:MM:SS` as ISO 8601's `YYYY-MM-DDTHH:MM:SS`,
/// with no zone, since the camera gave none: the form XMP's dates
/// take. Anything not in EXIF's form comes back as it was.
pub fn iso_8601(exif: &str) -> String {
    let b = exif.as_bytes();
    if b.len() != 19 || b[4] != b':' || b[7] != b':' || b[10] != b' ' {
        return exif.to_string();
    }
    format!(
        "{}-{}-{}T{}",
        &exif[0..4],
        &exif[5..7],
        &exif[8..10],
        &exif[11..]
    )
}

/// `metadata` with the capture times it carries moved by `by`
/// seconds: `DateTimeOriginal` and `CreateDate` (EXIF's
/// `DateTimeDigitized`), each where it is there and is a date. What an
/// export of a frame whose camera's clock was off carries, so the
/// picture says when it was taken and not what the clock said. The
/// modify date is the export's own and [`payload`] sets it anyway.
pub fn with_capture_shifted(metadata: &RawMetadata, by: i64) -> RawMetadata {
    let mut out = metadata.clone();
    if by == 0 {
        return out;
    }
    for date in [&mut out.exif.date_time_original, &mut out.exif.create_date] {
        if let Some(moved) = date.as_deref().and_then(|d| shifted(d, by)) {
            *date = Some(moved);
        }
    }
    out
}

/// `metadata` naming the body as the camera wrote it (`camera`, the
/// frame's [`Shot::camera`](crate::raw::Shot::camera)), for an export's
/// `Make` and `Model`: rawler's metadata has the decoder's tidied
/// names, by which another program takes an export for another camera's
/// than the camera's own JPEG. A name the file lacks leaves the tidied
/// one. For the copy an export is written from only: whatever matches a
/// body by name reads the tidied names.
pub fn name_camera(metadata: &mut RawMetadata, camera: Option<&crate::raw::CameraTags>) {
    let Some(camera) = camera else { return };
    for (name, own) in [
        (&mut metadata.make, &camera.make),
        (&mut metadata.model, &camera.model),
    ] {
        if !own.trim().is_empty() {
            name.clone_from(own);
        }
    }
}

/// A lens as an export names it: who made it, when that is known, and
/// its name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LensName {
    pub make: Option<String>,
    pub model: String,
}

/// `metadata` naming `lens` where the source names no lens: the lens
/// the engine resolved for the file, or the one picked by hand, as
/// `LensModel`, and its maker as `LensMake` where the source has none.
/// A source's own `LensModel` is never written over, nor its
/// `LensMake`: the camera's word stands. Every writer of an export's
/// tags ([`payload`], [`write_rgb16_tiff`], the linear DNG) carries the
/// metadata's lens, so naming it here names it in each.
pub fn name_lens(metadata: &mut RawMetadata, lens: &LensName) {
    let blank = |s: &Option<String>| s.as_deref().is_none_or(|s| s.trim().is_empty());
    let model = lens.model.trim();
    if model.is_empty() || !blank(&metadata.exif.lens_model) {
        return;
    }
    metadata.exif.lens_model = Some(model.to_string());
    if blank(&metadata.exif.lens_make)
        && let Some(make) = lens
            .make
            .as_deref()
            .map(str::trim)
            .filter(|m| !m.is_empty())
    {
        metadata.exif.lens_make = Some(make.to_string());
    }
}

/// One value of a lens specification as exiftool prints it: at most
/// four decimals, trailing zeros dropped. None for a zero or unknown
/// (0/0) value, which a lens with no electronics writes, and for one
/// so near zero that it would print as 0.
fn spec_number(r: &Rational) -> Option<String> {
    if r.n == 0 || r.d == 0 {
        return None;
    }
    let text = format!("{:.4}", f64::from(r.n) / f64::from(r.d));
    let text = text.trim_end_matches('0').trim_end_matches('.');
    (text != "0").then(|| text.to_string())
}

/// A lens specification (`LensSpecification`, the shortest and longest
/// focal lengths, then the largest apertures at each) as exiftool
/// prints `LensInfo`: "9.4-25.7mm f/1.8-2.8" for a zoom, "18.3mm
/// f/2.8" when both ends are the same. None when any of the four
/// values is zero or unknown.
pub fn lens_from_spec(spec: &[Rational; 4]) -> Option<String> {
    let [wide, tele, bright, dim] = [
        spec_number(&spec[0])?,
        spec_number(&spec[1])?,
        spec_number(&spec[2])?,
        spec_number(&spec[3])?,
    ];
    let range = |a: String, b: String| if a == b { a } else { format!("{a}-{b}") };
    Some(format!("{}mm f/{}", range(wide, tele), range(bright, dim)))
}

/// `metadata` naming the lens its own `LensSpecification` describes
/// where it names none, as `LensModel`: a reader such as iOS Photos
/// shows a lens by that tag alone. A `LensModel` the file states always
/// stands, and so does one [`name_lens`] gave, so this goes after it.
/// The values are the file's own, so they cannot name the wrong lens;
/// a specification with a zero or unknown value (what an adapted
/// manual lens writes) names nothing. `LensMake` is left as it is.
pub fn name_lens_from_spec(metadata: &mut RawMetadata) {
    let blank = |s: &Option<String>| s.as_deref().is_none_or(|s| s.trim().is_empty());
    if !blank(&metadata.exif.lens_model) {
        return;
    }
    if let Some(name) = metadata.exif.lens_spec.as_ref().and_then(lens_from_spec) {
        metadata.exif.lens_model = Some(name);
    }
}

/// The days in month `m` (1 to 12) of year `y`, by the Gregorian rule.
fn days_in_month(y: i64, m: u32) -> i64 {
    match m {
        2 if y % 4 == 0 && (y % 100 != 0 || y % 400 == 0) => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

/// A proleptic Gregorian date to days since 1970-01-01: the inverse
/// of [`civil_from_days`], by the same author.
fn days_from_civil(y: i64, m: u32, d: u32) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y.rem_euclid(400);
    let m = i64::from(m);
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + i64::from(d) - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// Days since 1970-01-01 to a proleptic Gregorian date. Howard
/// Hinnant's algorithm, exact for any day the era holds.
fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if m <= 2 { y + 1 } else { y }, m, d)
}

fn encode<E: std::fmt::Display>(e: E) -> Error {
    Error::Encode(e.to_string())
}

#[cfg(test)]
mod tests;
