//! The filter language: what a listing is narrowed by, parsed here
//! and translated to SQL here, so that the CLI, the filter bar and a
//! smart collection all mean the same thing by `iso>=3200`.
//!
//! A filter is terms separated by spaces, and a file passes when it
//! passes every term (§133's rule: narrowing is an and). A term is a
//! bare word, matched against the file's name and its keywords the
//! way the browser's search box matches, or a test on one field:
//!
//! ```text
//! camera:"R6"  lens:RF  iso>=3200  focal<=35  aperture:1.8  shutter<1/60
//! date:2026-09  rating>=3  flag:pick  label!=red  keyword:wedding
//! name:IMG_00  folder:/shoots/skye  missing:yes  kind:raw  focus>0.6
//! has:versions  has:gps
//! ```
//!
//! `:` on a text field is a case-insensitive substring, `=` the
//! whole value and `!=` not that value; a value with a space in it
//! goes in double quotes. On a number `:` and `=` are equality and
//! `<`, `<=`, `>`, `>=` compare. Equality takes several values with
//! commas between, `focal:35,85` for either and `!=` for neither, a
//! decimal being written with a full stop. A shutter may be written
//! `1/250`, a focal length `50mm`, an aperture `f/2.8`, and ISO and
//! rating are whole numbers; a focus score is nought to one, the index's own
//! measure of how sharp the frame's preview is, and a frame not scored
//! yet passes no `focus` test. A date is a prefix, `2026`, `2026-09` or
//! `2026-09-21`, spelled with dashes or EXIF's colons, and every
//! operator compares that much of the file's own date, so
//! `date<=2026-09` is everything through September. A flag is
//! `pick`, `reject` or `none`, a label one of Lightroom's five or
//! `none`, `missing` is `yes` or `no`, `has` is `versions` or `gps` (a
//! position, whoever gave it), and a kind is `raw` or a
//! picture's format, `jpeg`, `png` or `tiff` ([`kind_of`]). `!=` on
//! any field leaves out a file that does not say: a JPEG with no EXIF
//! is not "not ISO 100", it is unknown.
//!
//! Case is folded with Unicode's rules on both sides, as the
//! browser's search box folds it (`greycard-ui`'s `filter.rs`), so
//! `ärger` finds `Ärger.jpg`; the library registers `ulower` with
//! SQLite for it, since SQLite's own `LIKE` folds ASCII only. Where
//! the two differ: the box has no quotes and no fields, so there
//! `"low tide"` is two words with quote marks and `a:b` is a word,
//! and here the quotes make a phrase and `a:b` is refused as a
//! field this language does not have. The box is §133's and will
//! take this parser when the filter bar lands.
//!
//! The parser refuses what it cannot answer — a field it has no
//! column for, a rating of nine or of two and a half, `lens>50`, a
//! lone quote — because a filter that silently matched nothing, or
//! everything, would look like the library and not like a mistake.
//! Nothing here touches the database: [`Filter::to_sql`] returns a
//! `WHERE` body and its parameters, and the library binds them.

use std::fmt;
use std::path::Path;

use greycard_core::names;
use greycard_edit::meta::{Flag, Label, Meta, STARS};

/// A parsed filter: the terms a file must pass, all of them.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Filter {
    pub terms: Vec<Term>,
}

/// One test.
#[derive(Debug, Clone, PartialEq)]
pub enum Term {
    /// A bare word: somewhere in the file's name or in one of its
    /// keywords, case ignored.
    Word(String),
    Text {
        field: TextField,
        op: TextOp,
        value: String,
    },
    Number {
        field: NumberField,
        op: Cmp,
        value: f64,
    },
    /// Several values of one number field (`focal:35,85`): the field
    /// is any of them, or with `is` false (`!=`) none of them.
    NumberList {
        field: NumberField,
        is: bool,
        values: Vec<f64>,
    },
    /// A date prefix, normalized to `YYYY-MM-DD HH:MM:SS` as far as
    /// it goes, compared against that much of the file's own.
    Date {
        op: Cmp,
        value: String,
    },
    Flag {
        is: bool,
        flag: Flag,
    },
    Label {
        is: bool,
        label: Label,
    },
    /// Whether the file is one the index last found gone from disk.
    Missing(bool),
    /// Whether the file's sidecar keeps versions beside its own
    /// (`has:versions`).
    HasVersions(bool),
    /// Whether the file has a position (`has:gps`): the one set here,
    /// else another tool's in the XMP beside it, else the camera's, and
    /// none where it is withheld.
    HasGps(bool),
    /// Whether the file is of this kind ([`kind_of`]), or with `is`
    /// false of another one.
    Kind {
        is: bool,
        kind: &'static str,
    },
    /// Any of a facet's values: the filter bar's chips, one group of
    /// them. No text spells it; the bar builds it, from values the
    /// index's own counts named ([`Facet`]), so a chip matches
    /// exactly the files it counted. An empty list asks nothing.
    Facet {
        facet: Facet,
        values: Vec<String>,
    },
    /// None of a facet's values: the bar's chips held out. A file
    /// with no value for the facet passes. An empty list asks
    /// nothing.
    NotFacet {
        facet: Facet,
        values: Vec<String>,
    },
}

/// A field the filter bar offers as chips, a chip a value, each
/// counted with one `GROUP BY` ([`crate::Library::facet_counts`]).
///
/// A value is matched through the same expression it was grouped
/// by, so the count on a chip and what pressing it lists cannot
/// disagree: a focal length is grouped to a tenth of a millimetre,
/// a date to its day, a keyword with its case folded.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Facet {
    Camera,
    Lens,
    /// Raw or a picture's format, from the file's name ([`kind_of`]):
    /// a facet every file has a value for.
    Kind,
    /// The maker's picture style, where it is fixed: the camera
    /// match's group key, "Canon Faithful".
    Style,
    Iso,
    Focal,
    Date,
    Keyword,
    /// Whether the file has a position: `yes` or `no`, a value every
    /// file has.
    Gps,
}

impl Facet {
    /// Every facet, in the order the bar shows their rows. A place in
    /// it is a code on the window and nothing kept: the settings keep
    /// a facet by its field.
    pub const ALL: [Facet; 9] = [
        Facet::Camera,
        Facet::Lens,
        Facet::Kind,
        Facet::Style,
        Facet::Iso,
        Facet::Focal,
        Facet::Date,
        Facet::Keyword,
        Facet::Gps,
    ];

    /// The field the filter language calls it.
    pub fn field(self) -> &'static str {
        match self {
            Facet::Camera => "camera",
            Facet::Lens => "lens",
            Facet::Kind => "kind",
            Facet::Style => "style",
            Facet::Iso => "iso",
            Facet::Focal => "focal",
            Facet::Date => "date",
            Facet::Keyword => "keyword",
            Facet::Gps => "gps",
        }
    }

    /// The facet a field name stands for, under the names the
    /// language takes for it.
    pub fn from_field(name: &str) -> Option<Facet> {
        Some(match name.to_ascii_lowercase().as_str() {
            "camera" => Facet::Camera,
            "lens" => Facet::Lens,
            "kind" => Facet::Kind,
            "style" => Facet::Style,
            "iso" => Facet::Iso,
            "focal" | "mm" => Facet::Focal,
            "date" | "taken" => Facet::Date,
            "keyword" | "keywords" | "kw" => Facet::Keyword,
            "gps" => Facet::Gps,
            _ => return None,
        })
    }

    /// Whether the facet was there before
    /// [`FACET_VERSION`](crate::collections::FACET_VERSION). One added
    /// since is not named here, so a smart collection asking for it is
    /// written at that shape.
    pub(crate) fn in_first_shapes(self) -> bool {
        matches!(
            self,
            Facet::Camera
                | Facet::Lens
                | Facet::Kind
                | Facet::Style
                | Facet::Iso
                | Facet::Focal
                | Facet::Date
                | Facet::Keyword
        )
    }

    /// What a file's value is grouped and matched by. The keyword's
    /// is over the keyword table, aliased `k`; the kind's is
    /// [`kind_of`] on the name, which the library registers with
    /// SQLite as `filekind`. The camera's and the lens's are what their
    /// names are compared by (`greycard_core::names`), `camerakey` and
    /// `lenskey` there: a camera's JPEG and its raw are one value.
    pub(crate) fn key(self) -> &'static str {
        match self {
            Facet::Camera => "camerakey(files.camera)",
            Facet::Lens => "lenskey(files.lens)",
            Facet::Kind => "filekind(files.name)",
            Facet::Style => "files.style",
            Facet::Iso => "files.iso",
            Facet::Focal => "round(files.focal, 1)",
            Facet::Date => "substr(files.taken_at, 1, 10)",
            Facet::Keyword => "ulower(k.word)",
            Facet::Gps => {
                "CASE WHEN files.pos_lat IS NULL OR files.pos_lon IS NULL THEN 'no' ELSE 'yes' END"
            }
        }
    }

    /// Whether two of the facet's values match the same files: two
    /// spellings of one camera or lens do, as a filter saved before
    /// they were one may hold.
    pub fn same(self, a: &str, b: &str) -> bool {
        a == b
            || match self {
                Facet::Camera => names::camera_key(a) == names::camera_key(b),
                Facet::Lens => names::lens_key(a) == names::lens_key(b),
                _ => false,
            }
    }

    /// A value as the key compares it: a number for ISO and focal
    /// length, a keyword folded, a camera or a lens by its key, the
    /// rest as written. `None` for a number that does not read as one.
    pub(crate) fn param(self, value: &str) -> Option<Param> {
        match self {
            Facet::Iso => value.trim().parse::<i64>().ok().map(Param::Int),
            Facet::Focal => value
                .trim()
                .parse::<f64>()
                .ok()
                .filter(|v| v.is_finite())
                .map(Param::Real),
            Facet::Keyword => Some(Param::Text(value.to_lowercase())),
            Facet::Camera => Some(Param::Text(names::camera_key(value))),
            Facet::Lens => Some(Param::Text(names::lens_key(value))),
            _ => Some(Param::Text(value.to_string())),
        }
    }
}

/// The fields that hold words.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextField {
    /// The body's name as the panel shows it, make and model joined
    /// (`greycard_core::raw::camera_name`).
    Camera,
    Make,
    Model,
    Lens,
    /// One of the file's keywords.
    Keyword,
    /// The file's name, without its folder.
    Name,
    /// The folder the file is in, as a path.
    Folder,
}

/// The fields that hold a number.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NumberField {
    Iso,
    /// Millimeters.
    Focal,
    /// The f-number.
    Aperture,
    /// Seconds.
    Shutter,
    /// Stars, 0 to 5.
    Rating,
    /// The focus score, 0 to 1 ([`crate::FOCUS_SQL`]).
    Focus,
}

/// How a text test reads.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextOp {
    /// `:` — the value is somewhere in the field, case ignored.
    Contains,
    /// `=` — the field is the value, case ignored.
    Equals,
    /// `!=` — the field is not the value; a field with nothing in
    /// it passes.
    NotEquals,
}

/// How a number or a date compares.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Cmp {
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
}

impl Cmp {
    fn sql(self) -> &'static str {
        match self {
            Cmp::Eq => "=",
            Cmp::Ne => "<>",
            Cmp::Lt => "<",
            Cmp::Le => "<=",
            Cmp::Gt => ">",
            Cmp::Ge => ">=",
        }
    }
}

/// A value bound into the SQL.
#[derive(Debug, Clone, PartialEq)]
pub enum Param {
    Text(String),
    Int(i64),
    Real(f64),
}

/// Why a filter did not parse: the term, and what was wrong with
/// it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParseError {
    pub term: String,
    pub reason: String,
}

impl fmt::Display for ParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.term, self.reason)
    }
}

impl std::error::Error for ParseError {}

/// The field names the language knows, for the error that lists
/// them.
const FIELDS: [&str; 19] = [
    "camera", "make", "model", "lens", "iso", "focal", "aperture", "shutter", "date", "rating",
    "flag", "label", "keyword", "name", "folder", "missing", "has", "kind", "focus",
];

/// Short names a term may take beside [`FIELDS`], read as terms but
/// not listed in the error: `mm<=35` is `focal<=35`.
const SHORT: [&str; 1] = ["mm"];

/// The kind [`kind_of`] gives a raw.
pub const RAW: &str = "raw";

/// What kind of file a path names, by its extension: [`RAW`] for
/// anything the decoder takes for a raw, and for a picture its
/// format, `jpeg`, `png`, `tiff`, or `jxl`, as its MIME type names it, so
/// `.jpg` and `.jpeg` are one kind. `None` for a file that is neither.
/// A format added to `picture::EXTENSIONS` has its name checked here:
/// not every MIME type's is a word (`x-exr`).
///
/// The filter bar's Kind chips group by this and the `kind` term
/// matches by it, in SQL as `filekind(files.name)` and on a path in
/// hand, so the two cannot disagree.
pub fn kind_of(path: &Path) -> Option<&'static str> {
    if greycard_core::decode::is_raw_path(path) {
        return Some(RAW);
    }
    if !greycard_core::picture::is_picture_path(path) {
        return None;
    }
    // The image crate reads no HEIF and has no name for one; where the
    // system's decoder (or libheif) reads it, `.heic` and `.heif` are
    // one kind, as `.jpg` and `.jpeg` are.
    if greycard_core::picture::is_heif_path(path) {
        return Some(HEIF);
    }
    // Nor does it know a JPEG XL.
    if greycard_core::picture::is_jxl_path(path) {
        return Some(JXL);
    }
    image::ImageFormat::from_extension(path.extension()?)?
        .to_mime_type()
        .strip_prefix("image/")
}

/// The kind [`kind_of`] gives a HEIF, where one is read
/// (`picture::heif_readable`).
pub const HEIF: &str = "heif";

/// The kind [`kind_of`] gives a JPEG XL, as its MIME type names it.
pub const JXL: &str = "jxl";

/// Every kind there is, raw first, then the pictures' in the order
/// their extensions are listed.
pub fn kinds() -> Vec<&'static str> {
    let mut out = vec![RAW];
    for ext in greycard_core::picture::EXTENSIONS {
        if let Some(kind) = kind_of(Path::new(&format!("x.{ext}")))
            && !out.contains(&kind)
        {
            out.push(kind);
        }
    }
    out
}

/// The kinds as a refused `kind:` term lists them: "raw, jpeg, png,
/// tiff or jxl", and "heif" after them where a HEIF is read.
pub fn kinds_said() -> String {
    or_list(&kinds())
}

/// A kind as a filter may spell it: the kind's name, a picture's
/// extension (`jpg`, `tif`), either with an `s` on the end (`raws`),
/// case aside. A raw's own extension is not one: `kind:nef` would
/// read as every raw, which is not what it says.
pub fn kind_named(value: &str) -> Option<&'static str> {
    let v = value.trim().to_ascii_lowercase();
    let named = |v: &str| {
        if v == RAW {
            Some(RAW)
        } else if greycard_core::picture::EXTENSIONS.contains(&v) {
            kind_of(Path::new(&format!("x.{v}")))
        } else {
            None
        }
    };
    named(&v).or_else(|| v.strip_suffix('s').and_then(named))
}

impl Filter {
    /// Parse a filter; an empty or blank string is the filter that
    /// passes everything.
    pub fn parse(text: &str) -> Result<Filter, ParseError> {
        let mut terms = Vec::new();
        for token in tokens(text) {
            terms.push(parse_term(&token)?);
        }
        Ok(Filter { terms })
    }

    /// A filter from arguments a shell has already split: each one
    /// is one term, quotes optional, so `lens:RF 24` typed as
    /// `'lens:RF 24'` is a lens test with a space in it and not two
    /// terms. A blank argument is nothing.
    pub fn from_terms<S: AsRef<str>>(args: &[S]) -> Result<Filter, ParseError> {
        let mut terms = Vec::new();
        for arg in args {
            let arg = arg.as_ref().trim();
            if arg.is_empty() {
                continue;
            }
            terms.push(parse_term(arg)?);
        }
        Ok(Filter { terms })
    }

    /// Whether nothing is asked.
    pub fn is_empty(&self) -> bool {
        self.terms.is_empty()
    }

    /// Whether any term asks about missing files. A listing leaves
    /// the missing out unless one does.
    pub fn mentions_missing(&self) -> bool {
        self.terms.iter().any(|t| matches!(t, Term::Missing(_)))
    }

    /// The `WHERE` body and its parameters, one `?` a parameter in
    /// order. An empty filter is `1`.
    pub fn to_sql(&self) -> (String, Vec<Param>) {
        if self.terms.is_empty() {
            return ("1".to_string(), Vec::new());
        }
        let mut clauses = Vec::with_capacity(self.terms.len());
        let mut params = Vec::new();
        for term in &self.terms {
            clauses.push(term.sql(&mut params));
        }
        (clauses.join(" AND "), params)
    }
}

/// The filter bar as it is kept between sessions and in a smart
/// collection's file: every chip, the rows' reading and the text, by
/// names rather than by places on the bar, so a facet added to the bar
/// later does not shift the ones kept. A facet's values are the
/// index's own, as its chips hand them back. The bar's own filter is
/// the editor's; this is its shape on disk, kept here so the editor
/// and the command line write one shape.
#[derive(Debug, Clone, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Saved {
    pub stars: u8,
    pub exact: bool,
    pub flags: Vec<Flag>,
    pub labels: Vec<Label>,
    pub text: String,
    /// By the facet's field in the filter language: `camera`,
    /// `lens`, `kind`, `style`, `iso`, `focal`, `date`, `keyword`,
    /// `gps`.
    pub facets: std::collections::BTreeMap<String, Vec<String>>,
    /// The chips held out, by group as above; written only when one
    /// is, so a filter without them keeps its old shape.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub not_flags: Vec<Flag>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub not_labels: Vec<Label>,
    #[serde(skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub not_facets: std::collections::BTreeMap<String, Vec<String>>,
}

impl Saved {
    /// The fields of the facets with a chip on or held out, as the file
    /// names them. A facet with an empty list asks nothing and is not
    /// among them.
    pub(crate) fn asked_facets(&self) -> impl Iterator<Item = &str> {
        self.facets
            .iter()
            .chain(&self.not_facets)
            .filter(|(_, values)| !values.is_empty())
            .map(|(field, _)| field.as_str())
    }

    /// A facet the filter asks for that this build does not have, by its
    /// field: a later build's, and without it the filter lists more than
    /// was asked.
    pub(crate) fn unknown_facet(&self) -> Option<&str> {
        self.asked_facets()
            .find(|field| Facet::from_field(field).is_none())
    }
}

/// The tokens of a filter: split on whitespace outside double
/// quotes, the quotes kept for the term parser to strip.
pub fn tokens(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut current = String::new();
    let mut quoted = false;
    for c in text.chars() {
        match c {
            '"' => {
                quoted = !quoted;
                current.push(c);
            }
            c if c.is_whitespace() && !quoted => {
                if !current.is_empty() {
                    out.push(std::mem::take(&mut current));
                }
            }
            c => current.push(c),
        }
    }
    if !current.is_empty() {
        out.push(current);
    }
    out
}

/// A token's surrounding quotes taken off.
fn unquote(s: &str) -> String {
    let s = s.strip_prefix('"').unwrap_or(s);
    let s = s.strip_suffix('"').unwrap_or(s);
    s.to_string()
}

/// One token to a term: `field op value`, or a word.
fn parse_term(token: &str) -> Result<Term, ParseError> {
    let err = |reason: String| ParseError {
        term: token.to_string(),
        reason,
    };
    // A field name is letters; a token that starts otherwise, or
    // has no operator after its letters, is a word.
    let name_len = token
        .char_indices()
        .find(|(_, c)| !c.is_ascii_alphabetic())
        .map(|(i, _)| i)
        .unwrap_or(token.len());
    let (name, rest) = token.split_at(name_len);
    // The two-character operators first, or `>=` would read as `>`
    // with a value starting `=`.
    let ops = ["!=", ">=", "<=", ":", "=", ">", "<"];
    let Some((op, value)) = (!name.is_empty())
        .then(|| {
            ops.iter()
                .find_map(|o| rest.strip_prefix(o).map(|v| (*o, v)))
        })
        .flatten()
    else {
        let word = unquote(token);
        if word.trim().is_empty() {
            return Err(err(
                "a word is wanted; a quote on its own is none".to_string()
            ));
        }
        one_term_only(&word, &err)?;
        return Ok(Term::Word(word.to_lowercase()));
    };
    let value = unquote(value);
    if value.is_empty() {
        return Err(err(format!("{name} wants a value after {op}")));
    }
    one_term_only(&value, &err)?;
    let field = name.to_ascii_lowercase();
    let text_field = match field.as_str() {
        "camera" => Some(TextField::Camera),
        "make" => Some(TextField::Make),
        "model" => Some(TextField::Model),
        "lens" => Some(TextField::Lens),
        "keyword" | "keywords" | "kw" => Some(TextField::Keyword),
        "name" | "file" => Some(TextField::Name),
        "folder" | "dir" => Some(TextField::Folder),
        _ => None,
    };
    if let Some(field) = text_field {
        let op = match op {
            ":" => TextOp::Contains,
            "=" => TextOp::Equals,
            "!=" => TextOp::NotEquals,
            _ => return Err(err(format!("{name} is words; use :, = or !=, not {op}"))),
        };
        // Folded here, once; the column is folded the same way in
        // the SQL.
        return Ok(Term::Text {
            field,
            op,
            value: value.to_lowercase(),
        });
    }
    let number_field = match field.as_str() {
        "iso" => Some(NumberField::Iso),
        "focal" | "mm" => Some(NumberField::Focal),
        "aperture" | "f" => Some(NumberField::Aperture),
        "shutter" | "exposure" => Some(NumberField::Shutter),
        "rating" | "stars" => Some(NumberField::Rating),
        "focus" => Some(NumberField::Focus),
        _ => None,
    };
    let cmp = match op {
        ":" | "=" => Cmp::Eq,
        "!=" => Cmp::Ne,
        "<" => Cmp::Lt,
        "<=" => Cmp::Le,
        ">" => Cmp::Gt,
        ">=" => Cmp::Ge,
        _ => unreachable!("every operator is listed"),
    };
    if let Some(field) = number_field {
        let read = |part: &str| {
            let n = number(part, field)
                .ok_or_else(|| err(format!("{name} wants a number, not {part:?}")))?;
            if field == NumberField::Rating && (n < 0.0 || n > f64::from(STARS)) {
                return Err(err(format!("a rating is 0 to {STARS} stars, not {part:?}")));
            }
            if field == NumberField::Focus && n > 1.0 {
                return Err(err(format!("a focus score is 0 to 1, not {part:?}")));
            }
            // A whole-number field takes a whole number: `rating>2.5`
            // rounded to `rating>3` would drop the three-star frames it
            // was asking for.
            if field.is_whole() && n.fract() != 0.0 {
                return Err(err(format!("{name} is a whole number; {n} is not one")));
            }
            Ok(n)
        };
        // A comma lists values, a decimal being written with a full
        // stop. An ordering has one bound, so there a comma is left
        // to be refused as no number. A bad value is named with its
        // place in the list, so a long list need not be searched.
        if matches!(cmp, Cmp::Eq | Cmp::Ne) && value.contains(',') {
            let count = value.split(',').count();
            let values = value
                .split(',')
                .enumerate()
                .map(|(i, part)| {
                    read(part).map_err(|mut e| {
                        e.reason = format!("{} (value {} of {count})", e.reason, i + 1);
                        e
                    })
                })
                .collect::<Result<_, _>>()?;
            return Ok(Term::NumberList {
                field,
                is: cmp == Cmp::Eq,
                values,
            });
        }
        return Ok(Term::Number {
            field,
            op: cmp,
            value: read(&value)?,
        });
    }
    match field.as_str() {
        "date" | "taken" => {
            let value = date_prefix(&value).ok_or_else(|| {
                err(format!(
                    "a date is 2026, 2026-09 or 2026-09-21, optionally with a time; not {value:?}"
                ))
            })?;
            Ok(Term::Date { op: cmp, value })
        }
        "flag" => {
            let is = yes_or_not(op, name, &err)?;
            let flag = match value.to_ascii_lowercase().as_str() {
                "pick" | "picked" | "p" => Flag::Pick,
                "reject" | "rejected" | "x" => Flag::Reject,
                "none" | "unflagged" | "u" => Flag::None,
                _ => {
                    return Err(err(format!(
                        "a flag is pick, reject or none, not {value:?}"
                    )));
                }
            };
            Ok(Term::Flag { is, flag })
        }
        "label" | "color" | "colour" => {
            let is = yes_or_not(op, name, &err)?;
            let label = match value.to_ascii_lowercase().as_str() {
                "red" => Label::Red,
                "yellow" => Label::Yellow,
                "green" => Label::Green,
                "blue" => Label::Blue,
                "purple" => Label::Purple,
                "none" => Label::None,
                _ => {
                    return Err(err(format!(
                        "a label is red, yellow, green, blue, purple or none, not {value:?}"
                    )));
                }
            };
            Ok(Term::Label { is, label })
        }
        "missing" => {
            let is = yes_or_not(op, name, &err)?;
            let yes = match value.to_ascii_lowercase().as_str() {
                "yes" | "true" | "1" => true,
                "no" | "false" | "0" => false,
                _ => return Err(err(format!("missing is yes or no, not {value:?}"))),
            };
            Ok(Term::Missing(is == yes))
        }
        "has" => {
            let is = yes_or_not(op, name, &err)?;
            match value.to_ascii_lowercase().as_str() {
                "versions" | "version" => Ok(Term::HasVersions(is)),
                "gps" => Ok(Term::HasGps(is)),
                _ => Err(err(format!(
                    "has is has:versions or has:gps, not {value:?}"
                ))),
            }
        }
        "kind" => {
            let is = yes_or_not(op, name, &err)?;
            let kind = kind_named(&value)
                .ok_or_else(|| err(format!("a kind is {}, not {value:?}", kinds_said())))?;
            Ok(Term::Kind { is, kind })
        }
        _ => Err(err(format!(
            "no field called {name}; the fields are {}",
            FIELDS.join(", ")
        ))),
    }
}

/// Whether a token is shaped like a term of this language — a field
/// it has, an operator, something after it — rather than a word. The
/// filter bar's field reads a token so shaped as a term and anything
/// else as the word its search box always looked for.
pub fn is_term(token: &str) -> bool {
    looks_like_a_term(token)
}

/// Whether a token is shaped like a term: letters, an operator, and
/// something after it.
fn looks_like_a_term(token: &str) -> bool {
    let name_len = token
        .char_indices()
        .find(|(_, c)| !c.is_ascii_alphabetic())
        .map(|(i, _)| i)
        .unwrap_or(token.len());
    if name_len == 0 {
        return false;
    }
    // Only a field this language has: `C:\Users\...` in a quoted
    // folder is a drive letter, not a term.
    let name = token[..name_len].to_ascii_lowercase();
    if !FIELDS.contains(&name.as_str()) && !SHORT.contains(&name.as_str()) {
        return false;
    }
    let rest = &token[name_len..];
    ["!=", ">=", "<=", ":", "=", ">", "<"]
        .iter()
        .any(|op| rest.strip_prefix(op).is_some_and(|v| !v.is_empty()))
}

/// "a", "a or b", "a, b or c".
fn or_list(names: &[&str]) -> String {
    match names.split_last() {
        None => String::new(),
        Some((last, [])) => last.to_string(),
        Some((last, rest)) => format!("{} or {last}", rest.join(", ")),
    }
}

/// A value with another term inside it is a whole filter handed over
/// as one argument — `list 'camera:R6 iso>=3200'` — which would
/// otherwise be a camera called "R6 iso>=3200" that matches nothing.
fn one_term_only(value: &str, err: &dyn Fn(String) -> ParseError) -> Result<(), ParseError> {
    match value.split_whitespace().find(|t| looks_like_a_term(t)) {
        Some(inner) => Err(err(format!(
            "{inner:?} looks like another term; one term per argument, spaces inside quotes"
        ))),
        None => Ok(()),
    }
}

/// `:` and `=` ask for the value, `!=` for anything else; the
/// ordering operators mean nothing on a flag or a label.
fn yes_or_not(
    op: &str,
    name: &str,
    err: &dyn Fn(String) -> ParseError,
) -> Result<bool, ParseError> {
    match op {
        ":" | "=" => Ok(true),
        "!=" => Ok(false),
        _ => Err(err(format!("{name} takes :, = or !=, not {op}"))),
    }
}

/// A number as a filter spells it: plain, a fraction (`1/250`), or
/// with the unit the field is read in (`50mm`, `f/2.8`, `1/60s`,
/// `ISO 800` without the space).
fn number(value: &str, field: NumberField) -> Option<f64> {
    let v = value.trim().to_ascii_lowercase();
    let v = match field {
        NumberField::Focal => v.strip_suffix("mm").unwrap_or(&v),
        NumberField::Aperture => v.strip_prefix("f/").or(v.strip_prefix('f')).unwrap_or(&v),
        NumberField::Shutter => v.strip_suffix('s').unwrap_or(&v),
        NumberField::Iso => v.strip_prefix("iso").unwrap_or(&v),
        NumberField::Rating | NumberField::Focus => &v,
    }
    .trim();
    let parsed = match v.split_once('/') {
        Some((n, d)) => {
            let (n, d): (f64, f64) = (n.trim().parse().ok()?, d.trim().parse().ok()?);
            (d != 0.0).then_some(n / d)?
        }
        None => v.parse().ok()?,
    };
    (parsed.is_finite() && parsed >= 0.0).then_some(parsed)
}

/// A date as a filter spells it, to the prefix of `YYYY-MM-DD
/// HH:MM:SS` it names: `2026`, `2026-09`, `2026:09:21`,
/// `2026-09-21T15:30`. Anything that is not digits in those places
/// is refused.
fn date_prefix(value: &str) -> Option<String> {
    let v = value.trim();
    // The date part: colons and dashes both, since EXIF spells it
    // with colons and everyone else with dashes.
    let (date, time) = match v.find(['T', 't', ' ']) {
        Some(i) => (&v[..i], Some(&v[i + 1..])),
        None => (v, None),
    };
    let mut out = String::new();
    for (i, part) in date.split(['-', ':']).enumerate() {
        let width = if i == 0 { 4 } else { 2 };
        if i > 2 || part.len() != width || !part.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        if i > 0 {
            out.push('-');
        }
        out.push_str(part);
    }
    if out.len() < 4 {
        return None;
    }
    if let Some(time) = time {
        if out.len() != 10 {
            return None;
        }
        out.push(' ');
        for (i, part) in time.split(':').enumerate() {
            if i > 2 || part.len() != 2 || !part.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            if i > 0 {
                out.push(':');
            }
            out.push_str(part);
        }
    }
    Some(out)
}

/// A `LIKE` pattern that finds `value` anywhere, its own wildcards
/// escaped; the clause says `ESCAPE '\'`.
fn contains_pattern(value: &str) -> String {
    let mut p = String::with_capacity(value.len() + 2);
    p.push('%');
    for c in value.chars() {
        if matches!(c, '%' | '_' | '\\') {
            p.push('\\');
        }
        p.push(c);
    }
    p.push('%');
    p
}

/// A LIKE pattern for the keywords under `value` (a path's parent,
/// `places` for `places/skye`), its wildcards escaped as
/// [`contains_pattern`]'s are.
fn child_pattern(value: &str) -> String {
    let mut p = contains_pattern(value);
    p.remove(0);
    p.pop();
    p.push_str("/%");
    p
}

/// Whether `keyword` is `value` or a keyword under it, both folded:
/// `places` holds `places/skye`. The meta keeps a slash within a part
/// escaped (`ac\/dc`), so `ac` holds no `ac\/dc`.
fn is_or_under(keyword: &str, value: &str) -> bool {
    keyword == value
        || keyword
            .strip_prefix(value)
            .is_some_and(|rest| rest.starts_with('/'))
}

/// The SQL test of a keyword `k.word` against a value's [`Forms`]:
/// the keyword itself, one under it ([`is_or_under`]), or the value as
/// one word.
const IS_OR_UNDER: &str =
    "(ulower(k.word) = ? OR ulower(k.word) LIKE ? ESCAPE '\\' OR ulower(k.word) = ?)";

/// A keyword value as it is compared, folded: as typed into a keyword
/// field (`places / skye` is `places/skye`, a path), and as one word
/// (`ac/dc` is the word `AC/DC`, which the meta keeps as `ac\/dc`), so
/// what a chip shows finds it. A facet's value is a keyword as it is
/// kept, and is both.
struct Forms {
    path: String,
    word: String,
}

impl Forms {
    fn typed(value: &str) -> Self {
        Forms {
            path: greycard_edit::meta::keyword(value).to_lowercase(),
            word: greycard_edit::meta::literal(value).to_lowercase(),
        }
    }

    fn kept(value: &str) -> Self {
        let value = value.to_lowercase();
        Forms {
            path: value.clone(),
            word: value,
        }
    }

    /// [`IS_OR_UNDER`]'s three parameters.
    fn params(&self) -> [Param; 3] {
        [
            Param::Text(self.path.clone()),
            Param::Text(child_pattern(&self.path)),
            Param::Text(self.word.clone()),
        ]
    }

    /// The same test of a folded keyword in hand.
    fn holds(&self, keyword: &str) -> bool {
        is_or_under(keyword, &self.path) || keyword == self.word
    }
}

impl TextField {
    /// The column, or `None` for the keyword table.
    fn column(self) -> Option<&'static str> {
        Some(match self {
            TextField::Camera => "files.camera",
            TextField::Make => "files.make",
            TextField::Model => "files.model",
            TextField::Lens => "files.lens",
            TextField::Name => "files.name",
            TextField::Folder => "files.folder_text",
            TextField::Keyword => return None,
        })
    }

    /// How a field that names one thing in several spellings is asked.
    fn named(self) -> Option<NamedField> {
        match self {
            TextField::Camera => Some(NamedField {
                column: "files.camera",
                name: "cameraname",
                key: "camerakey",
                key_of: names::camera_key,
            }),
            TextField::Lens => Some(NamedField {
                column: "files.lens",
                name: "lensname",
                key: "lenskey",
                key_of: names::lens_key,
            }),
            _ => None,
        }
    }
}

/// A column of names a file may spell several ways: the SQL functions
/// that give a name as shown and what it is compared by
/// ([`Facet::key`]), and the latter of a value.
struct NamedField {
    column: &'static str,
    name: &'static str,
    key: &'static str,
    key_of: fn(&str) -> String,
}

impl NumberField {
    fn column(self) -> &'static str {
        match self {
            NumberField::Iso => "files.iso",
            NumberField::Focal => "files.focal",
            NumberField::Aperture => "files.aperture",
            NumberField::Shutter => "files.shutter",
            NumberField::Rating => "files.rating",
            NumberField::Focus => crate::FOCUS_SQL,
        }
    }

    /// Whether the field holds whole numbers, compared as such.
    pub fn is_whole(self) -> bool {
        matches!(self, NumberField::Iso | NumberField::Rating)
    }

    /// The window a real value is matched through: two f/2.8s are
    /// equal, and so are a shutter written 1/250 and one read as
    /// 0.004000000000000000083. For aperture and shutter it is half
    /// a percent either way, under a tenth of a stop; a focal length
    /// is a tenth of a millimetre, since 24 and 23.9 are different
    /// settings of a zoom and a window of a percent would join them.
    fn window(self, value: f64) -> (f64, f64) {
        match self {
            NumberField::Focal => (value - 0.05, value + 0.05),
            // The score to two places, as it is spoken of.
            NumberField::Focus => (value - 0.005, value + 0.005),
            _ => (value * 0.995, value * 1.005),
        }
    }
}

/// A text column folded the way the values are.
fn folded(col: &str) -> String {
    format!("ulower({col})")
}

impl Term {
    /// This term's clause, its parameters pushed in order.
    fn sql(&self, params: &mut Vec<Param>) -> String {
        match self {
            Term::Word(word) => {
                let pattern = contains_pattern(word);
                params.push(Param::Text(pattern.clone()));
                params.push(Param::Text(pattern));
                "(ulower(files.name) LIKE ? ESCAPE '\\' OR EXISTS (SELECT 1 FROM keywords k \
                 WHERE k.file = files.id AND ulower(k.word) LIKE ? ESCAPE '\\'))"
                    .to_string()
            }
            // A camera or a lens is asked for by any of its spellings:
            // the file's own or the one shown holds the text, and equal
            // is the same thing named.
            Term::Text { field, op, value } if let Some(n) = field.named() => {
                let NamedField {
                    column: col,
                    name,
                    key,
                    key_of,
                } = n;
                match op {
                    TextOp::Contains => {
                        let pattern = contains_pattern(value);
                        params.extend([Param::Text(pattern.clone()), Param::Text(pattern)]);
                        format!(
                            "({} LIKE ? ESCAPE '\\' OR {} LIKE ? ESCAPE '\\')",
                            folded(col),
                            folded(&format!("{name}({col})"))
                        )
                    }
                    TextOp::Equals => {
                        params.push(Param::Text(key_of(value)));
                        format!("{key}({col}) = ?")
                    }
                    // As below: a file that did not say is left out.
                    TextOp::NotEquals => {
                        params.push(Param::Text(key_of(value)));
                        format!("({key}({col}) <> ? AND {key}({col}) <> '')")
                    }
                }
            }
            Term::Text { field, op, value } => match field.column() {
                Some(col) => {
                    let col = folded(col);
                    match op {
                        TextOp::Contains => {
                            params.push(Param::Text(contains_pattern(value)));
                            format!("{col} LIKE ? ESCAPE '\\'")
                        }
                        TextOp::Equals => {
                            params.push(Param::Text(value.clone()));
                            format!("{col} = ?")
                        }
                        // A column that is NULL or empty is a file
                        // that did not say, and is left out.
                        TextOp::NotEquals => {
                            params.push(Param::Text(value.clone()));
                            format!("({col} <> ? AND {col} <> '')")
                        }
                    }
                }
                None => {
                    let (exists, test) = match op {
                        TextOp::Contains => {
                            params.push(Param::Text(contains_pattern(value)));
                            ("EXISTS", "ulower(k.word) LIKE ? ESCAPE '\\'")
                        }
                        // A parent finds the keywords under it.
                        TextOp::Equals => {
                            params.extend(Forms::typed(value).params());
                            ("EXISTS", IS_OR_UNDER)
                        }
                        // No keywords is a known thing, not an
                        // unknown one, so such a file passes.
                        TextOp::NotEquals => {
                            params.extend(Forms::typed(value).params());
                            ("NOT EXISTS", IS_OR_UNDER)
                        }
                    };
                    format!(
                        "{exists} (SELECT 1 FROM keywords k WHERE k.file = files.id AND {test})"
                    )
                }
            },
            Term::Number { field, op, value } => {
                let col = field.column();
                if field.is_whole() {
                    // Whole numbers compare as such; the parser
                    // refused a fraction. A NULL compares as nothing
                    // and is left out, `<>` included.
                    params.push(Param::Int(*value as i64));
                    return format!("{col} {} ?", op.sql());
                }
                // A real is compared through its window: equal is
                // inside it, `<` is below it and `<=` is not above
                // it, so `aperture<2.8` leaves the f/2.8 frames out
                // and `aperture<=2.8` takes them.
                let (lo, hi) = field.window(*value);
                match op {
                    Cmp::Eq => {
                        params.push(Param::Real(lo));
                        params.push(Param::Real(hi));
                        format!("({col} >= ? AND {col} <= ?)")
                    }
                    Cmp::Ne => {
                        params.push(Param::Real(lo));
                        params.push(Param::Real(hi));
                        format!("({col} < ? OR {col} > ?)")
                    }
                    Cmp::Lt | Cmp::Ge => {
                        params.push(Param::Real(lo));
                        format!("{col} {} ?", op.sql())
                    }
                    Cmp::Le | Cmp::Gt => {
                        params.push(Param::Real(hi));
                        format!("{col} {} ?", op.sql())
                    }
                }
            }
            // Each value as its own test, so a real is matched through
            // the same window as one asked alone.
            Term::NumberList { field, is, values } => {
                let (op, join) = if *is {
                    (Cmp::Eq, " OR ")
                } else {
                    (Cmp::Ne, " AND ")
                };
                let each: Vec<String> = values
                    .iter()
                    .map(|&value| {
                        Term::Number {
                            field: *field,
                            op,
                            value,
                        }
                        .sql(params)
                    })
                    .collect();
                format!("({})", each.join(join))
            }
            Term::Date { op, value } => {
                params.push(Param::Int(value.len() as i64));
                params.push(Param::Text(value.clone()));
                format!("substr(files.taken_at, 1, ?) {} ?", op.sql())
            }
            Term::Flag { is, flag } => {
                params.push(Param::Text(flag_name(*flag).to_string()));
                format!("files.flag {} ?", if *is { "=" } else { "<>" })
            }
            Term::Label { is, label } => {
                params.push(Param::Text(label_name(*label).to_string()));
                format!("files.label {} ?", if *is { "=" } else { "<>" })
            }
            Term::Missing(yes) => if *yes {
                "files.missing_since IS NOT NULL"
            } else {
                "files.missing_since IS NULL"
            }
            .to_string(),
            Term::HasVersions(yes) => format!(
                "{}EXISTS (SELECT 1 FROM versions WHERE versions.file = files.id)",
                if *yes { "" } else { "NOT " }
            ),
            Term::HasGps(yes) => if *yes {
                "(files.pos_lat IS NOT NULL AND files.pos_lon IS NOT NULL)"
            } else {
                "(files.pos_lat IS NULL OR files.pos_lon IS NULL)"
            }
            .to_string(),
            // A file of no kind is NULL, and passes neither way, as
            // `on_meta` has it.
            Term::Kind { is, kind } => {
                params.push(Param::Text(kind.to_string()));
                format!("{} {} ?", Facet::Kind.key(), if *is { "=" } else { "<>" })
            }
            Term::Facet { facet, values } => {
                if values.is_empty() {
                    return "1".to_string();
                }
                // Date prefixes ("2026" or "2026-04") match all days under that
                // year or month via LIKE. Strip LIKE wildcards before filtering
                // out empties so a wildcard-only input never becomes `LIKE '%'`.
                if *facet == Facet::Date {
                    let starts: Vec<String> = values
                        .iter()
                        .map(|v| v.trim().replace(['%', '_'], ""))
                        .filter(|v| !v.is_empty())
                        .collect();
                    if starts.is_empty() {
                        return "0".to_string();
                    }
                    let like = format!("{} LIKE ?", facet.key());
                    let clause = vec![like.as_str(); starts.len()].join(" OR ");
                    params.extend(starts.into_iter().map(|v| Param::Text(format!("{v}%"))));
                    return format!("({clause})");
                }
                if *facet == Facet::Keyword {
                    // Each keyword picked, and the keywords under it.
                    let clause = vec![IS_OR_UNDER; values.len()].join(" OR ");
                    for v in values {
                        params.extend(Forms::kept(v).params());
                    }
                    return format!(
                        "EXISTS (SELECT 1 FROM keywords k WHERE k.file = files.id AND ({clause}))"
                    );
                }
                let bound: Vec<Param> = values.iter().filter_map(|v| facet.param(v)).collect();
                if bound.is_empty() {
                    return "0".to_string();
                }
                let marks = vec!["?"; bound.len()].join(", ");
                params.extend(bound);
                format!("{} IN ({marks})", facet.key())
            }
            // A file with no value is NULL in the `IN`, and passes.
            Term::NotFacet { facet, values } => {
                if values.is_empty() {
                    return "1".to_string();
                }
                let any = Term::Facet {
                    facet: *facet,
                    values: values.clone(),
                }
                .sql(params);
                format!("NOT COALESCE(({any}), 0)")
            }
        }
    }

    /// This term answered from what a file's sidecar and its path
    /// say, as the SQL would answer it from the row: a word, the
    /// name, the kind, a keyword, the rating, the flag, the label.
    /// `None` for a term only the index can answer — the EXIF, and
    /// the folder, which the index holds canonical and a path in hand
    /// may not be.
    ///
    /// The editor holds every open frame's sidecar, fresher than the
    /// row an `index_file` is still writing, so the filter bar asks
    /// these of the sidecars and only the rest of the index.
    /// `missing` is about the index's rows and a file on screen is
    /// not missing, so `missing:yes` is false here.
    pub fn on_meta(&self, path: &Path, meta: &Meta) -> Option<bool> {
        let keywords = || meta.keywords.iter().map(|k| k.to_lowercase());
        let name = || {
            path.file_name()
                .map(|n| n.to_string_lossy().to_lowercase())
                .unwrap_or_default()
        };
        let text_test = |text: String, op: TextOp, value: &str| match op {
            TextOp::Contains => text.contains(value),
            TextOp::Equals => text == value,
            TextOp::NotEquals => text != value && !text.is_empty(),
        };
        Some(match self {
            Term::Word(word) => {
                name().contains(word.as_str()) || keywords().any(|k| k.contains(word.as_str()))
            }
            Term::Text {
                field: TextField::Keyword,
                op,
                value,
            } => match op {
                TextOp::Contains => keywords().any(|k| k.contains(value.as_str())),
                TextOp::Equals => keywords().any(|k| Forms::typed(value).holds(&k)),
                TextOp::NotEquals => !keywords().any(|k| Forms::typed(value).holds(&k)),
            },
            Term::Text {
                field: TextField::Name,
                op,
                value,
            } => text_test(name(), *op, value),
            Term::Number {
                field: NumberField::Rating,
                op,
                value,
            } => {
                let (r, v) = (i64::from(meta.rating), *value as i64);
                match op {
                    Cmp::Eq => r == v,
                    Cmp::Ne => r != v,
                    Cmp::Lt => r < v,
                    Cmp::Le => r <= v,
                    Cmp::Gt => r > v,
                    Cmp::Ge => r >= v,
                }
            }
            Term::NumberList {
                field: NumberField::Rating,
                is,
                values,
            } => values.iter().any(|v| *v as i64 == i64::from(meta.rating)) == *is,
            Term::Flag { is, flag } => (meta.flag == *flag) == *is,
            Term::Label { is, label } => (meta.label == *label) == *is,
            Term::Missing(yes) => !*yes,
            Term::Kind { is, kind } => kind_of(path).is_some_and(|k| (k == *kind) == *is),
            Term::Facet {
                facet: Facet::Keyword,
                values,
            } => {
                values.is_empty()
                    || keywords().any(|k| values.iter().any(|v| Forms::kept(v).holds(&k)))
            }
            Term::Facet {
                facet: Facet::Kind,
                values,
            } => values.is_empty() || kind_of(path).is_some_and(|k| values.iter().any(|v| v == k)),
            Term::NotFacet { facet, values } => {
                let any = Term::Facet {
                    facet: *facet,
                    values: values.clone(),
                }
                .on_meta(path, meta)?;
                values.is_empty() || !any
            }
            _ => return None,
        })
    }

    /// Whether [`Term::on_meta`] answers this term, or only the index
    /// can.
    pub fn is_meta(&self) -> bool {
        self.on_meta(Path::new(""), &Meta::default()).is_some()
    }
}

/// A flag as the `flag` column spells it: serde's lowercase names,
/// so the column and the sidecar agree.
pub fn flag_name(flag: Flag) -> &'static str {
    match flag {
        Flag::None => "none",
        Flag::Pick => "pick",
        Flag::Reject => "reject",
    }
}

pub fn flag_from_name(name: &str) -> Flag {
    match name {
        "pick" => Flag::Pick,
        "reject" => Flag::Reject,
        _ => Flag::None,
    }
}

/// A label as the `label` column spells it.
pub fn label_name(label: Label) -> &'static str {
    match label {
        Label::None => "none",
        Label::Red => "red",
        Label::Yellow => "yellow",
        Label::Green => "green",
        Label::Blue => "blue",
        Label::Purple => "purple",
    }
}

pub fn label_from_name(name: &str) -> Label {
    match name {
        "red" => Label::Red,
        "yellow" => Label::Yellow,
        "green" => Label::Green,
        "blue" => Label::Blue,
        "purple" => Label::Purple,
        _ => Label::None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn one(text: &str) -> Term {
        let f = Filter::parse(text).unwrap_or_else(|e| panic!("{text}: {e}"));
        assert_eq!(f.terms.len(), 1, "{text}: {:?}", f.terms);
        f.terms.into_iter().next().unwrap()
    }

    fn refused(text: &str) -> String {
        Filter::parse(text)
            .expect_err(&format!("{text} should not parse"))
            .to_string()
    }

    #[test]
    fn an_empty_filter_passes_everything() {
        assert!(Filter::parse("").unwrap().is_empty());
        assert!(Filter::parse("   \t ").unwrap().is_empty());
        assert_eq!(
            Filter::parse("").unwrap().to_sql(),
            ("1".to_string(), vec![])
        );
    }

    #[test]
    fn the_example_from_the_roadmap_parses_term_by_term() {
        let f = Filter::parse(
            r#"camera:"R6" iso>=3200 rating>=3 flag:pick keyword:wedding date:2026-09"#,
        )
        .unwrap();
        assert_eq!(
            f.terms,
            vec![
                Term::Text {
                    field: TextField::Camera,
                    op: TextOp::Contains,
                    value: "r6".into()
                },
                Term::Number {
                    field: NumberField::Iso,
                    op: Cmp::Ge,
                    value: 3200.0
                },
                Term::Number {
                    field: NumberField::Rating,
                    op: Cmp::Ge,
                    value: 3.0
                },
                Term::Flag {
                    is: true,
                    flag: Flag::Pick
                },
                Term::Text {
                    field: TextField::Keyword,
                    op: TextOp::Contains,
                    value: "wedding".into()
                },
                Term::Date {
                    op: Cmp::Eq,
                    value: "2026-09".into()
                },
            ]
        );
        let (sql, params) = f.to_sql();
        assert!(sql.starts_with("(ulower(files.camera) LIKE ?"), "{sql}");
        assert!(sql.ends_with("substr(files.taken_at, 1, ?) = ?"), "{sql}");
        assert_eq!(sql.matches('?').count(), params.len(), "{sql}\n{params:?}");
        assert_eq!(params.len(), 8, "{params:?}");
    }

    #[test]
    fn a_focus_score_compares_to_two_places_and_stays_in_its_scale() {
        assert_eq!(
            one("focus>0.6"),
            Term::Number {
                field: NumberField::Focus,
                op: Cmp::Gt,
                value: 0.6
            }
        );
        let (sql, params) = Filter::parse("focus:0.5").unwrap().to_sql();
        assert_eq!(
            sql,
            format!("({0} >= ? AND {0} <= ?)", crate::FOCUS_SQL),
            "{params:?}"
        );
        assert!(Filter::parse("focus>1.5").is_err());
        assert!(Filter::parse("focus>sharp").is_err());
    }

    #[test]
    fn quotes_hold_a_space_and_come_off() {
        assert_eq!(
            one(r#"lens:"RF 100-500mm""#),
            Term::Text {
                field: TextField::Lens,
                op: TextOp::Contains,
                value: "rf 100-500mm".into()
            }
        );
        // A quoted bare phrase is one word, lowercased as the
        // browser's search box lowercases.
        assert_eq!(one(r#""Low Tide""#), Term::Word("low tide".into()));
        // And two words are two terms.
        assert_eq!(
            Filter::parse("harbor 0002").unwrap().terms,
            vec![Term::Word("harbor".into()), Term::Word("0002".into())]
        );
    }

    #[test]
    fn text_fields_take_the_three_word_operators_and_no_other() {
        assert_eq!(
            one("camera=Canon"),
            Term::Text {
                field: TextField::Camera,
                op: TextOp::Equals,
                value: "canon".into()
            }
        );
        assert_eq!(
            one("make!=sony"),
            Term::Text {
                field: TextField::Make,
                op: TextOp::NotEquals,
                value: "sony".into()
            }
        );
        assert!(refused("lens>50").contains("words"));
        assert!(refused("name:").contains("wants a value"));
    }

    #[test]
    fn numbers_come_with_their_units_and_fractions() {
        let value = |t: &str| match one(t) {
            Term::Number { value, .. } => value,
            other => panic!("{t}: {other:?}"),
        };
        assert_eq!(value("focal:50mm"), 50.0);
        assert_eq!(value("focal<=35"), 35.0);
        assert_eq!(value("aperture:f/2.8"), 2.8);
        assert_eq!(value("aperture>f4"), 4.0);
        assert_eq!(value("shutter<1/250"), 1.0 / 250.0);
        assert_eq!(value("shutter>=2s"), 2.0);
        assert_eq!(value("iso:ISO800"), 800.0);
        assert_eq!(value("rating:0"), 0.0);
        assert_eq!(value("focal:23.9"), 23.9);
        // `mm` is `focal`, and a term as typed in the bar.
        assert_eq!(one("mm<=35"), one("focal<=35"));
        assert_eq!(value("MM>=24mm"), 24.0);
        assert!(is_term("mm<=35") && is_term("mm:50"));
        assert!(!is_term("mm") && !is_term("mmm<=35"));
        assert!(refused("iso:high").contains("number"));
        assert!(refused("rating>9").contains("0 to 5"));
        assert!(refused("shutter:1/0").contains("number"));
    }

    #[test]
    fn a_date_is_a_prefix_spelled_either_way() {
        let value = |t: &str| match one(t) {
            Term::Date { value, .. } => value,
            other => panic!("{t}: {other:?}"),
        };
        assert_eq!(value("date:2026"), "2026");
        assert_eq!(value("date:2026-09"), "2026-09");
        assert_eq!(value("date:2026:09:21"), "2026-09-21");
        assert_eq!(value("date>=2026-09-21T15:30"), "2026-09-21 15:30");
        assert_eq!(
            value(r#"date:"2026-09-21 15:30:00""#),
            "2026-09-21 15:30:00"
        );
        assert_eq!(value("taken<2027"), "2027");
        assert!(refused("date:sept").contains("a date is"));
        assert!(refused("date:2026-9").contains("a date is"));
        assert!(refused("date:2026-09-21-01").contains("a date is"));
        assert!(refused("date:2026T15").contains("a date is"));
    }

    #[test]
    fn a_picked_date_holds_the_days_under_a_year_or_a_month() {
        let filter = Filter {
            terms: vec![Term::Facet {
                facet: Facet::Date,
                values: vec!["2026".into(), "2025-04".into(), "2024-01-02".into()],
            }],
        };
        let (sql, params) = filter.to_sql();
        let like = "substr(files.taken_at, 1, 10) LIKE ?";
        assert_eq!(sql, format!("({like} OR {like} OR {like})"));
        assert_eq!(
            params,
            [
                Param::Text("2026%".into()),
                Param::Text("2025-04%".into()),
                Param::Text("2024-01-02%".into())
            ]
        );
        // Wildcard characters in a value are stripped; a wildcard-only value matches nothing.
        let odd = Filter {
            terms: vec![Term::Facet {
                facet: Facet::Date,
                values: vec!["20_6%".into()],
            }],
        };
        assert_eq!(odd.to_sql().1, [Param::Text("206%".into())]);
        let only_wild = Filter {
            terms: vec![Term::Facet {
                facet: Facet::Date,
                values: vec!["%_".into()],
            }],
        };
        assert_eq!(only_wild.to_sql(), ("0".to_string(), vec![]));
    }

    #[test]
    fn flags_labels_and_missing_are_named_values() {
        assert_eq!(
            one("flag:pick"),
            Term::Flag {
                is: true,
                flag: Flag::Pick
            }
        );
        assert_eq!(
            one("flag!=reject"),
            Term::Flag {
                is: false,
                flag: Flag::Reject
            }
        );
        assert_eq!(
            one("flag:unflagged"),
            Term::Flag {
                is: true,
                flag: Flag::None
            }
        );
        assert_eq!(
            one("label:Red"),
            Term::Label {
                is: true,
                label: Label::Red
            }
        );
        assert_eq!(
            one("label!=none"),
            Term::Label {
                is: false,
                label: Label::None
            }
        );
        assert_eq!(one("missing:yes"), Term::Missing(true));
        assert_eq!(one("missing!=yes"), Term::Missing(false));
        assert_eq!(one("has:versions"), Term::HasVersions(true));
        assert_eq!(one("has!=versions"), Term::HasVersions(false));
        assert_eq!(one("has:gps"), Term::HasGps(true));
        assert_eq!(one("has!=gps"), Term::HasGps(false));
        assert!(refused("has:position").contains("has:gps"));
        assert!(refused("has:location").contains("has:gps"));
        assert!(Filter::parse("missing:no").unwrap().mentions_missing());
        assert!(!Filter::parse("flag:pick").unwrap().mentions_missing());
        assert!(refused("flag:maybe").contains("pick, reject or none"));
        assert!(refused("label:grey").contains("red, yellow"));
        assert!(refused("flag>pick").contains("takes"));
    }

    #[test]
    fn an_unknown_field_is_refused_and_a_word_with_a_colon_is_a_word() {
        let said = refused("camra:R6");
        assert!(said.contains("no field called camra"), "{said}");
        assert!(said.contains("camera"), "{said}");
        // Starts with a digit: not a field, a word.
        assert_eq!(one("12:30"), Term::Word("12:30".into()));
        // Letters but no operator: a word.
        assert_eq!(one("IMG_0001"), Term::Word("img_0001".into()));
    }

    #[test]
    fn the_sql_binds_one_parameter_a_question_mark() {
        let checks = [
            (
                r#"camera:"EOS R6""#,
                "(ulower(files.camera) LIKE ? ESCAPE '\\' \
                 OR ulower(cameraname(files.camera)) LIKE ? ESCAPE '\\')",
            ),
            ("make=Canon", "ulower(files.make) = ?"),
            (
                "lens!=kit",
                "(lenskey(files.lens) <> ? AND lenskey(files.lens) <> '')",
            ),
            ("iso>=3200", "files.iso >= ?"),
            ("iso!=100", "files.iso <> ?"),
            ("rating:3", "files.rating = ?"),
            ("focal:50", "(files.focal >= ? AND files.focal <= ?)"),
            ("shutter!=1/250", "(files.shutter < ? OR files.shutter > ?)"),
            ("aperture<2", "files.aperture < ?"),
            ("date:2026-09", "substr(files.taken_at, 1, ?) = ?"),
            ("date<=2026", "substr(files.taken_at, 1, ?) <= ?"),
            ("date!=2026", "substr(files.taken_at, 1, ?) <> ?"),
            ("flag:pick", "files.flag = ?"),
            ("label!=red", "files.label <> ?"),
            ("missing:yes", "files.missing_since IS NOT NULL"),
            ("missing:no", "files.missing_since IS NULL"),
            (
                "has:gps",
                "(files.pos_lat IS NOT NULL AND files.pos_lon IS NOT NULL)",
            ),
            (
                "has!=gps",
                "(files.pos_lat IS NULL OR files.pos_lon IS NULL)",
            ),
            (
                "keyword:wedding",
                "EXISTS (SELECT 1 FROM keywords k WHERE k.file = files.id AND ulower(k.word) LIKE ? ESCAPE '\\')",
            ),
            (
                "keyword=wedding",
                "EXISTS (SELECT 1 FROM keywords k WHERE k.file = files.id AND (ulower(k.word) = ? OR ulower(k.word) LIKE ? ESCAPE '\\' OR ulower(k.word) = ?))",
            ),
            (
                "keyword!=wedding",
                "NOT EXISTS (SELECT 1 FROM keywords k WHERE k.file = files.id AND (ulower(k.word) = ? OR ulower(k.word) LIKE ? ESCAPE '\\' OR ulower(k.word) = ?))",
            ),
            ("kind:raw", "filekind(files.name) = ?"),
            ("kind!=jpg", "filekind(files.name) <> ?"),
        ];
        for (text, want) in checks {
            let (sql, params) = Filter::parse(text).unwrap().to_sql();
            assert_eq!(sql, want, "{text}");
            assert_eq!(sql.matches('?').count(), params.len(), "{text}: {params:?}");
        }
        // The date binds its own length, so the prefix is compared
        // against that much of the file's date.
        let (_, params) = Filter::parse("date:2026-09").unwrap().to_sql();
        assert_eq!(params, vec![Param::Int(7), Param::Text("2026-09".into())]);
        // A real's strict comparison is against the edge of its
        // window, the near edge for < and >=, the far one for <= and
        // >; equality binds both.
        let real = |t: &str| match Filter::parse(t).unwrap().to_sql().1.as_slice() {
            [Param::Real(v)] => *v,
            other => panic!("{t}: {other:?}"),
        };
        assert!((real("aperture<2.8") - 2.8 * 0.995).abs() < 1e-12);
        assert!((real("aperture>=2.8") - 2.8 * 0.995).abs() < 1e-12);
        assert!((real("aperture<=2.8") - 2.8 * 1.005).abs() < 1e-12);
        assert!((real("aperture>2.8") - 2.8 * 1.005).abs() < 1e-12);
        // A focal length's window is a tenth of a millimetre, not a
        // percent: 23.9 is not 24.
        let (_, params) = Filter::parse("focal:50").unwrap().to_sql();
        match params.as_slice() {
            [Param::Real(lo), Param::Real(hi)] => {
                assert!(
                    (lo - 49.95).abs() < 1e-9 && (hi - 50.05).abs() < 1e-9,
                    "{params:?}"
                );
            }
            other => panic!("{other:?}"),
        }
        assert!((real("focal>=24") - 23.95).abs() < 1e-9);
        // A whole number binds as one, whatever it was spelled as.
        assert_eq!(
            Filter::parse("iso:800").unwrap().to_sql().1,
            vec![Param::Int(800)]
        );
        // A word searches the name and the keywords with one
        // pattern, both sides folded.
        let (sql, params) = Filter::parse("Har%bor").unwrap().to_sql();
        assert_eq!(params, vec![Param::Text("%har\\%bor%".into()); 2]);
        assert!(sql.starts_with("(ulower(files.name) LIKE ?"), "{sql}");
        // And a text value is folded at parse time.
        assert_eq!(
            Filter::parse("camera:ÄRGER").unwrap().to_sql().1,
            vec![Param::Text("%ärger%".into()); 2]
        );
    }

    /// `focal:35,85` is either of the two, `!=` neither, and each
    /// value is read and checked as it would be on its own.
    #[test]
    fn a_number_takes_several_values() {
        let sql = |t: &str| Filter::parse(t).unwrap().to_sql();
        assert_eq!(
            sql("iso:400,800,1600"),
            (
                "(files.iso = ? OR files.iso = ? OR files.iso = ?)".to_string(),
                vec![Param::Int(400), Param::Int(800), Param::Int(1600)]
            )
        );
        assert_eq!(sql("iso!=400,800").0, "(files.iso <> ? AND files.iso <> ?)");
        assert_eq!(
            sql("focal=35,85").0,
            "((files.focal >= ? AND files.focal <= ?) \
             OR (files.focal >= ? AND files.focal <= ?))"
        );
        assert_eq!(sql("focal:35mm,85mm"), sql("focal:35,85"));
        assert_eq!(sql("iso:ISO400,ISO800"), sql("iso:400,800"));
        assert_eq!(sql("shutter:1/250,1/60").1.len(), 4);
        assert_eq!(sql(r#"iso:"400, 800""#), sql("iso:400,800"));
        assert!(is_term("focal:35,85"));
        // An empty place or a value that is no number refuses the
        // whole term, and an ordering has no list to compare with.
        for text in [
            "iso:400,",
            "iso:,400",
            "iso:400,,800",
            "iso:400,high",
            "iso>=400,800",
            "focal<35,85",
        ] {
            assert!(refused(text).contains("wants a number"), "{text}");
        }
        assert!(refused("rating:3,9").contains("0 to 5"));
        assert!(refused("iso:400,1.5").contains("whole number"));
        assert!(refused("focus:0.5,2").contains("0 to 1"));
    }

    /// A bad value in a list is named, with its place in the list.
    #[test]
    fn a_bad_value_in_a_list_is_named_with_its_place() {
        assert_eq!(
            refused("iso:400,high,800"),
            r#"iso:400,high,800: iso wants a number, not "high" (value 2 of 3)"#
        );
        assert_eq!(
            refused("iso:400,"),
            r#"iso:400,: iso wants a number, not "" (value 2 of 2)"#
        );
        assert_eq!(
            refused("rating:9,3"),
            r#"rating:9,3: a rating is 0 to 5 stars, not "9" (value 1 of 2)"#
        );
        assert_eq!(
            refused("focus:0.5,2"),
            r#"focus:0.5,2: a focus score is 0 to 1, not "2" (value 2 of 2)"#
        );
        assert_eq!(
            refused("iso:400,1.5"),
            "iso:400,1.5: iso is a whole number; 1.5 is not one (value 2 of 2)"
        );
        // One value alone has no place to name.
        assert_eq!(
            refused("iso:high"),
            r#"iso:high: iso wants a number, not "high""#
        );
    }

    #[test]
    fn a_whole_number_field_refuses_a_fraction() {
        assert!(refused("rating>2.5").contains("whole number"));
        assert!(refused("iso>3199.6").contains("whole number"));
        assert!(refused("iso:1/2").contains("whole number"));
        assert_eq!(
            one("rating>2"),
            Term::Number {
                field: NumberField::Rating,
                op: Cmp::Gt,
                value: 2.0
            }
        );
        assert_eq!(
            one("iso:3200.0"),
            Term::Number {
                field: NumberField::Iso,
                op: Cmp::Eq,
                value: 3200.0
            }
        );
        // The real fields still take one.
        assert!(matches!(one("focal:24.5"), Term::Number { value, .. } if value == 24.5));
    }

    #[test]
    fn a_lone_quote_is_refused_and_arguments_are_one_term_each() {
        assert!(refused("\"").contains("a word is wanted"));
        assert!(refused("iso>=800 \"").contains("a word is wanted"));
        assert!(refused("\"\"").contains("a word is wanted"));
        // From a shell: an argument with a space is one term, with
        // or without quotes, and a blank argument is nothing.
        let f = Filter::from_terms(&["lens:RF 24", "iso>=3200", "", "low tide"]).unwrap();
        assert_eq!(
            f.terms,
            vec![
                Term::Text {
                    field: TextField::Lens,
                    op: TextOp::Contains,
                    value: "rf 24".into()
                },
                Term::Number {
                    field: NumberField::Iso,
                    op: Cmp::Ge,
                    value: 3200.0
                },
                Term::Word("low tide".into()),
            ]
        );
        assert_eq!(
            Filter::from_terms(&["lens:\"RF 24\""]).unwrap().terms,
            Filter::from_terms(&["lens:RF 24"]).unwrap().terms
        );
        assert!(Filter::from_terms::<&str>(&[]).unwrap().is_empty());
        assert!(Filter::from_terms(&["camra:R6"]).is_err());
        // A whole filter in one argument is refused with the hint,
        // whether it starts with a field or a word.
        let said = Filter::from_terms(&["camera:R6 iso>=3200"])
            .unwrap_err()
            .to_string();
        assert!(said.contains("one term per argument"), "{said}");
        assert!(said.contains("iso>=3200"), "{said}");
        assert!(
            Filter::from_terms(&["harbor flag:pick"])
                .unwrap_err()
                .to_string()
                .contains("one term per argument")
        );
        // A value with a space and no operator in it is fine, and so
        // is a token that starts with a digit.
        assert!(Filter::from_terms(&["lens:RF 24-105", "keyword:noon 12:30"]).is_ok());
    }

    /// A file's kind is read from its extension, case aside: a raw by
    /// the decoder's list, a picture by its format, its two spellings
    /// one kind.
    #[test]
    fn a_files_kind_is_raw_or_its_pictures_format() {
        let kind = |name: &str| kind_of(Path::new(name));
        for name in ["a.CR3", "b.nef", "c.dng", "dir.jpg/d.RAF"] {
            assert_eq!(kind(name), Some(RAW), "{name}");
        }
        assert_eq!(kind("a.jpg"), Some("jpeg"));
        assert_eq!(kind("a.JPEG"), Some("jpeg"));
        assert_eq!(kind("a.tif"), Some("tiff"));
        assert_eq!(kind("a.Tiff"), Some("tiff"));
        assert_eq!(kind("a.png"), Some("png"));
        assert_eq!(kind("a.JXL"), Some(JXL));
        for name in ["a.xmp", "a.gif", "jpg", "a.cr3.txt", ""] {
            assert_eq!(kind(name), None, "{name}");
        }
        // Every extension either list takes has a kind, and the
        // kinds are five, with a HEIF's a sixth where one is read.
        let heif = greycard_core::picture::heif_readable();
        for ext in greycard_core::decode::RAW_EXTENSIONS {
            assert_eq!(kind(&format!("x.{ext}")), Some(RAW), "{ext}");
        }
        for ext in greycard_core::picture::EXTENSIONS {
            let readable = heif || !greycard_core::picture::HEIF_EXTENSIONS.contains(&ext);
            assert_eq!(kind(&format!("x.{ext}")).is_some(), readable, "{ext}");
        }
        if heif {
            assert_eq!(kinds(), ["raw", "jpeg", "png", "tiff", "jxl", "heif"]);
            assert_eq!(kind("IMG_0001.HEIC"), Some(HEIF));
            assert_eq!(kind("a.heif"), Some(HEIF));
        } else {
            assert_eq!(kinds(), ["raw", "jpeg", "png", "tiff", "jxl"]);
            assert_eq!(kind("IMG_0001.HEIC"), None);
        }
    }

    #[test]
    fn a_kind_is_named_and_anything_else_is_refused_with_the_kinds() {
        assert_eq!(
            one("kind:raw"),
            Term::Kind {
                is: true,
                kind: RAW
            }
        );
        assert_eq!(
            one("kind=jpeg"),
            Term::Kind {
                is: true,
                kind: "jpeg"
            }
        );
        assert_eq!(
            one("kind!=raw"),
            Term::Kind {
                is: false,
                kind: RAW
            }
        );
        // The extensions' spellings, a plural and any case.
        for (text, kind) in [
            ("kind:jpg", "jpeg"),
            ("kind:JPEGs", "jpeg"),
            ("kind:tif", "tiff"),
            ("kind:TIFFS", "tiff"),
            ("kind:pngs", "png"),
            ("kind:jxl", JXL),
            ("kind:Raws", RAW),
        ] {
            assert_eq!(one(text), Term::Kind { is: true, kind }, "{text}");
        }
        // A raw's own extension would be every raw; a format the
        // editor does not open is no kind.
        for text in ["kind:nef", "kind:gif", "kind:rawss", "kind:s"] {
            let said = refused(text);
            assert!(said.contains(&kinds_said()), "{said}");
        }
        assert!(refused("kind>raw").contains("takes"));
        assert!(is_term("kind:raw") && is_term("KIND!=jpg"));
    }

    #[test]
    fn a_like_pattern_escapes_its_own_wildcards() {
        assert_eq!(contains_pattern("a_b%c\\d"), "%a\\_b\\%c\\\\d%");
        assert_eq!(contains_pattern("plain"), "%plain%");
    }

    #[test]
    fn the_names_round_trip() {
        for flag in Flag::ALL {
            assert_eq!(flag_from_name(flag_name(flag)), flag);
        }
        for label in Label::ALL {
            assert_eq!(label_from_name(label_name(label)), label);
        }
        assert_eq!(flag_from_name("picked"), Flag::None);
        assert_eq!(label_from_name("grey"), Label::None);
    }
}
