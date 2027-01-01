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
mod tests {
    use super::*;
    use ::rawler::exif::Exif;
    use ::rawler::formats::tiff::reader::TiffReader;
    use ::rawler::formats::tiff::{GenericTiffReader, IFD, Rational};

    fn metadata() -> RawMetadata {
        RawMetadata {
            exif: Exif {
                orientation: Some(8),
                artist: Some(String::new()),
                copyright: None,
                owner_name: Some(String::new()),
                exposure_time: Some(Rational::new(1, 250)),
                fnumber: Some(Rational::new(28, 10)),
                iso_speed_ratings: Some(800),
                date_time_original: Some("2026:09:01 10:20:30".into()),
                modify_date: Some("2026:09:01 10:20:30".into()),
                focal_length: Some(Rational::new(50, 1)),
                lens_model: Some("RF50mm F1.8 STM".into()),
                color_space: Some(1),
                ..Exif::default()
            },
            model: "EOS R6m2".into(),
            make: "Canon".into(),
            lens: None,
            unique_image_id: None,
            rating: None,
        }
    }

    fn read(bytes: &[u8]) -> (IFD, IFD) {
        let reader = GenericTiffReader::new_with_buffer(bytes, 0, 0, None).unwrap();
        let root = reader.root_ifd().clone();
        let exif = root
            .get_sub_ifd(TiffCommonTag::ExifIFDPointer)
            .expect("an EXIF directory")
            .clone();
        (root, exif)
    }

    fn text(ifd: &IFD, tag: impl Into<u16>) -> Option<String> {
        ifd.get_entry(tag.into())
            .and_then(|e| e.value.as_string().cloned())
    }

    /// The body's own names go over the tidied ones, less their padding
    /// and nothing else; one the file lacks leaves the tidied one, and a
    /// source with neither is as it was.
    #[test]
    fn an_export_s_make_and_model_are_the_camera_s_own() {
        use crate::raw::CameraTags;
        let named = |make: &str, model: &str| {
            let mut m = metadata();
            name_camera(&mut m, CameraTags::new(make, model).as_ref());
            let (root, _) = read(&payload(&provenance(&m, None)).unwrap());
            let text = |tag| text(&root, tag).unwrap();
            (text(ExifTag::Make), text(ExifTag::Model))
        };
        let pair = |a: &str, b: &str| (a.to_string(), b.to_string());
        assert_eq!(
            named("RICOH IMAGING COMPANY, LTD.  ", "PENTAX KP\0\0"),
            pair("RICOH IMAGING COMPANY, LTD.", "PENTAX KP")
        );
        assert_eq!(
            named("NIKON CORPORATION", "NIKON ZR"),
            pair("NIKON CORPORATION", "NIKON ZR")
        );
        assert_eq!(named("", "Canon EOS R6m2"), pair("Canon", "Canon EOS R6m2"));
        assert_eq!(named(" ", "\0"), pair("Canon", "EOS R6m2"));
    }

    #[test]
    fn the_source_is_copied_and_the_export_says_what_it_is() {
        let m = metadata();
        let bytes = payload(&Provenance {
            metadata: &m,
            software: "greycard test",
            width: 640,
            height: 480,
            srgb: false,
            written: Some(UNIX_EPOCH + std::time::Duration::from_secs(1_800_000_000)),
            source_name: Some("IMG_0001.CR3"),
            output: None,
            edit: None,
            rights: &NO_RIGHTS,
            focal_length_35mm: None,
        })
        .unwrap();
        let (root, exif) = read(&bytes);
        assert_eq!(
            text(&root, ORIGINAL_RAW_FILE_NAME).as_deref(),
            Some("IMG_0001.CR3")
        );
        // The export's own.
        assert_eq!(
            root.get_entry(ExifTag::Orientation).unwrap().force_u16(0),
            1
        );
        assert_eq!(
            text(&root, ExifTag::Software).as_deref(),
            Some("greycard test")
        );
        assert_eq!(text(&root, ExifTag::Make).as_deref(), Some("Canon"));
        assert_eq!(text(&root, ExifTag::Model).as_deref(), Some("EOS R6m2"));
        assert_eq!(
            text(&root, ExifTag::ModifyDate).as_deref(),
            Some("2027:01:15 08:00:00")
        );
        assert!(
            root.get_entry(ExifTag::Artist).is_none(),
            "a blank artist is left out"
        );
        assert!(root.get_entry(ExifTag::Copyright).is_none());
        assert!(exif.get_entry(ExifTag::OwnerName).is_none());
        assert_eq!(exif.get_entry(PIXEL_X_DIMENSION).unwrap().force_u32(0), 640);
        assert_eq!(exif.get_entry(PIXEL_Y_DIMENSION).unwrap().force_u32(0), 480);
        assert_eq!(
            exif.get_entry(ExifTag::ColorSpace).unwrap().force_u16(0),
            0xFFFF
        );
        assert_eq!(text(&exif, ExifTag::OffsetTime).as_deref(), Some("+00:00"));
        // The source's.
        assert_eq!(
            text(&exif, ExifTag::DateTimeOriginal).as_deref(),
            Some("2026:09:01 10:20:30")
        );
        assert_eq!(
            text(&exif, ExifTag::LensModel).as_deref(),
            Some("RF50mm F1.8 STM")
        );
        assert_eq!(
            exif.get_entry(ExifTag::ISOSpeedRatings)
                .unwrap()
                .force_u16(0),
            800
        );
        match &exif.get_entry(ExifTag::FNumber).unwrap().value {
            Value::Rational(r) => assert_eq!((r[0].n, r[0].d), (28, 10)),
            other => panic!("{other:?}"),
        }
        match &exif.get_entry(ExifTag::ExposureTime).unwrap().value {
            Value::Rational(r) => assert_eq!((r[0].n, r[0].d), (1, 250)),
            other => panic!("{other:?}"),
        }
    }

    /// A source that names no lens is given the lens named: in the
    /// payload (a JPEG's, a PNG's, a WebP's) and in a TIFF, `LensModel`
    /// and `LensMake`. A source's own is never written over.
    #[test]
    fn the_lens_named_goes_where_the_source_names_none() {
        let fa = LensName {
            make: Some("Pentax".into()),
            model: "smc PENTAX-FA 35mm F2 AL".into(),
        };
        let provenance = |m| Provenance {
            metadata: m,
            software: "greycard test",
            width: 2,
            height: 1,
            srgb: true,
            written: None,
            source_name: None,
            output: None,
            edit: None,
            rights: &NO_RIGHTS,
            focal_length_35mm: None,
        };
        let lens_of = |exif: &IFD| {
            (
                text(exif, ExifTag::LensMake),
                text(exif, ExifTag::LensModel),
            )
        };
        let mut none = metadata();
        none.exif.lens_model = None;
        name_lens(&mut none, &fa);
        let named = (
            Some("Pentax".into()),
            Some("smc PENTAX-FA 35mm F2 AL".into()),
        );
        let (_, exif) = read(&payload(&provenance(&none)).unwrap());
        assert_eq!(lens_of(&exif), named);
        let mut tiff = Cursor::new(Vec::new());
        write_rgb16_tiff(&mut tiff, 2, 1, &[0; 6], None, Some(&provenance(&none))).unwrap();
        let (_, exif) = read(&tiff.into_inner());
        assert_eq!(lens_of(&exif), named);

        // The source's lens stands, and its blank maker is not filled
        // from another lens's.
        let mut own = metadata();
        name_lens(&mut own, &fa);
        let (_, exif) = read(&payload(&provenance(&own)).unwrap());
        assert_eq!(lens_of(&exif), (None, Some("RF50mm F1.8 STM".into())));
        // A blank tag is no lens, and a blank name names none.
        let mut blank = metadata();
        blank.exif.lens_model = Some("  ".into());
        blank.exif.lens_make = Some("Sigma".into());
        name_lens(&mut blank, &fa);
        assert_eq!(
            (
                blank.exif.lens_make.as_deref(),
                blank.exif.lens_model.as_deref()
            ),
            (Some("Sigma"), Some("smc PENTAX-FA 35mm F2 AL"))
        );
        let mut unnamed = metadata();
        unnamed.exif.lens_model = None;
        name_lens(
            &mut unnamed,
            &LensName {
                make: Some("Pentax".into()),
                model: " ".into(),
            },
        );
        assert_eq!(
            (unnamed.exif.lens_make, unnamed.exif.lens_model),
            (None, None)
        );
    }

    /// The lens specification a file carries names its lens as exiftool
    /// prints `LensInfo`, in a zoom's range or a prime's one length, and
    /// goes into an export as `LensModel` where the source has none.
    #[test]
    fn the_lens_specification_names_a_lens_the_source_does_not() {
        let spec = |v: [(u32, u32); 4]| v.map(|(n, d)| Rational::new(n, d));
        let zoom = spec([(94, 10), (257, 10), (18, 10), (28, 10)]);
        let prime = spec([(183, 10), (183, 10), (28, 10), (28, 10)]);
        assert_eq!(
            lens_from_spec(&zoom).as_deref(),
            Some("9.4-25.7mm f/1.8-2.8")
        );
        assert_eq!(lens_from_spec(&prime).as_deref(), Some("18.3mm f/2.8"));
        let whole = spec([(24, 1), (70, 1), (28, 10), (28, 10)]);
        assert_eq!(lens_from_spec(&whole).as_deref(), Some("24-70mm f/2.8"));

        let mut m = metadata();
        m.exif.lens_model = None;
        m.exif.lens_spec = Some(zoom);
        name_lens_from_spec(&mut m);
        let (_, exif) = read(
            &payload(&Provenance {
                metadata: &m,
                software: "greycard test",
                width: 2,
                height: 1,
                srgb: true,
                written: None,
                source_name: None,
                output: None,
                edit: None,
                rights: &NO_RIGHTS,
                focal_length_35mm: None,
            })
            .unwrap(),
        );
        assert_eq!(
            text(&exif, ExifTag::LensModel).as_deref(),
            Some("9.4-25.7mm f/1.8-2.8")
        );
        assert_eq!(text(&exif, ExifTag::LensMake), None, "no maker is made up");
    }

    /// A name the file states, or one named before, stands over the
    /// specification; a blank one does not.
    #[test]
    fn a_lens_the_source_names_wins_over_its_specification() {
        let zoom = [(94, 10), (257, 10), (18, 10), (28, 10)].map(|(n, d)| Rational::new(n, d));
        let mut own = metadata();
        own.exif.lens_spec = Some(zoom);
        name_lens_from_spec(&mut own);
        assert_eq!(own.exif.lens_model.as_deref(), Some("RF50mm F1.8 STM"));

        let mut blank = metadata();
        blank.exif.lens_model = Some("  ".into());
        blank.exif.lens_spec = Some(zoom);
        name_lens_from_spec(&mut blank);
        assert_eq!(
            blank.exif.lens_model.as_deref(),
            Some("9.4-25.7mm f/1.8-2.8")
        );

        let mut named = metadata();
        named.exif.lens_model = None;
        named.exif.lens_spec = Some(zoom);
        name_lens(
            &mut named,
            &LensName {
                make: None,
                model: "Found 35mm".into(),
            },
        );
        name_lens_from_spec(&mut named);
        assert_eq!(named.exif.lens_model.as_deref(), Some("Found 35mm"));
    }

    /// A zero or unknown (0/0) value, which an adapted manual lens
    /// writes, names nothing, nor does one that would print as 0, nor
    /// no specification.
    #[test]
    fn a_specification_with_a_zero_or_unknown_value_names_nothing() {
        let good = [(94, 10), (257, 10), (18, 10), (28, 10)];
        for at in 0..4 {
            for bad in [(0, 1), (0, 0), (5, 0), (1, 100_000), (4, 100_000)] {
                let mut v = good;
                v[at] = bad;
                let mut m = metadata();
                m.exif.lens_model = None;
                m.exif.lens_spec = Some(v.map(|(n, d)| Rational::new(n, d)));
                name_lens_from_spec(&mut m);
                assert_eq!(m.exif.lens_model, None, "value {at} is {bad:?}");
            }
        }
        let mut none = metadata();
        none.exif.lens_model = None;
        none.exif.lens_spec = None;
        name_lens_from_spec(&mut none);
        assert_eq!(none.exif.lens_model, None);
    }

    #[test]
    fn srgb_is_said_and_no_time_leaves_the_date_out() {
        let m = metadata();
        let bytes = payload(&Provenance {
            metadata: &m,
            software: "greycard test",
            width: 1,
            height: 1,
            srgb: true,
            written: None,
            source_name: None,
            output: None,
            edit: None,
            rights: &NO_RIGHTS,
            focal_length_35mm: None,
        })
        .unwrap();
        let (root, exif) = read(&bytes);
        assert!(root.get_entry(ORIGINAL_RAW_FILE_NAME).is_none());
        assert_eq!(exif.get_entry(ExifTag::ColorSpace).unwrap().force_u16(0), 1);
        assert!(root.get_entry(ExifTag::ModifyDate).is_none());
        assert!(exif.get_entry(ExifTag::OffsetTime).is_none());
    }

    #[test]
    fn a_tiff_keeps_its_bits_and_its_tags() {
        let (w, h) = (37u32, 300u32);
        let data: Vec<u16> = (0..w * h * 3)
            .map(|i| (i.wrapping_mul(2654435761) >> 8) as u16)
            .collect();
        let m = metadata();
        let icc = b"not really a profile".to_vec();
        let mut file = Cursor::new(Vec::new());
        write_rgb16_tiff(
            &mut file,
            w,
            h,
            &data,
            Some(&icc),
            Some(&Provenance {
                metadata: &m,
                software: "greycard test",
                width: w,
                height: h,
                srgb: true,
                written: None,
                source_name: Some("a.dng"),
                output: Some("TIFF 16-bit, Rec.2020"),
                edit: Some("{\"version\": 2}"),
                rights: &NO_RIGHTS,
                focal_length_35mm: None,
            }),
        )
        .unwrap();
        let bytes = file.into_inner();
        // The XMP is in, and the image crate reads it back.
        use image::ImageDecoder;
        let xmp = image::ImageReader::new(Cursor::new(&bytes))
            .with_guessed_format()
            .unwrap()
            .into_decoder()
            .unwrap()
            .xmp_metadata()
            .unwrap()
            .expect("an XMP packet");
        let xmp = String::from_utf8(xmp).unwrap();
        assert!(
            xmp.contains("<greycard:Source>a.dng</greycard:Source>"),
            "{xmp}"
        );
        assert!(xmp.contains("<greycard:Edit>{\"version\": 2}</greycard:Edit>"));
        // The image crate reads it back, sample for sample.
        let back = image::load_from_memory(&bytes).unwrap().into_rgb16();
        assert_eq!((back.width(), back.height()), (w, h));
        assert_eq!(back.as_raw(), &data);
        let (root, exif) = read(&bytes);
        match &root.get_entry(ExifTag::IccProfile).unwrap().value {
            Value::Undefined(v) => assert_eq!(v, &icc),
            other => panic!("{other:?}"),
        }
        assert_eq!(
            root.get_entry(ExifTag::Orientation).unwrap().force_u16(0),
            1
        );
        assert_eq!(
            text(&exif, ExifTag::LensModel).as_deref(),
            Some("RF50mm F1.8 STM")
        );
        // More than one strip, since the height asks for it.
        assert!(root.get_entry(TiffCommonTag::StripOffsets).unwrap().count() > 1);
        // The wrong number of samples is refused.
        assert!(write_rgb16_tiff(Cursor::new(Vec::new()), w, h, &data[1..], None, None).is_err());
    }

    /// An 8-bit TIFF is the 16-bit one's file, tag for tag and value for
    /// value, but for its BitsPerSample and its strips' places and
    /// sizes; its samples read back as written, in RGB and in grey.
    #[test]
    fn an_8_bit_tiff_is_the_16_bit_one_but_for_its_samples() {
        let (w, h) = (37u32, 300u32);
        let m = metadata();
        let icc = b"not really a profile".to_vec();
        let rights = Rights {
            author: Some("A. Author".into()),
            copyright: Some("(c) A. Author".into()),
            caption: Some("A caption".into()),
            city: Some("A city".into()),
            ..Rights::default()
        };
        let provenance = Provenance {
            metadata: &m,
            software: "greycard test",
            width: w,
            height: h,
            srgb: false,
            written: None,
            source_name: Some("a.dng"),
            output: Some("TIFF, ProPhoto RGB"),
            edit: Some("{\"version\": 2}"),
            rights: &rights,
            focal_length_35mm: None,
        };
        let tags = Tags::Provenance(&provenance);
        // Offsets differ with the strips' sizes, and so where each value
        // lies; the tags and their values must not.
        let placed = [
            u16::from(TiffCommonTag::BitsPerSample),
            TiffCommonTag::StripOffsets.into(),
            TiffCommonTag::StripByteCounts.into(),
            TiffCommonTag::ExifIFDPointer.into(),
            ExifTag::GPSInfo.into(),
        ];
        let kept = |ifd: &IFD| -> Vec<(u16, Value)> {
            ifd.entries()
                .values()
                .filter(|e| !placed.contains(&e.tag))
                .map(|e| (e.tag, e.value.clone()))
                .collect()
        };
        for channels in [3usize, 1] {
            let n = (w * h) as usize * channels;
            let eight: Vec<u8> = (0..n)
                .map(|i| (i.wrapping_mul(2654435761) >> 8) as u8)
                .collect();
            let sixteen: Vec<u16> = eight.iter().map(|&v| u16::from(v) * 257).collect();
            let (mut a, mut b) = (Cursor::new(Vec::new()), Cursor::new(Vec::new()));
            if channels == 3 {
                write_rgb8_tiff_tagged(&mut a, w, h, &eight, Some(&icc), tags).unwrap();
                write_rgb16_tiff_tagged(&mut b, w, h, &sixteen, Some(&icc), tags).unwrap();
            } else {
                write_grey8_tiff_tagged(&mut a, w, h, &eight, Some(&icc), tags).unwrap();
                write_grey16_tiff_tagged(&mut b, w, h, &sixteen, Some(&icc), tags).unwrap();
            }
            let (a, b) = (a.into_inner(), b.into_inner());
            let back = image::load_from_memory(&a).unwrap();
            assert_eq!(back.color().bits_per_pixel(), 8 * channels as u16);
            assert_eq!(back.as_bytes(), &eight[..], "{channels} channels");
            let ((root8, exif8), (root16, exif16)) = (read(&a), read(&b));
            assert_eq!(kept(&root8), kept(&root16), "{channels} channels");
            assert_eq!(kept(&exif8), kept(&exif16), "{channels} channels");
            let bits = root8.get_entry(TiffCommonTag::BitsPerSample).unwrap();
            assert_eq!(bits.count() as usize, channels);
            assert!((0..channels).all(|i| bits.force_u16(i) == 8));
            for tag in [TiffCommonTag::Compression, TiffCommonTag::Predictor] {
                assert!(root8.get_entry(tag).is_some(), "{tag:?}");
            }
            // As many strips as the 16-bit file's, so as many rows to one.
            let strips = |root: &IFD| root.get_entry(TiffCommonTag::StripOffsets).unwrap().count();
            assert_eq!(strips(&root8), strips(&root16));
            assert!(strips(&root8) > 1);
        }
        assert!(
            write_rgb8_tiff_tagged(Cursor::new(Vec::new()), w, h, &[0; 3], None, tags).is_err()
        );
    }

    /// A grey TIFF is one channel, read back sample for sample with its
    /// profile and its tags.
    #[test]
    fn a_grey_tiff_is_one_channel() {
        let (w, h) = (37u32, 300u32);
        let data: Vec<u16> = (0..w * h)
            .map(|i| (i.wrapping_mul(2654435761) >> 8) as u16)
            .collect();
        let m = metadata();
        let icc = b"not really a profile".to_vec();
        let mut file = Cursor::new(Vec::new());
        let provenance = Provenance {
            metadata: &m,
            software: "greycard test",
            width: w,
            height: h,
            srgb: false,
            written: None,
            source_name: Some("a.dng"),
            output: None,
            edit: None,
            rights: &NO_RIGHTS,
            focal_length_35mm: None,
        };
        let tags = Tags::Provenance(&provenance);
        write_grey16_tiff_tagged(&mut file, w, h, &data, Some(&icc), tags).unwrap();
        let bytes = file.into_inner();
        match image::load_from_memory(&bytes).unwrap() {
            image::DynamicImage::ImageLuma16(back) => {
                assert_eq!((back.width(), back.height()), (w, h));
                assert_eq!(back.as_raw(), &data);
            }
            other => panic!("{:?}", other.color()),
        }
        let (root, exif) = read(&bytes);
        let bits = root.get_entry(TiffCommonTag::BitsPerSample).unwrap();
        assert_eq!((bits.count(), bits.force_u16(0)), (1, 16));
        let kind = root.get_entry(TiffCommonTag::PhotometricInt).unwrap();
        assert_eq!(kind.force_u16(0), 1);
        match &root.get_entry(ExifTag::IccProfile).unwrap().value {
            Value::Undefined(v) => assert_eq!(v, &icc),
            other => panic!("{other:?}"),
        }
        assert!(text(&exif, ExifTag::LensModel).is_some());
        let short = Cursor::new(Vec::new());
        assert!(write_grey16_tiff_tagged(short, w, h, &data[1..], None, Tags::Nothing).is_err());
    }

    #[test]
    fn the_predictor_differences_along_the_row_by_channel() {
        let row = [10u16, 20, 30, 11, 25, 28, 9, 26, 65535];
        let two_rows: Vec<u16> = row.iter().chain(row.iter()).copied().collect();
        let d = horizontal_differences(&two_rows, row.len(), 3);
        let want = [10u16, 20, 30, 1, 5, 65534, 65534, 1, 65507];
        assert_eq!(&d[..9], &want);
        assert_eq!(&d[9..], &want, "each row starts afresh");
    }

    fn provenance<'a>(m: &'a RawMetadata, edit: Option<&'a str>) -> Provenance<'a> {
        Provenance {
            metadata: m,
            software: "greycard test",
            width: 4,
            height: 3,
            srgb: true,
            written: Some(UNIX_EPOCH + std::time::Duration::from_secs(1_800_000_000)),
            source_name: Some("Tom & Jerry <1>.CR3"),
            output: Some("JPEG quality 88"),
            edit,
            rights: &NO_RIGHTS,
            focal_length_35mm: None,
        }
    }

    #[test]
    fn the_packet_says_what_it_should_and_escapes_what_it_must() {
        let m = metadata();
        let p = xmp(&provenance(&m, Some("{\"a\": \"<b>\"}")), None);
        assert!(p.starts_with("<?xpacket begin=\"\u{feff}\""));
        assert!(p.contains("<xmp:CreatorTool>greycard test</xmp:CreatorTool>"));
        assert!(
            p.contains("<xmp:ModifyDate>2027-01-15T08:00:00Z</xmp:ModifyDate>"),
            "{p}"
        );
        assert!(p.contains("<greycard:Source>Tom &amp; Jerry &lt;1&gt;.CR3</greycard:Source>"));
        assert!(p.contains("<greycard:Edit>{\"a\": \"&lt;b&gt;\"}</greycard:Edit>"));
        assert!(p.contains(&format!("xmlns:greycard=\"{NAMESPACE}\"")));
        // Too long for the limit: the edit goes, and the packet says so.
        let long = "x".repeat(1000);
        let short = xmp(&provenance(&m, Some(&long)), Some(800));
        assert!(!short.contains("<greycard:Edit>") && short.contains("<greycard:Note>"));
        assert!(short.len() <= 800, "{}", short.len());
        assert!(xmp(&provenance(&m, Some(&long)), Some(4000)).contains("<greycard:Edit>"));
    }

    /// A packet as long as a JPEG's segment holds is written, the
    /// segment's length at its largest; one a byte longer is left out,
    /// and the picture comes back as it went in.
    #[test]
    fn a_packet_too_long_for_a_jpeg_is_left_out() {
        use image::codecs::jpeg::JpegEncoder;
        use image::{ExtendedColorType, ImageEncoder};
        let mut jpeg = Vec::new();
        JpegEncoder::new(&mut jpeg)
            .write_image(&[128; 4 * 3 * 3], 4, 3, ExtendedColorType::Rgb8)
            .unwrap();
        let full = with_packet(jpeg.clone(), |_| "x".repeat(JPEG_PACKET_LIMIT));
        assert_eq!(full.len(), jpeg.len() + 2 + 65_535);
        let header = full
            .windows(XMP_HEADER.len())
            .position(|w| w == XMP_HEADER)
            .expect("the packet is in");
        assert_eq!(full[header - 4..header], [0xFF, 0xE1, 0xFF, 0xFF]);
        let over = with_packet(jpeg.clone(), |_| "x".repeat(JPEG_PACKET_LIMIT + 1));
        assert!(over == jpeg, "{} bytes, not {}", over.len(), jpeg.len());
    }

    /// The packet goes into a JPEG and a PNG the image crate wrote, and
    /// the image crate reads it back with the EXIF and the pixels intact.
    #[test]
    fn a_jpeg_and_a_png_take_the_packet() {
        use image::codecs::{jpeg::JpegEncoder, png::PngEncoder};
        use image::{ExtendedColorType, ImageDecoder, ImageEncoder};
        let m = metadata();
        let pv = provenance(&m, Some("{\"version\": 2}"));
        let exif = payload(&pv).unwrap();
        let px: Vec<u8> = (0..4 * 3 * 3).map(|i| (i * 7) as u8).collect();
        let mut jpeg = Vec::new();
        {
            let mut enc = JpegEncoder::new_with_quality(&mut jpeg, 95);
            enc.set_icc_profile(vec![1, 2, 3, 4]).unwrap();
            enc.set_exif_metadata(exif.clone()).unwrap();
            enc.write_image(&px, 4, 3, ExtendedColorType::Rgb8).unwrap();
        }
        let mut png = Vec::new();
        {
            let mut enc = PngEncoder::new(&mut png);
            enc.set_exif_metadata(exif).unwrap();
            enc.write_image(&px, 4, 3, ExtendedColorType::Rgb8).unwrap();
        }
        for (name, bytes) in [("jpeg", with_xmp(jpeg, &pv)), ("png", with_xmp(png, &pv))] {
            let mut dec = image::ImageReader::new(Cursor::new(&bytes))
                .with_guessed_format()
                .unwrap()
                .into_decoder()
                .unwrap();
            let xmp = String::from_utf8(dec.xmp_metadata().unwrap().expect(name)).unwrap();
            assert!(
                xmp.contains("<greycard:Edit>{\"version\": 2}</greycard:Edit>"),
                "{name}"
            );
            let exif = dec.exif_metadata().unwrap().expect("the EXIF stays");
            let (root, _) = read(&exif);
            assert_eq!(text(&root, ExifTag::Make).as_deref(), Some("Canon"));
            let back = image::DynamicImage::from_decoder(dec).unwrap().to_rgb8();
            assert_eq!((back.width(), back.height()), (4, 3), "{name}");
            if name == "png" {
                assert_eq!(back.as_raw(), &px);
            }
        }
        // Something else is left alone.
        assert_eq!(with_xmp(vec![1, 2, 3], &pv), vec![1, 2, 3]);
        assert_eq!(crc32(b"IEND"), 0xAE42_6082);
    }

    #[test]
    fn dates() {
        assert_eq!(date_time(0), "1970:01:01 00:00:00");
        assert_eq!(date_time(951_782_400), "2000:02:29 00:00:00");
        assert_eq!(date_time(951_782_400 + 86_399), "2000:02:29 23:59:59");
        assert_eq!(date_time(1_757_808_000), "2025:09:14 00:00:00");
        assert_eq!(civil_from_days(-1), (1969, 12, 31));
    }

    #[test]
    fn a_capture_time_reads_in_every_spelling_and_moves_by_seconds() {
        // EXIF's, the index's and ISO 8601's spellings are one time.
        let exif = seconds_of("2026:09:01 10:20:30").unwrap();
        assert_eq!(seconds_of("2026-09-01 10:20:30"), Some(exif));
        assert_eq!(seconds_of("2026-09-01T10:20:30"), Some(exif));
        assert_eq!(seconds_of("2026-09-01T10:20:30.45+02:00"), Some(exif));
        assert_eq!(date_time_at(exif), "2026:09:01 10:20:30");
        assert_eq!(
            seconds_of("2026-09-01"),
            Some(exif - 10 * 3600 - 20 * 60 - 30)
        );
        // Round trips across the calendar, either side of the epoch.
        for secs in [0, -1, 951_782_400, 4_102_444_799, -2_208_988_800] {
            assert_eq!(seconds_of(&date_time_at(secs)), Some(secs), "{secs}");
        }
        // Five minutes on, across midnight and a leap day, and back
        // across a new year.
        assert_eq!(
            shifted("2024:02:28 23:58:00", 300).as_deref(),
            Some("2024:02:29 00:03:00")
        );
        assert_eq!(
            shifted("2026-01-01 00:02:00", -300).as_deref(),
            Some("2025:12:31 23:57:00")
        );
        // A clock that wrote nothing, or nonsense, is no date.
        for bad in [
            "",
            "    :  :     :  :  ",
            "0000:00:00 00:00:00",
            "2026:13:01 00:00:00",
            "2026:09:01 25:00:00",
            "2026:09:01 10:20",
            "2026/09/01 10:20:30",
            // No such day, and one of each separator.
            "2026-02-30 10:00:00",
            "2026-02-29",
            "2026-04-31",
            "2026:09-01 10:20:30",
            "2026-09:01",
        ] {
            assert_eq!(seconds_of(bad), None, "{bad:?}");
        }
        // A leap year's last of February is a day.
        assert!(seconds_of("2024-02-29 12:00:00").is_some());
        assert!(seconds_of("2000:02:29 12:00:00").is_some());
        assert_eq!(seconds_of("1900:02:29 12:00:00"), None);
        assert_eq!(iso_8601("2026:09:01 10:20:30"), "2026-09-01T10:20:30");
        assert_eq!(iso_8601("2026-09-01"), "2026-09-01");
    }

    #[test]
    fn a_shifted_export_carries_the_corrected_capture_time() {
        let mut m = metadata();
        m.exif.create_date = Some("2026:09:01 10:20:30".into());
        let moved = with_capture_shifted(&m, 5 * 60);
        let bytes = payload(&Provenance {
            metadata: &moved,
            software: "greycard test",
            width: 1,
            height: 1,
            srgb: true,
            written: None,
            source_name: None,
            output: None,
            edit: None,
            rights: &NO_RIGHTS,
            focal_length_35mm: None,
        })
        .unwrap();
        let (_, exif) = read(&bytes);
        assert_eq!(
            text(&exif, ExifTag::DateTimeOriginal).as_deref(),
            Some("2026:09:01 10:25:30")
        );
        assert_eq!(
            text(&exif, ExifTag::CreateDate).as_deref(),
            Some("2026:09:01 10:25:30")
        );
        // No shift is the source as it was, and a missing date stays
        // missing.
        assert_eq!(with_capture_shifted(&m, 0), m);
        m.exif.create_date = None;
        assert_eq!(with_capture_shifted(&m, 60).exif.create_date, None);
    }

    /// A place written as a GPS directory reads back as itself to well
    /// under a millionth of a degree, on every side of the globe, with
    /// and without an altitude.
    #[test]
    fn a_place_reads_back_from_its_gps_directory() {
        for place in [
            at(50.829612, -0.857104, Some(3.2)),
            at(-33.856784, 151.215297, Some(-12.5)),
            at(90.0, -180.0, None),
            at(-0.000001, 0.000001, Some(0.0)),
        ] {
            let dir = gps_directory(place);
            assert_eq!(dir.gps_map_datum.as_deref(), Some("WGS-84"));
            let back = super::gps_of(&dir).unwrap();
            assert!(
                (back.latitude() - place.latitude()).abs() < 2e-7,
                "{place:?} {back:?}"
            );
            assert!(
                (back.longitude() - place.longitude()).abs() < 2e-7,
                "{place:?} {back:?}"
            );
            assert_eq!(back.altitude(), place.altitude(), "{place:?}");
        }
        let dir = gps_directory(at(-33.5, -70.25, Some(-1.0)));
        assert_eq!(dir.gps_latitude_ref.as_deref(), Some("S"));
        assert_eq!(dir.gps_longitude_ref.as_deref(), Some("W"));
        assert_eq!(dir.gps_altitude_ref, Some(1));
    }

    /// What a camera writes with no fix is no place: a void status, a
    /// latitude with no longitude, 0,0 exactly, or an angle off the
    /// globe. A ref in lower case is read, and none is north or east.
    #[test]
    fn a_gps_directory_without_a_fix_is_no_place() {
        let fix = gps_directory(at(10.0, 20.0, None));
        let void = ::rawler::exif::ExifGPS {
            gps_status: Some("V".into()),
            ..fix.clone()
        };
        assert_eq!(super::gps_of(&void), None);
        assert!(
            super::gps_of(&::rawler::exif::ExifGPS {
                gps_status: Some("A".into()),
                ..fix.clone()
            })
            .is_some()
        );
        let half = ::rawler::exif::ExifGPS {
            gps_longitude: None,
            ..fix.clone()
        };
        assert_eq!(super::gps_of(&half), None);
        assert_eq!(super::gps_of(&gps_directory(at(0.0, 0.0, Some(5.0)))), None);
        assert_eq!(super::gps_of(&::rawler::exif::ExifGPS::default()), None);
        let off = ::rawler::exif::ExifGPS {
            gps_longitude: Some([
                Rational::new(200, 1),
                Rational::new(0, 1),
                Rational::new(0, 1),
            ]),
            ..fix.clone()
        };
        assert_eq!(super::gps_of(&off), None);
        let unsided = ::rawler::exif::ExifGPS {
            gps_latitude_ref: None,
            gps_longitude_ref: Some("w".into()),
            ..fix
        };
        let p = super::gps_of(&unsided).unwrap();
        assert_eq!((p.latitude(), p.longitude()), (10.0, -20.0));
    }

    /// Text given for a right: trimmed, its control characters spaces,
    /// cut on a character at the cap, and nothing for blank.
    #[test]
    fn a_statement_is_read_as_written_text() {
        assert_eq!(statement("  Jo Doe \n").as_deref(), Some("Jo Doe"));
        assert_eq!(statement("a\tb\0c").as_deref(), Some("a b c"));
        assert_eq!(
            statement("© Jo\u{FFFE}Doe\u{FFFF}\u{1}").as_deref(),
            Some("© Jo Doe")
        );
        assert_eq!(statement(""), None);
        assert_eq!(statement(" \n\t "), None);
        // Two-byte characters across the cap: cut before the one that
        // would straddle it.
        let long = "é".repeat(STATEMENT_MAX);
        let cut = statement(&long).unwrap();
        assert_eq!(cut.len(), STATEMENT_MAX);
        assert!(cut.chars().all(|c| c == 'é'));
        let odd = format!("x{long}");
        assert_eq!(statement(&odd).unwrap().len(), STATEMENT_MAX - 1);
        // A list of no names is no author; a notice is a notice.
        assert_eq!(Rights::new(" ; ;", ";").author, None);
        assert_eq!(Rights::new(" ; ;", ";").copyright.as_deref(), Some(";"));
        assert!(Rights::new("", " ").is_empty());
    }

    /// Text with characters XML 1.0 has no place for, in the rights and
    /// in the source's name, still makes a packet a strict reader parses,
    /// each of them a space; ordinary text is escaped as it always was.
    #[test]
    fn a_packet_of_text_xml_refuses_still_parses() {
        let m = metadata();
        let odd = "Jo\u{FFFE}Doe\u{FFFF} & <co>\u{1}\u{1F}";
        let r = Rights::new(odd, odd);
        let p = Provenance {
            source_name: Some("IMG\u{FFFF}\u{2}_0001.CR3"),
            rights: &r,
            ..provenance(&m, Some("{\"a\": \"\u{FFFE}\"}"))
        };
        for packet in [xmp(&p, None), rights_xmp(&r).unwrap()] {
            let doc =
                roxmltree::Document::parse(&packet).unwrap_or_else(|e| panic!("{e}: {packet}"));
            let text: Vec<&str> = doc
                .descendants()
                .filter(|n| n.has_tag_name("li"))
                .filter_map(|n| n.text())
                .collect();
            assert!(text.contains(&"Jo Doe  & <co>"), "{text:?}");
        }
        let packet = xmp(&p, None);
        assert!(packet.contains("<greycard:Source>IMG  _0001.CR3</greycard:Source>"));
        assert_eq!(escape("Tom & Jerry\té\n"), "Tom &amp; Jerry\té\n");
    }

    fn rights() -> Rights {
        Rights::new(
            "Zoë Ångström; Jo Doe",
            "© 2026 Zoë Ångström & co <all rights>",
        )
    }

    /// Said, the user's author and copyright replace the camera's in the
    /// EXIF and are the XMP's `dc:creator` and `dc:rights`; unsaid, the
    /// camera's stand and the packet is as it was.
    #[test]
    fn the_users_rights_go_over_the_cameras() {
        let mut m = metadata();
        m.exif.artist = Some("Camera Owner".into());
        m.exif.copyright = Some("camera notice".into());
        let r = rights();
        let mine = Provenance {
            rights: &r,
            ..provenance(&m, None)
        };
        let (root, _) = read(&payload(&mine).unwrap());
        assert_eq!(
            text(&root, ExifTag::Artist).as_deref(),
            Some("Zoë Ångström; Jo Doe")
        );
        assert_eq!(
            text(&root, ExifTag::Copyright).as_deref(),
            Some("© 2026 Zoë Ångström & co <all rights>")
        );
        let p = xmp(&mine, None);
        assert!(p.contains(&format!("xmlns:dc=\"{DC}\"")), "{p}");
        assert!(p.contains(
            "<dc:creator>\n    <rdf:Seq>\n     <rdf:li>Zoë Ångström</rdf:li>\n     <rdf:li>Jo Doe</rdf:li>\n    </rdf:Seq>\n   </dc:creator>"
        ));
        assert!(p.contains(
            "<rdf:li xml:lang=\"x-default\">© 2026 Zoë Ångström &amp; co &lt;all rights&gt;</rdf:li>"
        ));

        // The author alone: the camera's notice stands in the EXIF, and
        // the XMP says only what the user did.
        let author = Rights::new("Jo Doe", "");
        let (root, _) = read(
            &payload(&Provenance {
                rights: &author,
                ..provenance(&m, None)
            })
            .unwrap(),
        );
        assert_eq!(text(&root, ExifTag::Artist).as_deref(), Some("Jo Doe"));
        assert_eq!(
            text(&root, ExifTag::Copyright).as_deref(),
            Some("camera notice")
        );

        // Nothing said: the camera's, and no `dc:` in the packet.
        let theirs = provenance(&m, None);
        let (root, _) = read(&payload(&theirs).unwrap());
        assert_eq!(
            text(&root, ExifTag::Artist).as_deref(),
            Some("Camera Owner")
        );
        assert_eq!(
            text(&root, ExifTag::Copyright).as_deref(),
            Some("camera notice")
        );
        assert!(!xmp(&theirs, None).contains("dc"));
    }

    /// The place an export's GPS directory gives, read as an index reads
    /// a file's.
    fn gps_in(root: &IFD) -> Option<Position> {
        ::rawler::exif::Exif::new(root)
            .ok()?
            .gps
            .as_ref()
            .and_then(super::gps_of)
    }

    fn near(a: Option<Position>, b: Position) -> bool {
        a.is_some_and(|a| {
            (a.latitude() - b.latitude()).abs() < 2e-7
                && (a.longitude() - b.longitude()).abs() < 2e-7
                && a.altitude() == b.altitude()
        })
    }

    /// A position the tests know is on the globe.
    fn at(lat: f64, lon: f64, alt: Option<f64>) -> Position {
        Position::new(lat, lon, alt).unwrap()
    }

    /// The test metadata with a camera's GPS directory at `camera`.
    fn metadata_at(camera: Position) -> RawMetadata {
        let mut m = metadata();
        m.exif.gps = Some(gps_directory(camera));
        m
    }

    /// A position the user set goes into the export's GPS directory over
    /// the camera's, from the source's tags and from the rights alone;
    /// unset, the camera's stands. It is the EXIF's alone: no packet is
    /// made for it.
    #[test]
    fn a_position_set_is_written_over_the_cameras_gps() {
        let camera = at(10.0, 20.0, None);
        let ours = at(50.829612, -0.857104, Some(3.2));
        let m = metadata_at(camera);
        let placed = Rights::default().with_position(Some(ours));
        let (root, _) = read(
            &payload(&Provenance {
                rights: &placed,
                ..provenance(&m, None)
            })
            .unwrap(),
        );
        assert!(near(gps_in(&root), ours), "{:?}", gps_in(&root));
        let (root, _) = read(&payload(&provenance(&m, None)).unwrap());
        assert!(near(gps_in(&root), camera), "the camera's stands");

        let bytes = rights_payload(&placed).unwrap().expect("a payload");
        let reader = GenericTiffReader::new_with_buffer(&bytes, 0, 0, None).unwrap();
        assert!(near(gps_in(reader.root_ifd()), ours));
        assert!(rights_xmp(&placed).is_none());
        let mut file = Cursor::new(Vec::new());
        write_rgb16_tiff_tagged(&mut file, 2, 2, &[0u16; 12], None, Tags::Rights(&placed)).unwrap();
        let bytes = file.into_inner();
        let reader = GenericTiffReader::new_with_buffer(&bytes, 0, 0, None).unwrap();
        assert!(near(gps_in(reader.root_ifd()), ours));
        // The settings' rights under a frame's position keep it.
        let over = placed.clone().over(&Rights::new("Jo", ""));
        assert_eq!(over.position, Some(ours));
        assert_eq!(Rights::new("Jo", "").over(&placed).position, Some(ours));
    }

    /// A position withheld leaves the camera's GPS directory out of the
    /// export, and with nothing else said it is nothing to write; a
    /// frame's withheld word stands over rights beneath it.
    #[test]
    fn a_position_withheld_leaves_the_cameras_gps_out() {
        let camera = at(10.0, 20.0, None);
        let m = metadata_at(camera);
        let withheld = Rights::default().with_position_withheld();
        let (root, _) = read(
            &payload(&Provenance {
                rights: &withheld,
                ..provenance(&m, None)
            })
            .unwrap(),
        );
        assert_eq!(gps_in(&root), None);
        assert!(withheld.is_empty(), "nothing of its own to write");
        assert!(rights_payload(&withheld).unwrap().is_none());
        assert!(rights_xmp(&withheld).is_none());
        // Over the settings' rights it stands; a place set takes it off.
        let over = withheld.clone().over(&Rights::new("Jo", ""));
        assert!(over.position_withheld && over.position.is_none());
        let ours = at(1.0, 2.0, None);
        let set = withheld.with_position(Some(ours));
        assert!(!set.position_withheld);
        assert_eq!(set.position, Some(ours));
    }

    /// With nothing else to carry, the rights alone: the two tags in
    /// the root beside the resolution, no EXIF directory, a packet of `dc:` alone; nothing
    /// at all when none is said.
    #[test]
    fn the_rights_alone() {
        let r = rights();
        let bytes = rights_payload(&r).unwrap().expect("a payload");
        let reader = GenericTiffReader::new_with_buffer(&bytes, 0, 0, None).unwrap();
        let root = reader.root_ifd();
        assert_eq!(
            text(root, ExifTag::Artist).as_deref(),
            Some("Zoë Ångström; Jo Doe")
        );
        assert!(root.get_entry(ExifTag::Copyright).is_some());
        // And the export's resolution, which every EXIF says.
        for tag in [
            ExifTag::XResolution,
            ExifTag::YResolution,
            ExifTag::ResolutionUnit,
        ] {
            assert!(root.get_entry(tag).is_some(), "{tag:?}");
        }
        assert_eq!(root.entries().len(), 5, "{root:?}");
        let p = rights_xmp(&r).unwrap();
        assert!(p.contains("<rdf:li>Jo Doe</rdf:li>") && !p.contains("greycard"));
        assert!(rights_payload(&NO_RIGHTS).unwrap().is_none());
        assert!(rights_xmp(&NO_RIGHTS).is_none());

        // A TIFF of them.
        let mut file = Cursor::new(Vec::new());
        write_rgb16_tiff_tagged(&mut file, 2, 2, &[0u16; 12], None, Tags::Rights(&r)).unwrap();
        let bytes = file.into_inner();
        let root = GenericTiffReader::new_with_buffer(&bytes, 0, 0, None)
            .unwrap()
            .root_ifd()
            .clone();
        assert_eq!(
            text(&root, ExifTag::Copyright).as_deref(),
            Some("© 2026 Zoë Ångström & co <all rights>")
        );
        assert!(root.get_entry(TiffCommonTag::ExifIFDPointer).is_none());
        // The packet as tag 700 (the image crate sizes its buffers by
        // the pixels and refuses a packet this long on a 2 by 2).
        match &root.get_entry(XMP_TAG).expect("a packet").value {
            Value::Byte(b) => assert_eq!(b, &rights_xmp(&r).unwrap().into_bytes()),
            other => panic!("{other:?}"),
        }
    }

    /// A frame's words: hard text, in every script, and a long caption
    /// of several lines.
    fn framed() -> Rights {
        let caption = format!(
            "Boats & nets at <dusk>, \"the\" last 'one';\r\nline two: 港の夕暮れ, Ελλάδα\n{}",
            "and the long tail of it. ".repeat(40)
        );
        Rights::new("Jo Doe", "").with_frame(
            " Fish & <chips> \"to go\" ",
            &caption,
            ["Bryggen & quay", "Bergen", "Vestland", "Norge \"NO\""],
        )
    }

    /// The text of the one property named `name` in `packet`, which a
    /// strict reader parses; for an `rdf:Alt` its `x-default`.
    fn property(packet: &str, ns: &str, name: &str) -> Option<String> {
        let doc = roxmltree::Document::parse(packet).unwrap_or_else(|e| panic!("{e}: {packet}"));
        let node = doc
            .descendants()
            .find(|n| n.tag_name().namespace() == Some(ns) && n.tag_name().name() == name)?;
        let li = node.descendants().find(|n| n.has_tag_name("li"));
        if let Some(li) = li.filter(|li| li.parent().is_some_and(|p| p.has_tag_name("Alt"))) {
            assert_eq!(
                li.attribute(("http://www.w3.org/XML/1998/namespace", "lang")),
                Some("x-default")
            );
        }
        li.unwrap_or(node).text().map(str::to_string)
    }

    /// A frame's title, caption, and location go into the XMP in the
    /// standard places, escaped, the caption's lines kept, and the title
    /// and the caption into the EXIF too; in the packet that carries
    /// the source's tags and in the one that carries nothing else.
    #[test]
    fn a_frames_words_go_where_every_reader_looks() {
        let m = metadata();
        let r = framed();
        assert_eq!(r.title.as_deref(), Some("Fish & <chips> \"to go\""));
        let caption = r.caption.clone().unwrap();
        assert!(caption.starts_with("Boats & nets at <dusk>, \"the\" last 'one';\nline two:"));
        assert!(!caption.contains('\r'));
        assert!(caption.len() > STATEMENT_MAX && caption.len() <= PASSAGE_MAX);
        let p = Provenance {
            rights: &r,
            ..provenance(&m, None)
        };
        for packet in [xmp(&p, None), rights_xmp(&r).unwrap()] {
            assert_eq!(property(&packet, DC, "title"), r.title, "{packet}");
            assert_eq!(property(&packet, DC, "description"), r.caption);
            assert_eq!(property(&packet, PHOTOSHOP, "City"), r.city);
            assert_eq!(property(&packet, PHOTOSHOP, "State"), r.state);
            assert_eq!(
                property(&packet, PHOTOSHOP, "Country").as_deref(),
                Some("Norge \"NO\"")
            );
            assert_eq!(
                property(&packet, IPTC_CORE, "Location").as_deref(),
                Some("Bryggen & quay")
            );
            assert_eq!(property(&packet, DC, "creator").as_deref(), Some("Jo Doe"));
        }
        for bytes in [payload(&p).unwrap(), rights_payload(&r).unwrap().unwrap()] {
            let reader = GenericTiffReader::new_with_buffer(&bytes, 0, 0, None).unwrap();
            let root = reader.root_ifd();
            assert_eq!(text(root, ExifTag::ImageDescription), r.caption);
            match &root.get_entry(ExifTag::XPTitle).expect("a title").value {
                Value::Byte(b) => {
                    let units: Vec<u16> = b
                        .as_chunks::<2>()
                        .0
                        .iter()
                        .map(|c| u16::from_le_bytes(*c))
                        .collect();
                    assert_eq!(units.last(), Some(&0));
                    assert_eq!(String::from_utf16(&units[..units.len() - 1]).ok(), r.title);
                }
                other => panic!("{other:?}"),
            }
        }
        // A location alone: no EXIF, and a packet of it alone.
        let place = Rights::default().with_frame("", " ", ["", "Oslo", "", ""]);
        assert!(rights_payload(&place).unwrap().is_none());
        let packet = rights_xmp(&place).unwrap();
        assert_eq!(
            property(&packet, PHOTOSHOP, "City").as_deref(),
            Some("Oslo")
        );
        assert!(!packet.contains("xmlns:dc") && !packet.contains("Iptc4xmpCore"));
    }

    /// The frame's words over the settings': each field the frame says
    /// is its own, and the rest are the settings'.
    #[test]
    fn a_frames_words_go_over_the_settings() {
        let settings = Rights::new("Jo Doe", "© Jo");
        let frame = Rights::default().with_frame("Dusk", "", ["", "", "", "Norway"]);
        let both = frame.over(&settings);
        assert_eq!(both.author.as_deref(), Some("Jo Doe"));
        assert_eq!(both.copyright.as_deref(), Some("© Jo"));
        assert_eq!(both.title.as_deref(), Some("Dusk"));
        assert_eq!(both.country.as_deref(), Some("Norway"));
        assert_eq!(both.caption, None);
        assert!(Rights::default().over(&NO_RIGHTS).is_empty());
        assert_eq!(passage(" \r\n "), None);
        assert_eq!(passage("a\r\nb\u{1}").as_deref(), Some("a\nb"));
    }

    /// The two packets of `r`: the one beside a source's tags and the
    /// one that carries nothing else, each parsed by a strict reader.
    fn packets(r: &Rights) -> Vec<String> {
        let m = metadata();
        let p = Provenance {
            rights: r,
            ..provenance(&m, None)
        };
        let mut out = vec![xmp(&p, None)];
        out.extend(rights_xmp(r));
        out
    }

    /// A rated frame's stars are `xmp:Rating`, and its label nothing.
    #[test]
    fn a_rated_frame_writes_its_stars() {
        let r = Rights::default().with_marks(4, "");
        assert_eq!((r.rating, r.label.as_deref()), (Some(4), None));
        let all = packets(&r);
        assert_eq!(all.len(), 2);
        for packet in all {
            assert_eq!(
                property(&packet, XMP_NS, "Rating").as_deref(),
                Some("4"),
                "{packet}"
            );
            assert_eq!(property(&packet, XMP_NS, "Label"), None, "{packet}");
            assert_eq!(packet.matches("xmlns:xmp=").count(), 1, "{packet}");
        }
        // The stars are the XMP's alone: no EXIF for them.
        assert!(rights_payload(&r).unwrap().is_none());
        for stars in 1..=5 {
            assert_eq!(Rights::default().with_marks(stars, "").rating, Some(stars));
        }
    }

    /// An unrated frame, or one whose stars are past five, writes no
    /// `xmp:Rating`; with nothing else said, no packet at all.
    #[test]
    fn an_unrated_frame_writes_no_rating() {
        for stars in [0, 6, u8::MAX] {
            let r = Rights::default().with_marks(stars, " ");
            assert!(r.is_empty(), "{stars}");
            assert!(rights_xmp(&r).is_none(), "{stars}");
            for packet in packets(&r) {
                assert!(!packet.contains("Rating") && !packet.contains("Label"));
            }
        }
    }

    /// A rejected frame comes in as its stars alone (the consumer says no
    /// reject): unrated, nothing, and never Bridge's `-1`.
    #[test]
    fn a_rejected_frame_writes_no_minus_one() {
        let r = Rights::new("Jo Doe", "").with_marks(0, "");
        for packet in packets(&r) {
            assert_eq!(property(&packet, XMP_NS, "Rating"), None, "{packet}");
            assert!(!packet.contains("Rating"), "{packet}");
        }
    }

    /// A label's name is `xmp:Label`, escaped, in both packets; alone it
    /// makes no EXIF, and a packet of it declares `xmp:` once.
    #[test]
    fn a_labeled_frame_writes_its_label() {
        let r = Rights::default().with_marks(0, " Purple ");
        assert_eq!((r.rating, r.label.as_deref()), (None, Some("Purple")));
        for packet in packets(&r) {
            assert_eq!(
                property(&packet, XMP_NS, "Label").as_deref(),
                Some("Purple"),
                "{packet}"
            );
            assert_eq!(property(&packet, XMP_NS, "Rating"), None, "{packet}");
            assert_eq!(packet.matches("xmlns:xmp=").count(), 1, "{packet}");
        }
        assert!(rights_payload(&r).unwrap().is_none());
        let odd = Rights::default().with_marks(0, "Red & <Blue>");
        for packet in packets(&odd) {
            assert_eq!(
                property(&packet, XMP_NS, "Label").as_deref(),
                Some("Red & <Blue>")
            );
        }
    }

    /// Stars and a label together, beside a frame's words and the
    /// settings' author; the settings never say either, so the frame's
    /// stand over them.
    #[test]
    fn a_rated_and_labeled_frame_writes_both() {
        let r = framed()
            .with_marks(5, "Green")
            .over(&Rights::new("Someone Else", "© Them"));
        for packet in packets(&r) {
            assert_eq!(property(&packet, XMP_NS, "Rating").as_deref(), Some("5"));
            assert_eq!(property(&packet, XMP_NS, "Label").as_deref(), Some("Green"));
            assert_eq!(property(&packet, DC, "creator").as_deref(), Some("Jo Doe"));
            assert_eq!(property(&packet, DC, "title"), r.title);
        }
        let under = Rights::default().with_marks(2, "Red");
        let over = Rights::default().with_marks(0, "").over(&under);
        assert_eq!((over.rating, over.label.as_deref()), (Some(2), Some("Red")));
    }

    /// `FocalLengthIn35mmFormat` rides on `Provenance` into both the
    /// EXIF payload and the 16-bit TIFF, and `0` or `None` is omitted.
    #[test]
    fn focal_length_35mm_is_written_when_nonzero() {
        let m = metadata();
        let make = |focal| Provenance {
            metadata: &m,
            software: "greycard test",
            width: 4,
            height: 3,
            srgb: true,
            written: None,
            source_name: None,
            output: None,
            edit: None,
            rights: &NO_RIGHTS,
            focal_length_35mm: focal,
        };

        let (_, exif) = read(&payload(&make(Some(70))).unwrap());
        assert_eq!(
            exif.get_entry(ExifTag::FocalLengthIn35mmFormat)
                .unwrap()
                .force_u16(0),
            70
        );

        let mut tiff = Cursor::new(Vec::new());
        write_rgb16_tiff(&mut tiff, 4, 3, &[0; 36], None, Some(&make(Some(70)))).unwrap();
        let (_, exif) = read(&tiff.into_inner());
        assert_eq!(
            exif.get_entry(ExifTag::FocalLengthIn35mmFormat)
                .unwrap()
                .force_u16(0),
            70
        );

        for omitted in [None, Some(0)] {
            let (_, exif) = read(&payload(&make(omitted)).unwrap());
            assert!(exif.get_entry(ExifTag::FocalLengthIn35mmFormat).is_none());
        }
    }

    /// The keywords of `packet`'s `dc:subject`, each `rdf:li` of its
    /// bag in order, as a strict reader parses them.
    fn subjects(packet: &str) -> Vec<String> {
        let doc = roxmltree::Document::parse(packet).unwrap_or_else(|e| panic!("{e}: {packet}"));
        let Some(subject) = doc
            .descendants()
            .find(|n| n.tag_name().namespace() == Some(DC) && n.tag_name().name() == "subject")
        else {
            return Vec::new();
        };
        let bag = subject
            .children()
            .find(|n| n.has_tag_name("Bag"))
            .expect("a bag");
        bag.children()
            .filter(|n| n.has_tag_name("li"))
            .map(|n| n.text().unwrap_or_default().to_string())
            .collect()
    }

    /// `XPKeywords` in `root`, as UTF-16 read back, without its NUL.
    fn xp_keywords(root: &IFD) -> Option<String> {
        match &root.get_entry(ExifTag::XPKeywords)?.value {
            Value::Byte(b) => {
                let units: Vec<u16> = b
                    .as_chunks::<2>()
                    .0
                    .iter()
                    .map(|c| u16::from_le_bytes(*c))
                    .collect();
                assert_eq!(units.last(), Some(&0));
                String::from_utf16(&units[..units.len() - 1]).ok()
            }
            other => panic!("{other:?}"),
        }
    }

    /// A frame's keywords go into `dc:subject` as a bag, escaped, in
    /// every script, and into `XPKeywords` split by `;`; in both packets,
    /// both payloads, and a TIFF.
    #[test]
    fn a_frames_keywords_go_into_the_subject_and_xp_keywords() {
        let m = metadata();
        let words = [
            "Fish & <chips>",
            "\"quoted\" 'one'",
            "港の夕暮れ",
            "Ελλάδα",
            "a\u{1}b",
        ];
        let r = framed().with_keywords(words);
        let want = [
            "Fish & <chips>",
            "\"quoted\" 'one'",
            "港の夕暮れ",
            "Ελλάδα",
            "a b",
        ];
        assert_eq!(r.keywords, want);
        for packet in packets(&r) {
            assert!(packet.contains("<rdf:li>Fish &amp; &lt;chips&gt;</rdf:li>"));
            assert_eq!(subjects(&packet), want, "{packet}");
            assert_eq!(packet.matches("xmlns:dc=").count(), 1, "{packet}");
        }
        let p = Provenance {
            rights: &r,
            ..provenance(&m, None)
        };
        let mut tiff = Cursor::new(Vec::new());
        write_rgb16_tiff_tagged(&mut tiff, 2, 2, &[0u16; 12], None, Tags::Rights(&r)).unwrap();
        for bytes in [
            payload(&p).unwrap(),
            rights_payload(&r).unwrap().unwrap(),
            tiff.into_inner(),
        ] {
            let reader = GenericTiffReader::new_with_buffer(&bytes, 0, 0, None).unwrap();
            assert_eq!(xp_keywords(reader.root_ifd()), Some(want.join(";")));
        }
        // Keywords alone make an EXIF and a packet of `dc:` alone.
        let alone = Rights::default().with_keywords(["harbor"]);
        assert!(rights_payload(&alone).unwrap().is_some());
        let packet = rights_xmp(&alone).unwrap();
        assert_eq!(subjects(&packet), ["harbor"]);
        assert!(!packet.contains("photoshop") && !packet.contains("xmlns:xmp="));
    }

    /// Keyword paths go into the XMP as Lightroom's
    /// `lr:hierarchicalSubject`, escaped, its namespace bound once, in
    /// both packets; never into the EXIF; and with no paths, none.
    #[test]
    fn keyword_paths_go_into_the_xmp_alone() {
        let r = framed()
            .with_keywords(["Places", "Fish & <chips>"])
            .with_hierarchy(["Places|Fish & <chips>", " ", "places|fish & <chips>"]);
        assert_eq!(r.hierarchy, ["Places|Fish & <chips>"]);
        for packet in packets(&r) {
            let doc = roxmltree::Document::parse(&packet).unwrap();
            let paths: Vec<&str> = doc
                .descendants()
                .filter(|n| {
                    n.tag_name().namespace() == Some(LIGHTROOM)
                        && n.tag_name().name() == "hierarchicalSubject"
                })
                .flat_map(|n| n.descendants().filter(|l| l.has_tag_name("li")))
                .filter_map(|l| l.text())
                .collect();
            assert_eq!(paths, ["Places|Fish & <chips>"], "{packet}");
            assert_eq!(packet.matches("xmlns:lr=").count(), 1, "{packet}");
        }
        assert_eq!(r.in_exif().hierarchy, Vec::<String>::new());
        // A path whose word the caps cut, or left off, goes too: the
        // paths never say a word `dc:subject` does not.
        let long = "x".repeat(KEYWORD_MAX + 10);
        let path = format!("Places|{long}");
        let capped = Rights::default()
            .with_keywords(["Places", long.as_str(), "Sea"])
            .with_hierarchy([path.as_str(), "Places|Skye", "PLACES|sea"]);
        assert_eq!(capped.keywords.len(), 3);
        assert_eq!(capped.hierarchy, ["PLACES|sea"]);
        // The paths go with the keywords they belong to.
        let under = Rights::default()
            .with_keywords(["A", "B"])
            .with_hierarchy(["A|B"]);
        assert_eq!(Rights::default().over(&under).hierarchy, ["A|B"]);
        // A part with a `|` of its own is the word whole, spaced or not.
        let bars = Rights::default()
            .with_keywords(["Music", "A|B", "X | Y"])
            .with_hierarchy(["Music|A|B", "Music|X | Y", "Music|A|C"]);
        assert_eq!(bars.hierarchy, ["Music|A|B", "Music|X | Y"]);
        let own = Rights::default().with_keywords(["Sea"]);
        assert!(own.over(&under).hierarchy.is_empty());
        for packet in packets(&framed().with_keywords(["Sea"])) {
            assert!(!packet.contains("hierarchicalSubject"), "{packet}");
            assert!(!packet.contains("xmlns:lr"), "{packet}");
        }
    }

    /// No keywords, or only blank ones, write exactly what was written
    /// before exports carried keywords: no `dc:subject`, no
    /// `XPKeywords`, and every byte the same.
    #[test]
    fn no_keywords_write_what_was_written_before() {
        let m = metadata();
        for none in [Vec::new(), vec!["", "  ", "\u{1}"]] {
            let before = framed();
            let after = framed().with_keywords(none.iter().copied());
            assert_eq!(after, before);
            assert!(after.keywords.is_empty());
            let p = |r| Provenance {
                rights: r,
                ..provenance(&m, Some("edit"))
            };
            assert_eq!(xmp(&p(&after), None), xmp(&p(&before), None));
            assert_eq!(rights_xmp(&after), rights_xmp(&before));
            assert_eq!(payload(&p(&after)).unwrap(), payload(&p(&before)).unwrap());
            assert_eq!(
                rights_payload(&after).unwrap(),
                rights_payload(&before).unwrap()
            );
            for packet in packets(&after) {
                assert!(!packet.contains("subject"), "{packet}");
            }
            let (root, _) = read(&payload(&p(&after)).unwrap());
            assert!(root.get_entry(ExifTag::XPKeywords).is_none());
        }
        assert!(Rights::default().with_keywords([" "]).is_empty());
    }

    /// A keyword is cut at IPTC's 64 bytes on a character's boundary,
    /// each is kept once whatever its case, and the list stops at the
    /// count and the bytes allowed, so a hand-edited sidecar cannot
    /// bloat an export.
    #[test]
    fn keywords_are_bounded() {
        let long = "é".repeat(40);
        assert_eq!(keywords([long.as_str()]), ["é".repeat(32)]);
        assert_eq!(
            keywords(["Sea", "sea", " SEA ", "Ελλάδα", "ΕΛΛΆΔΑ"]),
            ["Sea", "Ελλάδα"]
        );

        let many: Vec<String> = (0..1000).map(|i| format!("k{i}")).collect();
        let kept = keywords(many.iter().map(String::as_str));
        assert_eq!(kept.len(), KEYWORDS_MAX);
        assert_eq!(kept[..3], ["k0", "k1", "k2"]);

        let big: Vec<String> = (0..1000)
            .map(|i| format!("{i:03}{}", "x".repeat(61)))
            .collect();
        let kept = keywords(big.iter().map(String::as_str));
        let bytes: usize = kept.iter().map(String::len).sum();
        assert!(bytes <= KEYWORDS_BYTES && bytes + KEYWORD_MAX > KEYWORDS_BYTES);
        assert!(kept.iter().all(|k| k.len() == KEYWORD_MAX));

        // What is written stays small whatever the sidecar held.
        let r = Rights::default().with_keywords(big.iter().map(String::as_str));
        assert!(rights_xmp(&r).unwrap().len() < 2 * KEYWORDS_BYTES);
        assert!(rights_payload(&r).unwrap().unwrap().len() < 3 * KEYWORDS_BYTES);
    }

    /// A frame's keywords are its own; with none, the ones under it
    /// stand.
    #[test]
    fn a_frames_keywords_go_over_the_settings() {
        let under = Rights::default().with_keywords(["under"]);
        let frame = Rights::default().with_keywords(["frame"]);
        assert_eq!(frame.over(&under).keywords, ["frame"]);
        assert_eq!(Rights::default().over(&under).keywords, ["under"]);
    }

    /// The bytes a keyword counts against [`KEYWORDS_BYTES`] are the
    /// packet's, escaped: keywords of `&` alone stay as small in the XMP
    /// as plain ones, and every field said at its most still makes a
    /// JPEG whose packet's segment fits.
    #[test]
    fn keywords_are_bounded_as_the_packet_writes_them() {
        let words: Vec<String> = (0..300).map(|i| format!("{i}{}", "&".repeat(60))).collect();
        let r = Rights::default().with_keywords(words.iter().map(String::as_str));
        let escaped: usize = r.keywords.iter().map(|k| escape(k).len()).sum();
        assert!(escaped <= KEYWORDS_BYTES, "{escaped}");
        let alone = rights_xmp(&r).unwrap().len();
        assert!(alone < 3 * KEYWORDS_BYTES, "{alone}");

        let most = "&".repeat(2000);
        let names = "&;".repeat(512);
        // Together just within TERMS_BYTES, an `&` being five bytes there.
        let address = "&".repeat(TERMS_BYTES / 5 / 11);
        let a = address.as_str();
        let most_terms = Terms {
            usage_terms: a,
            web_statement: a,
            email: a,
            website: a,
            phone: a,
            address: a,
            contact_city: a,
            contact_region: a,
            contact_postcode: a,
            contact_country: a,
            data_mining: a,
        };
        let full = Rights::default()
            .with_credit(&[names], &most, Some(true), most_terms)
            .with_frame(&most, &most, [&most, &most, &most, &most])
            .with_keywords(words.iter().map(String::as_str));
        assert!(full.data_mining.is_some() && full.contact_country.is_some());
        assert!(full.usage_terms.is_some(), "every field is in");
        let m = metadata();
        let name = "&".repeat(255);
        let p = Provenance {
            rights: &full,
            source_name: Some(&name),
            ..provenance(&m, Some("edit"))
        };
        let packet = xmp(&p, Some(JPEG_PACKET_LIMIT));
        assert!(packet.len() <= JPEG_PACKET_LIMIT, "{}", packet.len());
    }

    /// A frame's own creators, notice, status, terms, and contact, and
    /// the settings' under them: the frame's go over the settings', which
    /// go over the camera's; what the EXIF has a tag for is in it, and
    /// the rest is in the packet alone, well formed whatever it holds.
    #[test]
    fn a_frames_credit_goes_over_the_settings_and_the_cameras() {
        let mut m = metadata();
        m.exif.artist = Some("Camera Owner".into());
        m.exif.copyright = Some("camera notice".into());
        let credit = Rights::default().with_credit(
            &["Zoë <Z>".into(), "Jo Doe".into()],
            "© Zoë & Jo",
            Some(true),
            Terms {
                usage_terms: "Editorial use only.\nNo <resale>.",
                web_statement: "https://example.com/terms?a=1&b=2",
                email: "zoe@example.com",
                website: "https://example.com",
                phone: "+47 55 00 00 00",
                address: "Quay & Co\nBryggen 1",
                contact_city: "Bergen",
                contact_region: "Vestland",
                contact_postcode: "5003",
                contact_country: "Norway",
                data_mining: "http://ns.useplus.org/ldf/vocab/DMI-PROHIBITED",
            },
        );
        let r = credit.over(&Rights::new("Settings", "settings notice"));
        let p = Provenance {
            rights: &r,
            ..provenance(&m, None)
        };
        for bytes in [payload(&p).unwrap(), rights_payload(&r).unwrap().unwrap()] {
            let reader = GenericTiffReader::new_with_buffer(&bytes, 0, 0, None).unwrap();
            let root = reader.root_ifd();
            assert_eq!(
                text(root, ExifTag::Artist).as_deref(),
                Some("Zoë <Z>; Jo Doe")
            );
            assert_eq!(
                text(root, ExifTag::Copyright).as_deref(),
                Some("© Zoë & Jo")
            );
        }
        for packet in [xmp(&p, None), rights_xmp(&r).unwrap()] {
            let doc = roxmltree::Document::parse(&packet).unwrap();
            let said = |ns: &str, name: &str| -> Vec<String> {
                let n = doc.descendants().find(|n| n.has_tag_name((ns, name)));
                let n = n.unwrap_or_else(|| panic!("no {name}: {packet}"));
                n.descendants()
                    .filter(|n| n.is_text())
                    .map(|n| n.text().unwrap_or_default().trim().to_string())
                    .filter(|t| !t.is_empty())
                    .collect()
            };
            assert_eq!(said(DC, "creator"), ["Zoë <Z>", "Jo Doe"]);
            assert_eq!(said(DC, "rights"), ["© Zoë & Jo"]);
            assert_eq!(said(XMP_RIGHTS, "Marked"), ["True"]);
            assert_eq!(
                said(XMP_RIGHTS, "UsageTerms"),
                ["Editorial use only.\nNo <resale>."]
            );
            assert_eq!(
                said(XMP_RIGHTS, "WebStatement"),
                ["https://example.com/terms?a=1&b=2"]
            );
            assert_eq!(
                said(IPTC_CORE, "CreatorContactInfo"),
                [
                    "zoe@example.com",
                    "https://example.com",
                    "+47 55 00 00 00",
                    "Quay & Co\nBryggen 1",
                    "Bergen",
                    "Vestland",
                    "5003",
                    "Norway"
                ]
            );
            assert_eq!(
                said(PLUS, "DataMining"),
                ["http://ns.useplus.org/ldf/vocab/DMI-PROHIBITED"]
            );
            assert!(!packet.contains("ettings"), "{packet}");
        }

        // A frame that says only its terms leaves the settings' author.
        let terms = Rights::default().with_credit(
            &[],
            "",
            None,
            Terms {
                usage_terms: "No resale",
                ..Terms::default()
            },
        );
        let r = terms.over(&Rights::new("Settings", ""));
        assert_eq!(r.author.as_deref(), Some("Settings"));
        let packet = rights_xmp(&r).unwrap();
        assert!(packet.contains("No resale") && !packet.contains("Marked"));
        // Its terms alone have no EXIF tag.
        let alone = Rights::default().with_credit(&[], "", Some(false), Terms::default());
        assert!(rights_payload(&alone).unwrap().is_none());
        assert!(rights_xmp(&alone).unwrap().contains(">False<"));
    }

    /// Terms or an address too long for the packet is left out whole,
    /// never cut, and does not take the others with it.
    #[test]
    fn terms_too_long_for_the_packet_are_left_out_whole() {
        let long = "x".repeat(TERMS_BYTES + 1);
        let terms = Terms {
            usage_terms: &long,
            web_statement: "https://example.com/t",
            email: &long,
            website: "w",
            phone: "1",
            address: "Bryggen 1",
            contact_city: &long,
            ..Terms::default()
        };
        let r = Rights::default().with_credit(&[], "", None, terms);
        assert_eq!(r.usage_terms, None);
        assert_eq!(r.web_statement.as_deref(), Some("https://example.com/t"));
        assert_eq!(r.email, None);
        assert_eq!(r.website.as_deref(), Some("w"));
        assert_eq!(r.phone.as_deref(), Some("1"));
        assert_eq!((r.address, r.contact_city), (None, None), "as one");

        // An address left out leaves its room to the terms.
        let (street, usage) = ("s".repeat(1000), "u".repeat(1800));
        let r = Rights::default().with_credit(
            &[],
            "",
            None,
            Terms {
                usage_terms: &usage,
                address: &street,
                contact_city: &street,
                contact_region: &street,
                ..Terms::default()
            },
        );
        assert_eq!(r.address, None);
        assert_eq!(r.usage_terms.as_ref(), Some(&usage));

        // One that is kept takes its room from them.
        let r = Rights::default().with_credit(
            &[],
            "",
            None,
            Terms {
                usage_terms: &usage,
                address: &street,
                ..Terms::default()
            },
        );
        assert_eq!(r.address, Some(street));
        assert_eq!(r.usage_terms, None);
    }

    /// Degrees from EXIF's three rationals and a hemisphere.
    fn degrees(dms: &[Rational; 3], negative: bool) -> f64 {
        let v: f64 = dms
            .iter()
            .zip([1.0, 60.0, 3600.0])
            .map(|(r, per)| f64::from(r.n) / f64::from(r.d) / per)
            .sum();
        if negative { -v } else { v }
    }

    /// The GPS directory a payload carries, read back as rawler reads
    /// a raw's.
    fn gps_of(bytes: &[u8]) -> Option<::rawler::exif::ExifGPS> {
        let reader = GenericTiffReader::new_with_buffer(bytes, 0, 0, None).unwrap();
        Exif::new(reader.root_ifd()).unwrap().gps
    }

    /// XMP's two coordinate forms, every hemisphere, the altitude as a
    /// rational above and below sea level, read to the centimeter.
    #[test]
    fn a_sidecar_position_reads_in_both_forms_and_every_hemisphere() {
        let near = |a: f64, b: f64| (a - b).abs() < 1e-7;
        let p = Position::from_xmp(Some("48,51.5N"), Some("2,17,40.2E"), None, None).unwrap();
        assert!(near(p.latitude(), 48.0 + 51.5 / 60.0), "{p:?}");
        assert!(near(p.longitude(), 2.0 + 17.0 / 60.0 + 40.2 / 3600.0));
        assert_eq!(p.altitude(), None);
        let p = Position::from_xmp(
            Some(" 33,52.1234S "),
            Some("151,12,30W"),
            Some("1234/10"),
            Some("1"),
        )
        .unwrap();
        assert!(near(p.latitude(), -(33.0 + 52.1234 / 60.0)));
        assert!(near(p.longitude(), -(151.0 + 12.5 / 60.0)));
        assert_eq!(p.altitude(), Some(-123.4));
        let p = Position::from_xmp(Some("0,0n"), Some("180,0e"), Some("8848"), Some("0")).unwrap();
        assert_eq!(
            (p.latitude(), p.longitude(), p.altitude()),
            (0.0, 180.0, Some(8848.0))
        );
        // No ref is above sea level.
        let p = Position::from_xmp(Some("1,0N"), Some("1,0E"), Some("5/2"), None).unwrap();
        assert_eq!(p.altitude(), Some(2.5));
    }

    /// What will not read is no position: a coordinate missing, out of
    /// range, malformed, or in the other axis' hemisphere. A bad
    /// altitude is left off and the rest kept.
    #[test]
    fn a_bad_sidecar_position_is_none() {
        let of = |lat: Option<&str>, lon: Option<&str>| Position::from_xmp(lat, lon, None, None);
        assert_eq!(of(Some("48,51.5N"), None), None, "no longitude");
        assert_eq!(of(None, Some("2,17E")), None, "no latitude");
        for bad in [
            "",
            "N",
            "48N",
            "48,51.5",
            "48,51.5X",
            "48,51.5E",
            "91,0N",
            "90,0.1N",
            "48,60N",
            "48,30,60N",
            "48,30.5,10N",
            "48.5,30N",
            "-48,30N",
            "48,-30N",
            "48,3e1N",
            "48,inf N",
            "48,NaNN",
            "48, 30N",
            "48,,30N",
            "48,30,N",
            "48,1.2.3N",
            "48,30,10,5N",
            "４８,30N",
        ] {
            assert_eq!(of(Some(bad), Some("2,17E")), None, "latitude {bad:?}");
        }
        for bad in ["181,0E", "180,0.5W", "2,17N", "2,17S", "2,17"] {
            assert_eq!(of(Some("48,51.5N"), Some(bad)), None, "longitude {bad:?}");
        }
        for (alt, alt_ref) in [
            ("1/0", None),
            ("-5", None),
            ("1.5/2", None),
            ("abc", None),
            ("100001", None),
            ("12001", Some("1")),
            ("10", Some("2")),
            ("NaN", None),
            ("inf", None),
        ] {
            let p = Position::from_xmp(Some("48,51.5N"), Some("2,17E"), Some(alt), alt_ref)
                .unwrap_or_else(|| panic!("{alt:?} costs the position"));
            assert_eq!(p.altitude(), None, "{alt:?} {alt_ref:?}");
        }
        assert_eq!(Position::new(f64::NAN, 0.0, None), None);
        assert_eq!(Position::new(0.0, f64::INFINITY, None), None);
    }

    /// The sidecar's position over the camera's: the whole GPS
    /// directory is the sidecar's, the camera's time and heading gone
    /// with its fix; with none, the camera's as it was.
    #[test]
    fn a_sidecar_position_stands_in_for_the_cameras() {
        let mut m = metadata();
        m.exif.gps = Some(::rawler::exif::ExifGPS {
            gps_latitude_ref: Some("N".into()),
            gps_latitude: Some([
                Rational::new(10, 1),
                Rational::new(0, 1),
                Rational::new(0, 1),
            ]),
            gps_longitude_ref: Some("E".into()),
            gps_longitude: Some([
                Rational::new(20, 1),
                Rational::new(0, 1),
                Rational::new(0, 1),
            ]),
            gps_timestamp: Some([
                Rational::new(12, 1),
                Rational::new(0, 1),
                Rational::new(0, 1),
            ]),
            gps_img_direction: Some(Rational::new(90, 1)),
            ..Default::default()
        });
        let camera = gps_of(&payload(&provenance(&m, None)).unwrap()).expect("the camera's");
        assert_eq!(camera.gps_latitude.unwrap()[0].n, 10);
        assert!(camera.gps_timestamp.is_some());

        let rights =
            Rights::default().with_position(Position::new(-33.8568, 151.2153, Some(-3.25)));
        let p = Provenance {
            rights: &rights,
            ..provenance(&m, None)
        };
        let gps = gps_of(&payload(&p).unwrap()).expect("a GPS directory");
        let south = gps.gps_latitude_ref.as_deref() == Some("S");
        let west = gps.gps_longitude_ref.as_deref() == Some("W");
        assert!((degrees(&gps.gps_latitude.unwrap(), south) + 33.8568).abs() < 1e-6);
        assert!((degrees(&gps.gps_longitude.unwrap(), west) - 151.2153).abs() < 1e-6);
        assert!(south && !west, "{gps:?}");
        assert_eq!(gps.gps_altitude_ref, Some(1));
        let alt = gps.gps_altitude.unwrap();
        assert_eq!(f64::from(alt.n) / f64::from(alt.d), 3.25);
        assert_eq!(gps.gps_version_id, Some([2, 3, 0, 0]));
        assert_eq!(
            gps.gps_timestamp, None,
            "the camera's time went with its fix"
        );
        assert_eq!(gps.gps_img_direction, None);

        // The 16-bit TIFF the same.
        let mut file = Cursor::new(Vec::new());
        write_rgb16_tiff(&mut file, 2, 2, &[0u16; 12], None, Some(&p)).unwrap();
        let gps = gps_of(&file.into_inner()).expect("a GPS directory in the TIFF");
        assert!((degrees(&gps.gps_latitude.unwrap(), true) + 33.8568).abs() < 1e-6);
    }

    /// With no source's tags, a position alone still makes an EXIF, and
    /// a TIFF of the rights carries it.
    #[test]
    fn a_sidecar_position_alone_makes_an_exif() {
        let rights = Rights::default().with_position(Position::new(60.3913, 5.3221, None));
        let bytes = rights_payload(&rights).unwrap().expect("a payload");
        let gps = gps_of(&bytes).expect("a GPS directory");
        assert!((degrees(&gps.gps_latitude.unwrap(), false) - 60.3913).abs() < 1e-6);
        assert!((degrees(&gps.gps_longitude.unwrap(), false) - 5.3221).abs() < 1e-6);
        assert_eq!(gps.gps_altitude, None);
        let mut file = Cursor::new(Vec::new());
        write_rgb8_tiff_tagged(&mut file, 2, 2, &[0u8; 12], None, Tags::Rights(&rights)).unwrap();
        assert!(gps_of(&file.into_inner()).is_some());
        // The position is the EXIF's alone: no packet of it by itself.
        assert_eq!(rights_xmp(&rights), None);
        let titled = Rights {
            title: Some("Dusk".into()),
            ..rights.clone()
        };
        assert!(rights_xmp(&titled).is_some_and(|p| p.contains("Dusk")));
        // Seconds never reach 60, however close the degree.
        let [_, _, s] = dms(9_999_999);
        assert!(f64::from(s.n) / f64::from(s.d) < 60.0);
    }

    /// A sidecar position that copies the camera's, as Lightroom's and
    /// darktable's writers do, keeps the camera's directory whole: its
    /// time, heading, datum, and altitude. A millionth of a degree off
    /// is the same place; a thousandth is not.
    #[test]
    fn a_sidecar_position_that_is_the_cameras_keeps_the_cameras_directory() {
        let mut m = metadata();
        let dms = |d: u32, m: u32, s100: u32| {
            [
                Rational::new(d, 1),
                Rational::new(m, 1),
                Rational::new(s100, 100),
            ]
        };
        let camera = ::rawler::exif::ExifGPS {
            gps_latitude_ref: Some("S".into()),
            gps_latitude: Some(dms(33, 51, 2448)),
            gps_longitude_ref: Some("E".into()),
            gps_longitude: Some(dms(151, 12, 5508)),
            gps_altitude_ref: Some(0),
            gps_altitude: Some(Rational::new(42, 1)),
            gps_timestamp: Some(dms(12, 0, 0)),
            gps_img_direction: Some(Rational::new(90, 1)),
            gps_map_datum: Some("WGS-84".into()),
            gps_date_stamp: Some("2026:09:01".into()),
            ..Default::default()
        };
        m.exif.gps = Some(camera.clone());
        let lat = -(33.0 + 51.0 / 60.0 + 24.48 / 3600.0);
        let lon = 151.0 + 12.0 / 60.0 + 55.08 / 3600.0;
        let written = |p: Option<Position>| {
            let rights = Rights::default().with_position(p);
            let bytes = payload(&Provenance {
                rights: &rights,
                ..provenance(&m, None)
            })
            .unwrap();
            gps_of(&bytes).expect("a GPS directory")
        };
        let kept = written(Position::new(lat + 4e-7, lon - 4e-7, Some(-1.0)));
        assert_eq!(kept.gps_timestamp, camera.gps_timestamp);
        assert_eq!(kept.gps_img_direction, camera.gps_img_direction);
        assert_eq!(kept.gps_map_datum, camera.gps_map_datum);
        assert_eq!(kept.gps_date_stamp, camera.gps_date_stamp);
        assert_eq!(kept.gps_latitude, camera.gps_latitude);
        assert_eq!(
            kept.gps_altitude, camera.gps_altitude,
            "the camera's altitude"
        );
        assert_eq!(kept.gps_altitude_ref, Some(0));

        let moved = written(Position::new(lat + 1e-3, lon, None));
        assert_eq!(moved.gps_timestamp, None);
        assert_eq!(moved.gps_map_datum, None);
        assert_eq!(moved.gps_altitude, None);
        assert!((degrees(&moved.gps_latitude.unwrap(), true) - (lat + 1e-3)).abs() < 1e-6);
    }

    /// A coordinate longer than any real one is refused before it is
    /// split: a sidecar's attribute of a million commas costs nothing.
    #[test]
    fn a_long_coordinate_is_refused_unread() {
        let commas = format!("{}N", ",".repeat(1_000_000));
        assert_eq!(coordinate(&commas, ['N', 'S'], 90.0), None);
        let padded = format!("48,{}1N", "0".repeat(COORDINATE_MAX));
        assert_eq!(coordinate(&padded, ['N', 'S'], 90.0), None);
        // A long but real one still reads.
        assert!(coordinate("48,30,10.123456789012345N", ['N', 'S'], 90.0).is_some());
    }
}
