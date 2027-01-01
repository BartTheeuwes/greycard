//! RawTherapee's processing profiles read: the `.pp3` beside a raw,
//! its rating, label and trash mark carried into the meta exactly,
//! and the parts of its edit that mean something here mapped onto an
//! edit.
//!
//! A `.pp3` is a GLib key file: `[Section]` lines, `Key=value` under
//! them, whole-line comments. RawTherapee writes every tool it has,
//! most of them switched off, so a profile is read for what it sets
//! rather than for what it names. The `[General]` section is exact:
//! `Rank` is the stars, 0 to 5; `ColorLabel` is RawTherapee's 0 to 5,
//! none, red, yellow, green, blue and purple (its file browser's
//! `FILEBROWSER_POPUPCOLORLABEL0..5`, "Label: None" to "Label:
//! Purple"), the same five as [`Label`]; `InTrash=true` is a reject.
//!
//! The edit is a starting point, as a Lightroom preset's is
//! ([`crate::lightroom`]), and is said to be. Two things are the same
//! here as there and come across as they are: the geometry's quarter
//! turns, mirrors and fine angle, since RawTherapee's rotation samples
//! the source through the same matrix [`Geometry::to_source`] does,
//! positive counter-clockwise on the screen; and the lateral
//! chromatic aberration set by hand, a scale on the red's and the
//! blue's radius in both. The rest is approximate: the exposure in
//! stops lands on a different tone pipeline; the white balance's
//! kelvin is put where RawTherapee puts it (on the black body's locus
//! to 4000 K, on daylight's above) and its green, a multiplier on the
//! white's green channel, is taken as Duv from there, but the white
//! reaches the camera through RawTherapee's matrices there and this
//! engine's here; the crop is in RawTherapee's pixels of its own
//! decode of the frame, which can differ from this one's by a few at
//! the edges, and on its picture as zoomed, which is undone here only
//! for the zoom a fine angle's fill or the transforms' scales make; the
//! manual distortion is a linear term in half diagonals there and a
//! poly3 in half shorter sides here, fitted to agree at the center
//! and the corner; and a lens profile there is looked up from
//! lensfun here, whatever RawTherapee took it from.
//!
//! RawTherapee's tone curves are not carried. Its curve does the tone
//! mapping a raw gets from the base curve here, so laid over that
//! curve it would apply the contrast twice; its auto-matched curve,
//! an imitation of the camera's JPEG, is the base curve's job here
//! outright. What has no counterpart, or none clear enough to guess
//! at, is passed over and named: a section by RawTherapee's name for
//! it when it is switched on ("Local Contrast", "Wavelet"), a key by
//! its section's and its own when the section is one read here
//! ("Exposure Contrast").
//!
//! What is carried is what the profile sets off RawTherapee's neutral,
//! as a preset carries what it sets ([`Carry::Set`]): over a frame
//! with no history here nothing else could differ. An import forced
//! over a frame developed here carries every setting a section read
//! here speaks to, neutral ones too ([`Carry::Every`]), so the frame
//! comes out as RawTherapee has it. Either way one thing is written
//! that the profile may not set: the camera's white balance, which is
//! carried whenever the profile says "Camera". The chromatic
//! aberration set by hand is a part of its own, apart from the lens
//! profile's switch for it, so a lens profile carried leaves the
//! frame's hand-set amounts as they are unless the profile sets some
//! (or, forced, has the section at all).
//!
//! ART, Alberto Griggio's fork of RawTherapee, writes the same key
//! file as `.arp` ([`Dialect`]), keeping the sections it took from
//! RawTherapee under their names and keys, so the one reader reads
//! both. Where ART changed a meaning this reader relies on, ART's
//! value is named rather than read by RawTherapee's rule: its
//! `[Exposure]` black and saturation (the second moved to a tool of
//! its own), and a white balance kept as multipliers. A read section
//! ART has switched off (`Enabled=false`, a switch most of the
//! sections RawTherapee writes have none of) reads as its neutral.
//! ART's own tools are named as any other section. ART's `exif` lens
//! mode is RawTherapee's `metadata`; and since ART keeps the cull in
//! its XMP sidecar by default, an `.arp` carries a rank, a label or a
//! trash mark only when it sets one, never one cleared.

use std::path::Path;

use greycard_edit::geometry::{Aspect, Crop, Geometry, MIN_CROP};
use greycard_edit::meta::{Flag, Label, Meta, STARS};
use greycard_edit::preset::{Choice, Part, Preset, Section};
use greycard_edit::{Edit, Error, Result, Sidecar, WhiteBalance, history};

/// The profile versions this reader was written against: from the
/// one that stored a histogram-matched curve's origin (RawTherapee
/// 5.5's era) to the newest at the time of writing. A profile outside
/// them is read all the same, and the report says so.
pub const KNOWN_VERSIONS: std::ops::RangeInclusive<u32> = 340..=353;

/// The name the history and the report give the import's source.
pub const SOURCE: &str = "RawTherapee";

/// Which editor wrote a profile, told by its file's extension:
/// RawTherapee's `.pp3`, or ART's `.arp`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Dialect {
    #[default]
    RawTherapee,
    Art,
}

impl Dialect {
    /// Each, in the order a profile beside a frame is taken when it has
    /// both. ART's first: ART is the fork RawTherapee's users came to,
    /// and RawTherapee never reads an `.arp`, so a frame with both was
    /// most likely edited in RawTherapee and since in ART. A fixed
    /// order rather than the newer file's: a copy can reset a file's
    /// time, and the offer and the import must agree run to run.
    pub const BY_PRECEDENCE: [Dialect; 2] = [Dialect::Art, Dialect::RawTherapee];

    /// The extension of its profiles, without the dot.
    pub fn extension(self) -> &'static str {
        match self {
            Dialect::RawTherapee => "pp3",
            Dialect::Art => "arp",
        }
    }

    /// The editor's name, for the report and the history.
    pub fn name(self) -> &'static str {
        match self {
            Dialect::RawTherapee => SOURCE,
            Dialect::Art => "ART",
        }
    }

    /// The dialect of the profile at `path`, by its extension.
    pub fn of_path(path: &Path) -> Option<Self> {
        let ext = path.extension()?.to_str()?;
        Self::BY_PRECEDENCE
            .into_iter()
            .find(|d| ext.eq_ignore_ascii_case(d.extension()))
    }

    /// The profile versions this reader knows. ART numbers its own from
    /// 1000, apart from RawTherapee's, and is read by its keys' names
    /// alone, so none of its is too new.
    fn known_versions(self) -> std::ops::RangeInclusive<u32> {
        match self {
            Dialect::RawTherapee => KNOWN_VERSIONS,
            Dialect::Art => 1000..=u32::MAX,
        }
    }
}

/// A key file, parsed: its sections in the order the file has them,
/// each with its keys in order. A section named twice is one section,
/// and a key given twice in one is its last value. Looked up by a walk
/// of the list: a profile has some sixty sections of a few dozen keys,
/// and is read once.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Profile {
    sections: Vec<(String, Vec<(String, String)>)>,
}

impl Profile {
    /// The value of `key` in `section`, as written, unescaped.
    pub fn get(&self, section: &str, key: &str) -> Option<&str> {
        self.keys(section)?
            .iter()
            .rev()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v.as_str())
    }

    /// The keys of `section`, if the file has it.
    pub fn keys(&self, section: &str) -> Option<&[(String, String)]> {
        self.sections
            .iter()
            .find(|(name, _)| name == section)
            .map(|(_, keys)| keys.as_slice())
    }

    /// The sections' names, in the file's order.
    pub fn sections(&self) -> impl Iterator<Item = &str> {
        self.sections.iter().map(|(name, _)| name.as_str())
    }

    /// A number, finite: `nan` and `inf` parse as floats, and either
    /// carried into an edit would write a sidecar that does not read.
    fn num(&self, section: &str, key: &str) -> Option<f64> {
        self.get(section, key)?
            .trim()
            .parse::<f64>()
            .ok()
            .filter(|v| v.is_finite())
    }

    fn int(&self, section: &str, key: &str) -> Option<i64> {
        self.get(section, key)?.trim().parse::<i64>().ok()
    }

    /// A key file's boolean: `true` or `1`, `false` or `0`.
    fn flag(&self, section: &str, key: &str) -> Option<bool> {
        match self.get(section, key)?.trim() {
            "true" | "1" => Some(true),
            "false" | "0" => Some(false),
            _ => None,
        }
    }
}

/// Read a key file. Lines are trimmed; a line starting `#` or `;` is
/// a comment; a value is unescaped as GLib escapes it (`\s`, `\n`,
/// `\t`, `\r`, `\\`) and a pair of double quotes around it dropped,
/// for a profile written by hand. A line before the first section, or
/// without an `=`, is passed over. Refused only when there is no
/// section at all, which is not a profile.
pub fn parse(text: &str) -> Result<Profile> {
    let mut profile = Profile::default();
    let mut current: Option<usize> = None;
    for line in text.trim_start_matches('\u{feff}').lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') || line.starts_with(';') {
            continue;
        }
        if let Some(name) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
            let name = name.trim();
            current = Some(match profile.sections.iter().position(|(n, _)| n == name) {
                Some(i) => i,
                None => {
                    profile.sections.push((name.to_string(), Vec::new()));
                    profile.sections.len() - 1
                }
            });
            continue;
        }
        let (Some(i), Some((key, value))) = (current, line.split_once('=')) else {
            continue;
        };
        let value = value.trim();
        let value = value
            .strip_prefix('"')
            .and_then(|v| v.strip_suffix('"'))
            .unwrap_or(value);
        profile.sections[i]
            .1
            .push((key.trim().to_string(), unescape(value)));
    }
    if profile.sections.is_empty() {
        return Err(Error::Pp3("no sections in the file".into()));
    }
    Ok(profile)
}

fn unescape(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    let mut chars = value.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('s') => out.push(' '),
            Some('n') => out.push('\n'),
            Some('t') => out.push('\t'),
            Some('r') => out.push('\r'),
            Some(other) => out.push(other),
            None => out.push('\\'),
        }
    }
    out
}

/// What the import knows of the frame a profile is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Frame {
    /// The frame's size the way up the camera's tag stands it, which
    /// is the frame RawTherapee measures its crop on; none when the
    /// file will not say. Without it the crop is passed over.
    pub size: Option<(u32, u32)>,
    /// The frame carries a quarter turn of its own here
    /// ([`Sidecar::turn`]), which RawTherapee never saw: its crop,
    /// rotation and turns would land on a different picture, so they
    /// are passed over.
    pub turned: bool,
}

/// How much of a profile's edit is carried.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Carry {
    /// What the profile sets off RawTherapee's neutral, as a preset
    /// carries what it sets: for a frame with no history here, whose
    /// edit is this engine's default and has nothing to take back.
    #[default]
    Set,
    /// Every setting a section read here speaks to, the neutral ones
    /// too: for an import forced over a frame developed here, which
    /// should come out as RawTherapee has it, an exposure set back to
    /// nothing there set back to nothing here.
    Every,
}

/// The `[General]` section: what comes into the meta, exactly. A key
/// the profile does not have leaves its field as it is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Rated {
    pub rating: Option<u8>,
    pub label: Option<Label>,
    /// `InTrash`: true a reject. False clears a reject, and leaves a
    /// pick, since RawTherapee has no pick to say otherwise.
    pub trash: Option<bool>,
}

impl Rated {
    /// Nothing to carry.
    pub fn is_empty(&self) -> bool {
        *self == Rated::default()
    }

    /// Put it into `meta`; whether anything changed.
    pub fn apply(&self, meta: &mut Meta) -> bool {
        let before = meta.clone();
        if let Some(stars) = self.rating {
            meta.set_rating(stars);
        }
        if let Some(label) = self.label {
            meta.label = label;
        }
        match self.trash {
            Some(true) => meta.flag = Flag::Reject,
            Some(false) if meta.flag == Flag::Reject => meta.flag = Flag::None,
            _ => {}
        }
        *meta != before
    }
}

/// A profile read, with what came across and what could not.
#[derive(Debug, Clone, PartialEq)]
pub struct Imported {
    /// The editor that wrote it.
    pub dialect: Dialect,
    /// `[Version] AppVersion`, as written.
    pub app_version: Option<String>,
    /// `[Version] Version`, the profile's own version.
    pub version: Option<u32>,
    pub rated: Rated,
    /// The edit's settings, as the parts and sections of a preset, so
    /// that each lands on a frame as a preset's would and nothing else
    /// of the frame's edit moves.
    pub preset: Preset,
    /// The crop, the angle and the quarter turns, whole, when the
    /// profile set any of them, or under [`Carry::Every`] has their
    /// sections at all.
    pub geometry: Option<Geometry>,
    /// The profile's crop could not be placed (the frame's size is not
    /// known), so the crop the frame has, with its aspect and way up,
    /// is kept under the geometry carried rather than cleared by it.
    pub keeps_crop: bool,
    /// What came across as it is, in a few words each.
    pub exact: Vec<String>,
    /// What came across as a likeness.
    pub approximated: Vec<String>,
    /// What came across at RawTherapee's neutral, carried only under
    /// [`Carry::Every`].
    pub neutral: Vec<String>,
    /// What was set and has no place here: a section's name, or a
    /// section's and a key's, with a reason after a section read here
    /// that could not be carried.
    pub skipped: Vec<String>,
}

impl Imported {
    /// `onto` with the profile's edit laid over it. The geometry is
    /// replaced but for what a profile has nothing to say about: the
    /// keystone, which RawTherapee's Perspective does by a model of its
    /// own (named, not carried), the stretch, the shear, and the
    /// strength beside it, the desqueeze, and a crop the profile could not place
    /// ([`Self::keeps_crop`]).
    pub fn applied(&self, onto: &Edit) -> Edit {
        let mut edit = self.preset.applied(onto);
        if let Some(g) = &self.geometry {
            let old = &onto.geometry;
            let mut g = g.clone();
            g.vertical = old.vertical;
            g.horizontal = old.horizontal;
            g.stretch = old.stretch;
            g.shear = old.shear;
            g.strength = old.strength;
            g.desqueeze = old.desqueeze;
            if self.keeps_crop {
                g.crop = old.crop;
                g.aspect = old.aspect;
                g.portrait = old.portrait;
                g.past_edge = old.past_edge;
                g.fill_edge = old.fill_edge;
            }
            edit.geometry = g;
        }
        edit
    }

    /// Whether the profile carries anything into the edit.
    pub fn has_edit(&self) -> bool {
        !self.preset.is_empty() || self.geometry.is_some()
    }

    /// A word on the profile's version when it is not one this reader
    /// knows; none when it is.
    pub fn version_note(&self) -> Option<String> {
        let known = self.dialect.known_versions();
        match self.version {
            None => Some("no profile version; read as a current one".into()),
            Some(v) if v > *known.end() => Some(format!(
                "profile version {v} is newer than this reader knows ({}); read as that",
                known.end()
            )),
            Some(v) if v < *known.start() => Some(format!(
                "profile version {v} is older than this reader knows ({}); read as that",
                known.start()
            )),
            Some(_) => None,
        }
    }

    /// Where the profile came from, in words: "RawTherapee 5.10,
    /// profile version 351".
    pub fn source(&self) -> String {
        let name = self.dialect.name();
        let app = match self.app_version.as_deref().map(str::trim) {
            Some(v) if !v.is_empty() => format!("{name} {v}"),
            _ => name.to_string(),
        };
        match self.version {
            Some(v) => format!("{app}, profile version {v}"),
            None => app,
        }
    }

    /// The report, a line a kind that has something to say: the kind
    /// in a word for a column, then the words.
    pub fn report(&self) -> Vec<(&'static str, String)> {
        let mut lines = Vec::new();
        if let Some(note) = self.version_note() {
            lines.push(("version", note));
        }
        if !self.exact.is_empty() {
            lines.push(("exact", self.exact.join(", ")));
        }
        if !self.approximated.is_empty() {
            lines.push(("approximate", self.approximated.join(", ")));
        }
        if !self.neutral.is_empty() {
            lines.push(("neutral", self.neutral.join(", ")));
        }
        if !self.skipped.is_empty() {
            lines.push(("no place", self.skipped.join(", ")));
        }
        lines
    }
}

/// Parse a profile and map it for `frame`, carrying what it sets.
pub fn read(text: &str, frame: Frame) -> Result<Imported> {
    read_carrying(text, frame, Carry::Set)
}

/// Parse a profile and map it for `frame`, carrying as `carry` says.
pub fn read_carrying(text: &str, frame: Frame, carry: Carry) -> Result<Imported> {
    read_as(text, frame, carry, Dialect::RawTherapee)
}

/// [`read_carrying`] for a profile `dialect` wrote.
pub fn read_as(text: &str, frame: Frame, carry: Carry, dialect: Dialect) -> Result<Imported> {
    Ok(map(&parse(text)?, frame, carry, dialect))
}

/// The transforms' shared settings: AutoFill and the scales, read
/// with the crop.
const COMMON: &str = "Common Properties for Transformations";

/// Sections that hold no edit of their own: the version and the
/// meta, read above; the transforms' shared settings, read with the
/// crop (their scales named there when they do something that cannot
/// be carried); the raw's own processing (the demosaic, the raw-level
/// corrections and white balance, the camera profile and the output
/// space), which is this engine's choice for a raw and not an edit to
/// carry; the highlight reconstruction and the capture sharpening,
/// which RawTherapee switches on in every profile it writes and this
/// engine always does; and the metadata an export writes.
const PLUMBING: &[&str] = &[
    "Version",
    "General",
    COMMON,
    "Color Management",
    "RAW",
    "RAW Bayer",
    "RAW X-Trans",
    "RAW Preprocess WB",
    "HLRecovery",
    "PostDemosaicSharpening",
    "MetaData",
    "Exif",
    "IPTC",
];

/// Sections read here, whose keys are reported one by one.
const READ: &[&str] = &[
    "Exposure",
    "White Balance",
    "Crop",
    "Coarse Transformation",
    "Rotation",
    "Distortion",
    "LensProfile",
    "CACorrection",
];

/// The profile `dialect` wrote, mapped, carrying as `carry` says.
pub fn map(p: &Profile, frame: Frame, carry: Carry, dialect: Dialect) -> Imported {
    let every = carry == Carry::Every;
    let art = dialect == Dialect::Art;
    // A read section switched off reads as its neutral: ART gives a
    // switch to tools RawTherapee has none for, its Exposure among them.
    let off = |section: &str| p.flag(section, "Enabled") == Some(false);
    let num = |section: &str, key: &str| {
        if off(section) {
            Some(0.0)
        } else {
            p.num(section, key)
        }
    };
    let mut edit = Edit::default();
    let mut sections = Vec::new();
    let mut parts = Vec::new();
    let mut exact = Vec::new();
    let mut approximated = Vec::new();
    let mut neutral = Vec::new();
    let mut skipped = Vec::new();

    // The meta, exactly; a value out of RawTherapee's range is named
    // rather than held to it. ART keeps the cull in its XMP sidecar by
    // default and writes no rank, no label and no trash mark here
    // whatever it is, so from an `.arp` only a label or a trash mark set
    // is carried: never one cleared.
    let mut rated = Rated::default();
    if let Some(rank) = p.int("General", "Rank") {
        match u8::try_from(rank).ok().filter(|r| *r <= STARS) {
            Some(r) => {
                rated.rating = Some(r);
                exact.push(match r {
                    1 => "1 star".to_string(),
                    r => format!("{r} stars"),
                });
            }
            None => skipped.push(format!("General Rank {rank}")),
        }
    }
    if let Some(n) = p.int("General", "ColorLabel").filter(|n| !(art && *n == 0)) {
        match usize::try_from(n).ok().and_then(|i| Label::ALL.get(i)) {
            Some(label) => {
                rated.label = Some(*label);
                exact.push(match label {
                    Label::None => "no label".to_string(),
                    l => format!("label {}", l.name().to_lowercase()),
                });
            }
            None => skipped.push(format!("General ColorLabel {n}")),
        }
    }
    if let Some(trash) = p.flag("General", "InTrash").filter(|t| *t || !art) {
        rated.trash = Some(trash);
        if trash {
            exact.push("reject".into());
        }
    }

    // Exposure: the compensation in stops is the same number on a
    // different tone pipeline.
    let wanted = |v: &f64| every || *v != 0.0;
    if let Some(ev) = num("Exposure", "Compensation").filter(wanted) {
        edit.light.exposure = (ev as f32).clamp(-5.0, 5.0);
        parts.push(Part::LightExposure);
        if ev == 0.0 {
            neutral.push("exposure 0".into());
        } else {
            approximated.push(format!("exposure {:+.2} EV", edit.light.exposure));
        }
    }
    // The black point, on RawTherapee's 0..65535 after the exposure:
    // a positive one takes that much of white to black, which here is
    // a crush by a fraction of mid grey. A negative one lifts by a
    // rule of its own, and is named. ART's black is on a scale of its
    // own, and is named too.
    if let Some(black) = num("Exposure", "Black").filter(wanted) {
        if art && black != 0.0 {
            skipped.push("Exposure Black".into());
        } else if black > 0.0 {
            let of_grey = black / 65535.0 / f64::from(greycard_core::develop::noise::MID_GREY);
            edit.light.tone.blacks = (-of_grey as f32).clamp(-0.3, 0.0);
            parts.push(Part::LightBlacks);
            approximated.push("black point".into());
        } else if black == 0.0 {
            parts.push(Part::LightBlacks);
            neutral.push("no black point".into());
        } else {
            skipped.push("Exposure Black (a lift)".into());
        }
    }
    // Saturation, ±100 with -100 grey, onto the global chroma scale
    // whose -1 is grey too. ART moved its saturation to a tool of its
    // own, so one under its Exposure is not one it wrote, and is named.
    if art {
        if num("Exposure", "Saturation").is_some_and(|s| s != 0.0) {
            skipped.push("Exposure Saturation".into());
        }
    } else if let Some(s) = num("Exposure", "Saturation").filter(wanted) {
        edit.color.saturation = (s as f32 / 100.0).clamp(-1.0, 1.0);
        parts.push(Part::ColorSaturation);
        if s == 0.0 {
            neutral.push("saturation 0".into());
        } else {
            approximated.push("saturation".into());
        }
    }
    for key in ["Brightness", "Contrast", "HighlightCompr"] {
        if num("Exposure", key).is_some_and(|v| v != 0.0) {
            skipped.push(format!("Exposure {key}"));
        }
    }
    for key in ["Curve", "Curve2"] {
        if !off("Exposure") && p.get("Exposure", key).is_some_and(|c| !is_linear_curve(c)) {
            skipped.push(format!("Exposure {key}"));
        }
    }

    // White balance: the camera's as it is; a temperature as the white
    // RawTherapee puts there ([`rt_white`]), and its green as a tint
    // on that. RawTherapee's green divides the white's green channel,
    // so above one the picture goes greener; near daylight the white
    // moves about 0.05 Duv for each unit of `1 - 1 / green`, and a
    // greener picture is a magenta white point, negative Duv.
    if p.keys("White Balance").is_some() {
        let method = p.get("White Balance", "Setting").unwrap_or("Camera").trim();
        if p.flag("White Balance", "Enabled") == Some(false) {
            skipped.push("White Balance (switched off)".into());
        } else if method.eq_ignore_ascii_case("Camera") {
            // The default either way; carried, so that a frame given
            // a white here takes the camera's back.
            edit.white_balance = WhiteBalance::AsShot;
            sections.push(Section::WhiteBalance);
            exact.push("white balance as shot".into());
        } else if method.to_ascii_lowercase().starts_with("auto")
            || (art && !matches!(method, "Custom" | "CustomTemp"))
        {
            // ART's other settings keep the white as multipliers, which
            // the temperature beside them does not say.
            skipped.push(format!("White Balance {method}"));
        } else if let Some(t) = p.num("White Balance", "Temperature").filter(|t| *t > 0.0) {
            let green = p
                .num("White Balance", "Green")
                .filter(|g| *g > 0.0)
                .unwrap_or(1.0);
            let (cct, duv) = rt_white(t);
            let tint = (duv - 0.05 * (1.0 - 1.0 / green)).clamp(-0.05, 0.05);
            edit.white_balance = WhiteBalance::Custom {
                temperature: cct.clamp(2000.0, 12000.0),
                tint,
            };
            sections.push(Section::WhiteBalance);
            approximated.push(format!("white balance {t:.0} K, green {green:.3}"));
        } else {
            skipped.push(format!("White Balance {method}"));
        }
        if p.num("White Balance", "Equal").is_some_and(|e| e != 1.0) {
            skipped.push("White Balance Equal".into());
        }
    }

    // The geometry: the quarter turns and the mirrors, the angle, the
    // crop. RawTherapee turns its picture clockwise by `Rotate` and
    // mirrors the turned picture; here the source is mirrored and
    // then turned counter-clockwise, so a mirror after the turn is a
    // mirror before it with the turn reversed.
    let quarters = p
        .int("Coarse Transformation", "Rotate")
        .map(|r| (r.rem_euclid(360) / 90) as i32)
        .unwrap_or(0);
    let hflip = p.flag("Coarse Transformation", "HorizontalFlip") == Some(true);
    let vflip = p.flag("Coarse Transformation", "VerticalFlip") == Some(true);
    let angle = num("Rotation", "Degree").filter(|d| *d != 0.0).map(|d| {
        (d as f32).clamp(
            -greycard_edit::geometry::MAX_ANGLE,
            greycard_edit::geometry::MAX_ANGLE,
        )
    });
    let crop = (p.flag("Crop", "Enabled") == Some(true)).then(|| {
        (
            p.num("Crop", "X").unwrap_or(0.0) as f32,
            p.num("Crop", "Y").unwrap_or(0.0) as f32,
            p.num("Crop", "W").unwrap_or(0.0) as f32,
            p.num("Crop", "H").unwrap_or(0.0) as f32,
        )
    });
    let turns_set = quarters != 0 || hflip || vflip;
    // Forced, a profile that has the sections at all says the
    // geometry, nothing set in them a geometry with nothing in it.
    let spoken = every
        && ["Coarse Transformation", "Rotation", "Crop"]
            .iter()
            .any(|s| p.keys(s).is_some());
    // AutoFill off, RawTherapee zooms by `Scale` and stretches by the
    // other two (the zoom one over them, as `ascale / scale_h` in its
    // transform); on, all three are one. Each is held to its slider's
    // 0.1 to 10 there, so that one written by hand as nothing at all
    // (1e-300) cannot make the crop's zoom infinite.
    let autofill = p.flag(COMMON, "AutoFill") != Some(false);
    let scale_of = |key: &str| {
        if autofill {
            1.0
        } else {
            p.num(COMMON, key).map_or(1.0, |s| s.clamp(0.1, 10.0)) as f32
        }
    };
    let (zoom, stretch) = (
        scale_of("Scale"),
        (scale_of("Scale horizontally"), scale_of("Scale vertically")),
    );
    let mut crop_carried = false;
    let mut keeps_crop = false;
    let mut geometry = None;
    if frame.turned && (turns_set || angle.is_some() || crop.is_some()) {
        for (set, name) in [
            (turns_set, "Coarse Transformation"),
            (angle.is_some(), "Rotation"),
            (crop.is_some(), "Crop"),
        ] {
            if set {
                skipped.push(format!("{name} (the frame is turned here)"));
            }
        }
    } else if turns_set || angle.is_some() || crop.is_some() || (spoken && !frame.turned) {
        let mut g = Geometry::default().turned(-quarters);
        if quarters != 0 {
            exact.push(format!("turned {}° clockwise", quarters * 90));
        }
        if hflip {
            g = g.flipped(false);
            exact.push("mirrored left to right".into());
        }
        if vflip {
            g = g.flipped(true);
            exact.push("mirrored top to bottom".into());
        }
        if let Some(a) = angle {
            g.angle = a;
            exact.push(format!("straightened {a:+.2}°"));
        }
        if let Some((x, y, w, h)) = crop {
            match frame.size {
                Some((fw, fh)) if w >= 1.0 && h >= 1.0 => {
                    let (pw, ph) = g.plane_size(fw as f32, fh as f32);
                    // RawTherapee's crop is on its picture as zoomed:
                    // by AutoFill's fill under an angle, or by the
                    // scales without it. This plane is not zoomed.
                    let scales = if autofill {
                        let fill = angle.map_or(1.0, |a| fill_scale(pw, ph, a));
                        (fill, fill)
                    } else {
                        let unzoom = |s: f32| Some(1.0 / zoom / s).filter(|u| u.is_finite());
                        (
                            unzoom(stretch.0).unwrap_or(1.0),
                            unzoom(stretch.1).unwrap_or(1.0),
                        )
                    };
                    g.crop = Some(crop_fractions((x, y, w, h), (pw, ph), scales));
                    if p.flag("Crop", "FixedRatio") == Some(true) {
                        g.aspect = ratio(p.get("Crop", "Ratio").unwrap_or(""));
                    }
                    // A named ratio's portrait is the crop's own way
                    // up; the image's own ratio's is against the
                    // plane's ([`Aspect::ratio`]): a tall crop of a
                    // tall frame is not turned.
                    g.portrait = if g.aspect == Aspect::Original {
                        (h > w) != (ph > pw)
                    } else {
                        h > w
                    };
                    approximated.push("crop".into());
                    crop_carried = true;
                }
                Some(_) => {
                    skipped.push("Crop (no size)".into());
                    keeps_crop = true;
                }
                None => {
                    skipped.push("Crop (the frame's size is not known)".into());
                    keeps_crop = true;
                }
            }
        }
        if g != Geometry::default() {
            geometry = Some(g);
        } else if spoken {
            geometry = Some(g);
            neutral.push("no crop or turn".into());
        }
    }
    // A zoom with no crop to carry it is a crop this engine was not
    // given; a stretch has no counterpart at all.
    if !crop_carried && zoom != 1.0 {
        skipped.push(format!("{COMMON} Scale"));
    }
    for (s, key) in [
        (stretch.0, "Scale horizontally"),
        (stretch.1, "Scale vertically"),
    ] {
        if s != 1.0 {
            skipped.push(format!("{COMMON} {key}"));
        }
    }

    // The lens: a profile is lensfun's here whichever RawTherapee
    // took, its three corrections switched as there. An LCP mode with
    // no file named is no profile there (`useLcp`). ART's `exif` is
    // RawTherapee's `metadata`.
    let mode = p
        .get("LensProfile", "LcMode")
        .map(str::trim)
        .unwrap_or("none");
    let mode = if art && mode == "exif" {
        "metadata"
    } else {
        mode
    };
    let no_lcp = mode == "lcp"
        && p.get("LensProfile", "LCPFile")
            .is_none_or(|f| f.trim().is_empty());
    let profiled = match mode {
        "none" | "" => false,
        "lcp" if no_lcp => false,
        "lfauto" => {
            exact.push("lens profile (lensfun)".into());
            true
        }
        "lfmanual" => {
            approximated.push("lens profile (lensfun, by the file's lens)".into());
            true
        }
        "lcp" => {
            approximated.push("lens profile (lensfun for the LCP)".into());
            true
        }
        "metadata" => {
            approximated.push("lens profile (lensfun for the file's own)".into());
            true
        }
        other => {
            skipped.push(format!("LensProfile LcMode {other}"));
            false
        }
    };
    if profiled {
        let on = |key: &str, default: bool| p.flag("LensProfile", key).unwrap_or(default);
        edit.lens.profile = true;
        edit.lens.distortion = on("UseDistortion", true);
        edit.lens.vignetting = on("UseVignette", true);
        edit.lens.chromatic_aberration = on("UseCA", false);
        parts.extend([
            Part::LensProfile,
            Part::LensVignetting,
            Part::LensChromaticAberration,
        ]);
    } else if every && p.keys("LensProfile").is_some() && (matches!(mode, "none" | "") || no_lcp) {
        edit.lens.profile = false;
        parts.push(Part::LensProfile);
        neutral.push("no lens profile".into());
    }
    if let Some(a) = num("Distortion", "Amount").filter(wanted) {
        let (w, h) = frame.size.unwrap_or((3, 2));
        edit.lens.manual = poly3_for(a, w as f64, h as f64).clamp(
            -greycard_edit::lens::MAX_MANUAL as f64,
            greycard_edit::lens::MAX_MANUAL as f64,
        ) as f32;
        parts.push(Part::LensDistortion);
        if a == 0.0 {
            neutral.push("no manual distortion".into());
        } else {
            approximated.push("manual distortion".into());
        }
    }
    // The hand-set aberration is a part of its own, apart from the
    // profile's switch: carried when the profile sets it, or forced
    // with the section there, and otherwise the frame's own.
    let red = num("CACorrection", "Red").unwrap_or(0.0);
    let blue = num("CACorrection", "Blue").unwrap_or(0.0);
    if red != 0.0 || blue != 0.0 || (every && p.keys("CACorrection").is_some()) {
        let m = greycard_edit::lens::MAX_MANUAL_CA;
        edit.lens.ca_red = (red as f32).clamp(-m, m);
        edit.lens.ca_blue = (blue as f32).clamp(-m, m);
        parts.push(Part::LensManualChromaticAberration);
        if red != 0.0 || blue != 0.0 {
            exact.push("chromatic aberration by hand".into());
        } else {
            neutral.push("no chromatic aberration by hand".into());
        }
    }

    // What else was set: a section switched on, or one with no switch
    // whose values say something.
    for name in p.sections() {
        if PLUMBING.contains(&name) || READ.contains(&name) {
            continue;
        }
        let on = match p.flag(name, "Enabled") {
            Some(on) => on,
            None => match name {
                // Every number at zero is no correction at all.
                "Perspective" => p
                    .keys(name)
                    .unwrap_or(&[])
                    .iter()
                    .any(|(_, v)| v.trim().parse::<f64>().is_ok_and(|n| n != 0.0)),
                "Vignetting Correction" => p.num(name, "Amount").is_some_and(|a| a != 0.0),
                // A section this reader does not know, with no switch
                // to say it is off: named, since nothing says it does
                // nothing.
                _ => true,
            },
        };
        if on && !skipped.iter().any(|s| s == name) {
            skipped.push(name.to_string());
        }
    }

    let choice = Choice {
        sections,
        parts,
        ..Choice::default()
    };
    Imported {
        dialect,
        app_version: p.get("Version", "AppVersion").map(str::to_string),
        version: p
            .int("Version", "Version")
            .and_then(|v| u32::try_from(v).ok()),
        rated,
        preset: Preset::from_choice(dialect.name(), &edit, &choice),
        geometry,
        keeps_crop,
        exact,
        approximated,
        neutral,
        skipped,
    }
}

/// The white RawTherapee puts at `kelvin`, as this engine's kelvin and
/// Duv. Up to 4000 K it is the black body's, on the locus; above, the
/// CIE daylight locus's, which sits above the black body's by about
/// 0.003 Duv between 5000 and 6500 K (`ColorTemp::temp2mulxyz`, from
/// the D illuminant's chromaticity at that temperature). A named
/// preset with a spectrum of its own there (a fluorescent, a lamp) is
/// taken at its kelvin all the same.
fn rt_white(kelvin: f64) -> (f64, f64) {
    if kelvin <= 4000.0 {
        return (kelvin, 0.0);
    }
    let t = kelvin.min(25000.0);
    let (t2, t3) = (t * t, t * t * t);
    let x = if t <= 7000.0 {
        -4.6070e9 / t3 + 2.9678e6 / t2 + 0.09911e3 / t + 0.244063
    } else {
        -2.0064e9 / t3 + 1.9018e6 / t2 + 0.24748e3 / t + 0.237040
    };
    let y = -3.0 * x * x + 2.87 * x - 0.275;
    match rawcolor::cct::chromaticity_to_temp_tint(rawcolor::Chromaticity::new(x, y)) {
        Some(tt) => (tt.cct, tt.duv),
        None => (kelvin, 0.0),
    }
}

/// Whether a curve's text is one that does nothing: empty, linear
/// (type 0), or a spline (type 1) or Catmull-Rom (type 4) whose
/// points all lie on the diagonal.
fn is_linear_curve(text: &str) -> bool {
    let values: Vec<f64> = text
        .split(';')
        .filter(|v| !v.trim().is_empty())
        .filter_map(|v| v.trim().parse().ok())
        .collect();
    match values.split_first() {
        None => true,
        Some((kind, _)) if *kind == 0.0 => true,
        Some((kind, points)) if *kind == 1.0 || *kind == 4.0 => points
            .chunks(2)
            .all(|xy| xy.len() == 2 && (xy[0] - xy[1]).abs() < 1e-6),
        Some(_) => false,
    }
}

/// How far RawTherapee's AutoFill zooms a `w` by `h` frame turned by
/// `degrees` so no corner is empty: the largest rectangle of the
/// frame's shape inside it turned. The distortion and the lens's own
/// fill are left out, which makes the crop under them approximate.
fn fill_scale(w: f32, h: f32, degrees: f32) -> f32 {
    let (s, c) = degrees.abs().to_radians().sin_cos();
    (w / (w * c + h * s)).min(h / (w * s + h * c)).min(1.0)
}

/// RawTherapee's crop in pixels of a `pw` by `ph` plane, as fractions
/// of this one's: scaled about the center by `scales`, across and
/// down, since its crop is on the picture zoomed by that much and this
/// one's on the plane unzoomed, then held to the plane. Never less
/// than [`MIN_CROP`] across where the plane allows it, and never a
/// panic where it does not: a crop at the very edge is held to the
/// edge.
fn crop_fractions(
    (x, y, w, h): (f32, f32, f32, f32),
    (pw, ph): (f32, f32),
    scales: (f32, f32),
) -> Crop {
    let span = |at: f32, len: f32, of: f32, scale: f32| {
        let start = (0.5 + (at / of - 0.5) * scale).clamp(0.0, 1.0 - MIN_CROP);
        let end = (0.5 + ((at + len) / of - 0.5) * scale)
            .max(start + MIN_CROP)
            .min(1.0);
        (start, end - start)
    };
    let (x, w) = span(x, w, pw, scales.0);
    let (y, h) = span(y, h, ph, scales.1);
    Crop { x, y, w, h }
}

/// A crop ratio as RawTherapee names it: "3:2", "As Image", or one
/// with words after it ("1.414 - DIN EN ISO 216"), the first word
/// read. Free when none of that reads.
fn ratio(name: &str) -> Aspect {
    let name = name.trim();
    if name.eq_ignore_ascii_case("As Image") {
        return Aspect::Original;
    }
    name.split_whitespace()
        .next()
        .and_then(Aspect::parse_ratio)
        .unwrap_or(Aspect::Free)
}

/// The poly3 `k1` for RawTherapee's distortion `amount`. There the
/// source's radius is the output's times `1 - a + a r`, `r` in half
/// diagonals; here it is times `1 - k + k ρ²`, `ρ` in half shorter
/// sides. Both scale the center by their constant and hold their unit
/// radius, so `k` is the one whose corner stands to its center as
/// RawTherapee's does: `(1 - k + k / c²) / (1 - k) = 1 / (1 - a)`,
/// `c` the shorter side over the diagonal.
fn poly3_for(amount: f64, w: f64, h: f64) -> f64 {
    let a = amount.clamp(-0.5, 0.5);
    let c2 = (w.min(h) / w.hypot(h)).powi(2);
    let ratio = 1.0 / (1.0 - a) - 1.0;
    ratio / (ratio + 1.0 / c2)
}

/// What an import did to a sidecar.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Landed {
    /// The meta changed.
    pub meta: bool,
    /// A state was recorded.
    pub edit: bool,
}

/// Lay `imported` into `sidecar`: the meta exactly, and the edit over
/// the original's current one as one state of its history, named for
/// the import ([`history::import_label`]). Nothing is written; the
/// caller saves.
pub fn import_into(sidecar: &mut Sidecar, imported: &Imported) -> Landed {
    let meta = imported.rated.apply(&mut sidecar.meta);
    let edit = imported.has_edit()
        && sidecar.record_as(
            imported.applied(sidecar.current()),
            Some(history::import_label(imported.dialect.name())),
        );
    Landed { meta, edit }
}

/// Whether a sidecar has a history of its own already: a state before
/// the current one on any of its lines. Such a frame was developed
/// here, and an import over it waits to be asked for.
pub fn has_history(sidecar: &Sidecar) -> bool {
    sidecar.lines().any(|line| !line.history.is_empty())
}

#[cfg(test)]
mod tests;
