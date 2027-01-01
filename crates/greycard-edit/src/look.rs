//! The look an edit finishes through: a 3D LUT from the user's look
//! directory, at a strength.
//!
//! A look is the output end of what notes §78 calls the two ends of the
//! pipeline — the camera profile being the input end ([`crate::camera`],
//! which this module is built in the shape of). It goes on after the
//! tone curve and the point curves, in the table's own encoding, and
//! before the output transform.
//!
//! The choice lives in the edit because it changes the picture and a
//! preset should carry it: a film preset is exactly a look with a
//! strength. The engine takes the resolved table, not a name: reading
//! the file is the [`crate::Loader`]'s the caller hands in
//! (greycard-edit-io's stores, which list the directory too), done once
//! per file and kept, so the viewport's finish and the export's are
//! handed the same table.
//!
//! **On the name.** [`crate::Look`] is already the part of an edit a
//! mask can carry — light, curves, mixer, color, grading, tint. This is
//! the other thing the word means, a LUT, and to keep the two apart the
//! type here is [`LookLut`] and the field on [`crate::Edit`] is
//! `look_lut`. The sidecar's key is `look`, which is what the roadmap
//! and the panel call it.

use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;

use greycard_core::lut::{self, Encoding, Kind, Primaries};
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::{DisplayCurve, Loader};

/// The word for no look at all, in the sidecar and on the panel.
pub const NONE: &str = "none";

/// Which look table the picture finishes through.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum LutChoice {
    /// The picture as the pipeline leaves it.
    #[default]
    None,
    /// A table in the look directory, by its path under the directory
    /// without the extension, folders joined by `/` on every system: a
    /// table at the top by its bare file name, as before the directory
    /// was read with its subfolders.
    Named(String),
}

impl LutChoice {
    /// The name as the sidecar writes it.
    pub fn name(&self) -> &str {
        match self {
            LutChoice::None => NONE,
            LutChoice::Named(name) => name,
        }
    }

    /// A name from the panel or a sidecar. Anything empty, or the word
    /// for no look, is [`LutChoice::None`].
    pub fn from_name(name: &str) -> Self {
        let name = name.trim();
        if name.is_empty() || name.eq_ignore_ascii_case(NONE) {
            LutChoice::None
        } else {
            LutChoice::Named(name.to_string())
        }
    }

    pub fn is_none(&self) -> bool {
        matches!(self, LutChoice::None)
    }
}

impl Serialize for LutChoice {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(self.name())
    }
}

impl<'de> Deserialize<'de> for LutChoice {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        Ok(LutChoice::from_name(&String::deserialize(d)?))
    }
}

/// The LOOK section of an edit: a table by name and how much of it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct LookLut {
    /// The section's switch: off, the picture is as if no look were
    /// named, and the table and its strength stay for when it goes on
    /// again. Written only when off, so every edit made before the
    /// switch writes, and keys, as it did.
    #[serde(skip_serializing_if = "is_on")]
    pub enabled: bool,
    pub lut: LutChoice,
    /// 0 for none of the table, 1 for the whole of it.
    pub strength: f32,
}

fn is_on(enabled: &bool) -> bool {
    *enabled
}

impl Default for LookLut {
    fn default() -> Self {
        LookLut {
            enabled: true,
            lut: LutChoice::None,
            // A look chosen is a look wanted; the slider is there to
            // take it back, not to have to be found first.
            strength: 1.0,
        }
    }
}

impl LookLut {
    /// Whether this would change any pixel.
    pub fn is_off(&self) -> bool {
        self.acting().is_none() || self.strength <= 0.0
    }

    /// The table the picture reads, by name: the one chosen while the
    /// section is switched on, at any strength; `None` with no look or
    /// with the section off.
    pub fn acting(&self) -> Option<&str> {
        match &self.lut {
            LutChoice::Named(name) if self.enabled => Some(name),
            _ => None,
        }
    }

    /// Whether this names the look `name`, exactly: `Neon` is not
    /// `Neon Film`, `neon` or `Neon.agx`.
    pub fn names(&self, name: &str) -> bool {
        matches!(&self.lut, LutChoice::Named(n) if n == name)
    }

    /// Name the look `to` where this names `from`; true when it did.
    /// The strength stays.
    pub fn rename(&mut self, from: &str, to: &str) -> bool {
        if !self.names(from) {
            return false;
        }
        self.lut = LutChoice::Named(to.to_string());
        true
    }

    /// The look a picture under `curve` finishes through: the look's
    /// table for that curve. That is its variant for the curve
    /// ([`variant_stem`], `<name>.agx.cube`) when there is one that
    /// declares the curve, else its own file through [`gate`], so a
    /// table fitted under another display curve is no look. This is
    /// what the viewport and the export both resolve, so neither can
    /// apply a table the other skips.
    ///
    /// The table is read and kept by `loader`, with its matrices
    /// solved; one that will not read warns once and comes back
    /// `None`, which is no look. A named table at a strength of zero
    /// still comes back, carrying that strength: `None` means "there
    /// is no table here", which is what tells a consumer it may let go
    /// of one. The section switched off is no look too. Whether the
    /// look does anything is [`lut::Look::is_off`].
    pub fn look_under(&self, loader: &dyn Loader, curve: DisplayCurve) -> Option<lut::Look> {
        let name = self.acting()?;
        loader.look(name, self.strength, curve)
    }
}

/// The file stem a look's table for `curve` is kept under: the look's
/// own name for per channel, which is where every table fitted before
/// the curve was declared already sits and what a sidecar names, and
/// `<name>.<curve>` for another curve (`Canon EOS R6 Mark II
/// Faithful.agx`), beside it. One look name, one table per curve.
pub fn variant_stem(name: &str, curve: DisplayCurve) -> String {
    match curve {
        DisplayCurve::Channels => name.to_string(),
        other => format!("{name}.{}", other.key()),
    }
}

/// The comment line every table the camera match writes carries
/// (`greycard_match::cube::FITTED`, which this crate does not depend
/// on; the editor's tests hold the two to the same text). It is what
/// tells a fitted table from a film preset or anyone else's `.cube`.
pub const FITTED: &str = "fitted from the camera's embedded JPEG by greycard-match";

/// The keys a fitted table declares in its header as `# key: value`
/// lines, read with [`lut::declared`].
pub mod key {
    /// The display curve the frames were developed under, as the
    /// sidecar names it ([`crate::DisplayCurve::key`]).
    pub const DISPLAY_CURVE: &str = "display_curve";
    /// The body the table is for: make and model as the raw names
    /// them. For a borrowed table, the body it was borrowed for.
    pub const MAKE: &str = "make";
    pub const MODEL: &str = "model";
    /// The picture style's group key, "Canon Faithful".
    pub const STYLE: &str = "style";
    /// The body whose frames the table was fitted on, as the panel
    /// names it; another body's for a borrowed table.
    pub const FITTED_ON: &str = "fitted_on";
    /// How many frames the fit used.
    pub const FRAMES: &str = "frames";
    /// Which fit wrote the table (`greycard_match::FIT_VERSION`);
    /// a fitted table without it is fit 1 ([`super::fit_version`]).
    pub const FIT: &str = "fit";
}

/// Which fit of the camera match wrote a table, by its comments: what
/// it declares, or 1 for a fitted table from before tables declared
/// it. None for a table the match did not write, or one whose
/// declaration does not read as a number.
pub fn fit_version(comments: &[String]) -> Option<u32> {
    if !is_fitted(comments) {
        return None;
    }
    match lut::declared(comments, key::FIT) {
        Some(word) => word.trim().parse().ok(),
        None => Some(1),
    }
}

/// The display transform a table may be applied under.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MadeFor {
    /// Any: a table that was not fitted by the camera match and
    /// declares no display curve, which is a film preset or someone
    /// else's `.cube`. It is a preference laid over whatever the
    /// picture is, and stays on under every transform.
    Any,
    /// The display curve the table was fitted under, or declares it
    /// was made for. It corrects that curve's rendering toward the
    /// camera's, so under another it is off.
    Curve(DisplayCurve),
    /// A display curve this build has not got, by the word the table
    /// gives: off under every one this build has.
    Unknown(String),
}

impl MadeFor {
    /// What a table's comments say it was made for: the curve it
    /// declares when it declares one, whoever wrote it; per channel
    /// for a table the match fitted before tables declared it, since
    /// every one of those was fitted under per channel; any for the
    /// rest.
    pub fn read(comments: &[String]) -> Self {
        match lut::declared(comments, key::DISPLAY_CURVE) {
            Some(word) => match DisplayCurve::from_key(word) {
                Some(curve) => MadeFor::Curve(curve),
                None => MadeFor::Unknown(word.to_string()),
            },
            None if is_fitted(comments) => MadeFor::Curve(DisplayCurve::Channels),
            None => MadeFor::Any,
        }
    }

    /// Whether a table made for this applies to a picture under
    /// `curve`.
    pub fn applies(&self, curve: DisplayCurve) -> bool {
        match self {
            MadeFor::Any => true,
            MadeFor::Curve(c) => *c == curve,
            MadeFor::Unknown(_) => false,
        }
    }

    /// The transform's name in a sentence, or none for any.
    pub fn phrase(&self) -> Option<String> {
        match self {
            MadeFor::Any => None,
            MadeFor::Curve(c) => Some(c.phrase().to_string()),
            MadeFor::Unknown(word) => Some(word.clone()),
        }
    }
}

/// Whether a table's comments carry the camera match's line.
pub fn is_fitted(comments: &[String]) -> bool {
    comments.iter().any(|c| c == FITTED)
}

/// A resolved look kept only when its table applies under `curve`:
/// the gate between a fitted table and a picture on another display
/// transform. The one place the decision is made, before either the
/// CPU finish or the shader is handed a table, which is what keeps
/// the two in agreement.
pub fn gate(look: Option<lut::Look>, curve: DisplayCurve) -> Option<lut::Look> {
    look.filter(|l| MadeFor::read(&l.lut.comments).applies(curve))
}

/// Whether a table is laid over a camera profile's own tone curve
/// (`Camera::tone_curve`): a general one is, a preference over whatever
/// the picture is; one fitted under a display curve of ours, or made
/// for one, is not, since it corrects that curve's rendering and the
/// profile's curve has none of its faults. The choice is kept: the
/// table is skipped at the render, and back when the switch goes off.
pub fn over_profile_curve(look: &lut::Look) -> bool {
    MadeFor::read(&look.lut.comments) == MadeFor::Any
}

/// Whether the look named is skipped under a camera profile's own tone
/// curve: the table the render takes for `curve` ([`table_for`], as
/// [`LookLut::look_under`] resolves it) is made for a display curve of
/// ours ([`over_profile_curve`]). The list dims it, as it dims a look
/// with no table for the picture's curve.
pub fn fitted(looks: &[Entry], name: &str, curve: DisplayCurve) -> bool {
    table_for(looks, name, curve).is_some_and(|e| e.made_for() != MadeFor::Any)
}

/// The declarations a fitted table's header carries, in the order they
/// are written: the display curve the run developed under, the body
/// the table is for (make and model as the raw names them), its style,
/// the body whose frames fitted it, how many, and which fit wrote it
/// (`greycard_match::FIT_VERSION`, handed in, since this crate does
/// not depend on the match).
pub fn fitted_declarations(
    curve: DisplayCurve,
    make: &str,
    model: &str,
    style: &str,
    fitted_on: &str,
    frames: usize,
    fit: u32,
) -> Vec<(&'static str, String)> {
    let mut out = vec![(key::DISPLAY_CURVE, curve.key())];
    for (k, v) in [
        (key::MAKE, make),
        (key::MODEL, model),
        (key::STYLE, style),
        (key::FITTED_ON, fitted_on),
    ] {
        if !v.trim().is_empty() {
            out.push((k, v.trim().to_string()));
        }
    }
    out.push((key::FRAMES, frames.to_string()));
    out.push((key::FIT, fit.to_string()));
    out
}

/// Whether a name is a look's name in the directory: folders and a
/// file under it, joined by `/`, each one plain part of a path
/// (`profile_folder::is_name`), and no two dots in a row anywhere.
/// Nothing that could reach out of the directory.
pub fn is_a_name(name: &str) -> bool {
    greycard_core::profile_folder::is_name(name) && !name.contains("..")
}

/// A look's name without its folders.
pub fn file_part(name: &str) -> &str {
    name.rsplit('/').next().unwrap_or(name)
}

/// The folder a look's name puts it in, folders joined by `/`; None
/// for a look at the top of the directory.
pub fn folder_part(name: &str) -> Option<&str> {
    name.rsplit_once('/').map(|(folder, _)| folder)
}

/// The folder of the look directory the camera match writes a new look
/// in, apart from the tables the user put there.
pub const FITTED_FOLDER: &str = "fitted";

/// The name of the look called `file` in the folder of the look `name`:
/// what a rename, which keeps the folder, makes of `name`.
pub fn beside(name: &str, file: &str) -> String {
    match folder_part(name) {
        Some(folder) => format!("{folder}/{file}"),
        None => file.to_string(),
    }
}

/// The longest a look's name may be, in bytes: a file name is at most
/// 255 on every system the editor runs on, and the longest file a look
/// has, with the name a rename's copy is made under before it is put in
/// place, is `<name>.channels.cube.part`.
pub const NAME_BYTES: usize = 255 - ".channels.cube.part".len();

/// Why `name` cannot be a look's name, in the rename sheet's words, or
/// none when it can. The name is a file's on Windows, macOS and Linux
/// alike, since a look folder is copied between them: no character any
/// of them refuses, no name Windows keeps for a device, no ending in a
/// dot. Nothing [`is_a_name`] refuses, and nothing the list would
/// read as something else: the word for no look, or a name ending in a
/// display curve's word (`Neon.agx` would be the AgX table of a look
/// called Neon). `name` is taken as given; the sheet trims it first.
pub fn name_refusal(name: &str) -> Option<String> {
    if name.is_empty() {
        return Some("A look needs a name.".into());
    }
    if name.eq_ignore_ascii_case(NONE) {
        return Some(format!("\"{NONE}\" is the word for no look."));
    }
    if let Some(c) = name.chars().find(|c| c.is_control()) {
        return Some(format!(
            "A look's name cannot hold a control character ({:?}).",
            c
        ));
    }
    if let Some(c) = name.chars().find(|c| is_format(*c)) {
        return Some(format!(
            "A look's name cannot hold an invisible character (U+{:04X}).",
            u32::from(c)
        ));
    }
    if let Some(c) = name
        .chars()
        .find(|c| matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|'))
    {
        let systems = match c {
            '/' => "any system",
            ':' => "Windows or macOS",
            _ => "Windows",
        };
        return Some(format!("A file name cannot hold \"{c}\" on {systems}."));
    }
    if name.starts_with('.') {
        return Some("A name that starts with a dot is a hidden file on macOS and Linux.".into());
    }
    if name.ends_with('.') {
        return Some("A file name cannot end in a dot on Windows.".into());
    }
    if name.contains("..") {
        return Some("A look's name cannot hold two dots in a row.".into());
    }
    if is_device(name) {
        return Some(format!(
            "\"{}\" is a device's name on Windows, not a file's.",
            name.split('.').next().unwrap_or(name).trim_end()
        ));
    }
    if let Some((stem, word)) = name.rsplit_once('.')
        && let Some(curve) = DisplayCurve::ALL
            .into_iter()
            .find(|c| c.key().eq_ignore_ascii_case(word))
    {
        return Some(format!(
            "A name ending in \".{word}\" is read as the {} table of a look called \"{stem}\".",
            curve.phrase()
        ));
    }
    if name.len() > NAME_BYTES {
        return Some("That name is too long for a file name.".into());
    }
    None
}

/// Whether Windows keeps `name` for a device, with any extension after
/// it, so `CON.cube` is no file there either.
pub(crate) fn is_device(name: &str) -> bool {
    let device = name
        .split('.')
        .next()
        .unwrap_or(name)
        .trim_end()
        .to_uppercase();
    let port = device
        .strip_prefix("COM")
        .or_else(|| device.strip_prefix("LPT"))
        .is_some_and(|n| {
            matches!(
                n,
                "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"
            )
        });
    port || matches!(
        device.as_str(),
        "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
    )
}

/// Whether `c` is a format character (Unicode's Cf): zero-width and
/// direction marks and the like, which a name shows nothing of and two
/// names that look alike can differ by.
fn is_format(c: char) -> bool {
    matches!(
        u32::from(c),
        0xAD | 0x600..=0x605
            | 0x61C
            | 0x6DD
            | 0x70F
            | 0x890..=0x891
            | 0x8E2
            | 0x180E
            | 0x200B..=0x200F
            | 0x202A..=0x202E
            | 0x2060..=0x2064
            | 0x2066..=0x206F
            | 0xFEFF
            | 0xFFF9..=0xFFFB
            | 0x110BD
            | 0x110CD
            | 0x13430..=0x1343F
            | 0x1BCA0..=0x1BCA3
            | 0x1D173..=0x1D17A
            | 0xE0001
            | 0xE0020..=0xE007F
    )
}

/// A table in the directory, as the panel lists it.
#[derive(Debug, Clone, PartialEq)]
pub struct Entry {
    /// The look's name: what the edit stores. The file name without
    /// its extension, less the curve for a variant.
    pub name: String,
    /// The display curve this file is the look's table for, when it is
    /// a variant (`<name>.agx.cube` declaring AgX); None for the look's
    /// own file.
    pub variant: Option<DisplayCurve>,
    pub path: PathBuf,
    /// The table's own name, when it carries one.
    pub title: Option<String>,
    /// Nodes an axis.
    pub size: usize,
    pub kind: Kind,
    pub encoding: Encoding,
    pub primaries: Primaries,
    /// The comment lines above the table, which say whether the
    /// camera match fitted it and under what, and for which body.
    pub comments: Vec<String>,
    pub place: Place,
}

/// Whose a listed table's file is, as the walk that listed it found:
/// what Delete and Rename may act on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Place {
    /// A file in the look directory, or in a folder of its own.
    #[default]
    Own,
    /// The file is a link.
    Link,
    /// A link is on the way to its folder, so the folder is another
    /// place's.
    Elsewhere,
}

impl Entry {
    /// What the panel shows: the table's own name when it has one and
    /// it is not simply the file's name again. A fitted look's title
    /// that only says what its name already does, the body it was
    /// fitted on being the one it is named or declared for, is the name.
    /// So is the title the match gave a table it marked fitted under
    /// another name: the look was renamed since, and the title, which
    /// the rename leaves in the file, names what it no longer is (the
    /// picker's [`Self::fitted_note`] still says a borrowed one's body).
    pub fn label(&self) -> &str {
        let file = self.file_name();
        match &self.title {
            Some(title) if !title.is_empty() && title != file => match parse_fitted(title) {
                Some((camera, frames))
                    if (file.starts_with(camera)
                        || self.declared_body().as_deref() == Some(camera))
                        && *title == fitted_title(file, camera, frames) =>
                {
                    file
                }
                Some((camera, frames))
                    if self.is_fitted()
                        && title
                            .strip_suffix(&fitted_title("", camera, frames))
                            .is_some_and(|was| was != file) =>
                {
                    file
                }
                _ => title,
            },
            _ => file,
        }
    }

    /// The look's name without its folders: the file's name less its
    /// extension (and its curve, for a variant).
    pub fn file_name(&self) -> &str {
        file_part(&self.name)
    }

    /// The body a fitted look was fitted on: what its header
    /// declares, or for a table from before the header said, what its
    /// title says.
    pub fn fitted_on(&self) -> Option<&str> {
        if is_fitted(&self.comments)
            && let Some(on) = lut::declared(&self.comments, key::FITTED_ON)
        {
            return Some(on);
        }
        self.title.as_deref().and_then(fitted_on)
    }

    /// What display transform the table may be applied under.
    pub fn made_for(&self) -> MadeFor {
        MadeFor::read(&self.comments)
    }

    /// Whether the camera match fitted this table.
    pub fn is_fitted(&self) -> bool {
        is_fitted(&self.comments)
    }

    /// Which fit of the camera match wrote this table: [`fit_version`].
    pub fn fit_version(&self) -> Option<u32> {
        fit_version(&self.comments)
    }

    /// The body a fitted table declares it is for, as the panel names
    /// a camera (`greycard_core::raw::camera_name`). None for a table
    /// the match did not fit or one from before the header said.
    pub fn declared_body(&self) -> Option<String> {
        if !self.is_fitted() {
            return None;
        }
        let make = lut::declared(&self.comments, key::MAKE).unwrap_or_default();
        let model = lut::declared(&self.comments, key::MODEL).unwrap_or_default();
        (!(make.is_empty() && model.is_empty()))
            .then(|| greycard_core::raw::camera_name(make, model))
    }

    /// The body a fitted table is for: what it declares, or for a table
    /// from before the header said, read from its name and title.
    ///
    /// An old title names the body the table was fitted on, which for
    /// a borrowed table is the donor's ("Canon EOS R7 Faithful (fitted
    /// on Canon EOS R6 Mark II, 39 frames)"), so that body is taken
    /// only when the look's name starts with it. Otherwise the longest
    /// of the `known` bodies the name starts with, and failing that
    /// none: the list puts such a table with the general looks rather
    /// than under a guessed body.
    pub fn body(&self, known: &[String]) -> Option<String> {
        if !self.is_fitted() {
            return None;
        }
        if let Some(body) = self.declared_body() {
            return Some(body);
        }
        // The name is the body, or the body and then a word that is not
        // more of a model's name: "Canon EOS R6 Mark III Faithful" does
        // not start with the body "Canon EOS R6".
        let starts = |body: &str| {
            let (n, b) = (self.file_name().to_lowercase(), body.trim().to_lowercase());
            if b.is_empty() {
                return false;
            }
            n == b
                || n.strip_prefix(&format!("{b} "))
                    .is_some_and(|rest| rest.split_whitespace().next() != Some("mark"))
        };
        if let Some(on) = self.title.as_deref().and_then(fitted_on)
            && starts(on)
        {
            return Some(on.to_string());
        }
        known
            .iter()
            .filter(|k| starts(k))
            .max_by_key(|k| k.len())
            .cloned()
    }

    /// The picker's line for this look on a frame from `camera`
    /// (make and model as the panel names them): "fitted on" the body
    /// when the look was fitted on another, and nothing when it was
    /// fitted on this one, names no body, or its row already says the
    /// body (a borrowed look's label is its whole title). The look
    /// applies either way; this only says so.
    pub fn fitted_note(&self, camera: &str) -> Option<String> {
        let on = self.fitted_on()?;
        if on.eq_ignore_ascii_case(camera.trim()) || self.label() != self.file_name() {
            return None;
        }
        Some(format!("fitted on {on}"))
    }
}

/// How a fitted look's title ends: the body it was fitted on.
const FITTED_ON: &str = " (fitted on ";

/// The title the camera match gives a look it wrote: its name, the
/// body the table was fitted on, which is not the named body's own
/// when the look was borrowed, and how many frames the fit used.
pub fn fitted_title(name: &str, camera: &str, frames: Option<usize>) -> String {
    match frames {
        Some(n) => format!("{name}{FITTED_ON}{camera}, {n} frames)"),
        None => format!("{name}{FITTED_ON}{camera})"),
    }
}

/// The body a title from [`fitted_title`] names, and the frames it
/// says the fit used.
pub fn parse_fitted(title: &str) -> Option<(&str, Option<usize>)> {
    let at = title.rfind(FITTED_ON)?;
    let inner = title[at + FITTED_ON.len()..].strip_suffix(')')?;
    let (camera, frames) = match inner.rsplit_once(", ") {
        Some((camera, count)) => match count
            .strip_suffix(" frames")
            .or_else(|| count.strip_suffix(" frame"))
            .and_then(|n| n.parse::<usize>().ok())
        {
            Some(n) => (camera, Some(n)),
            None => (inner, None),
        },
        None => (inner, None),
    };
    (!camera.is_empty()).then_some((camera, frames))
}

/// The body a title from [`fitted_title`] names.
pub fn fitted_on(title: &str) -> Option<&str> {
    parse_fitted(title).map(|(camera, _)| camera)
}

impl Entry {
    /// The line under the list when this one is chosen: what it is and
    /// what it was made for, since neither is on the row.
    pub fn described(&self) -> String {
        let mut out = format!("{}, {} nodes", self.kind.name(), self.size);
        if self.encoding != Encoding::default() || self.primaries != Primaries::default() {
            out.push_str(&format!(
                ", {} in {}",
                self.encoding.name(),
                self.primaries.name()
            ));
        }
        out
    }
}

/// A file in the directory as the list holds it: a variant of a look
/// when its stem ends in a curve's word and its header declares that
/// curve (what [`LookLut::look_under`] asks of one too), else a look
/// of its own under its whole stem, so a film preset that happens to
/// be called `Neon.agx` is not taken for anything.
pub fn entry_of(stem: &str, path: PathBuf, info: lut::Info) -> Entry {
    let made = MadeFor::read(&info.comments);
    let variant = stem.rsplit_once('.').and_then(|(name, word)| {
        DisplayCurve::ALL
            .into_iter()
            .find(|c| c.key() == word && made == MadeFor::Curve(*c) && !file_part(name).is_empty())
            .map(|c| (name.to_string(), c))
    });
    let (name, variant) = match variant {
        Some((name, c)) => (name, Some(c)),
        None => (stem.to_string(), None),
    };
    Entry {
        name,
        variant,
        path,
        title: info.title,
        size: info.size,
        kind: info.kind,
        encoding: info.encoding,
        primaries: info.primaries,
        comments: info.comments,
        place: Place::Own,
    }
}

/// The files of the look named, its own file first.
pub fn tables_of<'a>(looks: &'a [Entry], name: &str) -> Vec<&'a Entry> {
    let mut out: Vec<&Entry> = looks.iter().filter(|e| e.name == name).collect();
    out.sort_by_key(|e| e.variant.is_some());
    out
}

/// The file a picture under `curve` takes the look named from, as
/// [`LookLut::look_under`] resolves it: the variant for the curve, else
/// the look's own file when it applies under the curve.
pub fn table_for<'a>(looks: &'a [Entry], name: &str, curve: DisplayCurve) -> Option<&'a Entry> {
    table_among(&tables_of(looks, name), curve)
}

/// [`table_for`] among the look's own tables.
fn table_among<'a>(tables: &[&'a Entry], curve: DisplayCurve) -> Option<&'a Entry> {
    tables
        .iter()
        .find(|e| e.variant == Some(curve))
        .or_else(|| {
            tables
                .iter()
                .find(|e| e.variant.is_none() && e.made_for().applies(curve))
        })
        .copied()
}

/// The display curves the look named has a table for, when it is a
/// look made per curve; empty for one that applies under any.
pub fn curves_of(looks: &[Entry], name: &str) -> Vec<DisplayCurve> {
    curves_among(&tables_of(looks, name))
}

/// [`curves_of`] of the look whose own tables these are.
fn curves_among(tables: &[&Entry]) -> Vec<DisplayCurve> {
    if tables.iter().all(|e| e.made_for() == MadeFor::Any) {
        return Vec::new();
    }
    DisplayCurve::ALL
        .into_iter()
        .filter(|c| table_among(tables, *c).is_some())
        .collect()
}

/// One row of the grouped look list.
#[derive(Debug, Clone, PartialEq)]
pub enum Row {
    /// A group's heading: a body, the general looks, or a folder of the
    /// look directory.
    Heading {
        /// The group's key, which a click opens or folds.
        key: String,
        label: String,
        /// The looks under it, those in its folders included.
        count: usize,
        folded: bool,
        /// The open frame's own body.
        own: bool,
        /// The group holds the chosen look and is open whatever it was
        /// set to, so a click on it would change nothing shown.
        locked: bool,
        /// How many headings it is under.
        depth: usize,
    },
    /// A look, or None, or the chosen one the directory has not got.
    Look {
        /// What the edit stores.
        name: String,
        label: String,
        /// The curves the look has a table for, "per channel · AgX";
        /// empty for one that applies under any.
        curves: String,
        /// The look has no table for the picture's curve and is off.
        off: bool,
        /// How many headings it is under: 0 at the top of the list.
        depth: usize,
    },
}

/// The key of the general looks' group: no body's name can be it,
/// since a body's key is its name and this is not a camera.
pub const GENERAL: &str = "";

/// The key of a folder's group: its path under the look directory
/// after a `/`, which no body's name (the other groups' keys) starts
/// with.
pub fn folder_key(folder: &str) -> String {
    format!("/{folder}")
}

/// What the grouped list is drawn for.
#[derive(Debug, Clone, Copy)]
pub struct Listing<'a> {
    /// The look the edit names.
    pub chosen: &'a str,
    /// The open frame's body as the panel names it; empty with none.
    pub camera: &'a str,
    /// The picture's display curve.
    pub curve: DisplayCurve,
    /// The groups the user has opened (true) or folded (false), by
    /// key; a group not in it is at its default.
    pub open: &'a BTreeMap<String, bool>,
}

/// The bodies the list can name an old table's body from: the open
/// frame's, and every body a table declares or its name and title
/// agree on.
pub fn known_bodies(looks: &[Entry], camera: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut add = |b: String| {
        if !b.trim().is_empty() && !out.iter().any(|o| o.eq_ignore_ascii_case(&b)) {
            out.push(b);
        }
    };
    add(camera.trim().to_string());
    for e in looks {
        if let Some(b) = e.body(&[]) {
            add(b);
        }
    }
    out
}

/// The general looks as the folders of the look directory hold them:
/// the looks at this level, and each folder under it by its name.
#[derive(Default)]
struct Tree<'a> {
    looks: Vec<&'a str>,
    /// By the folder's name, case aside, then as written: two folders
    /// whose names differ only in case stay two, side by side.
    folders: BTreeMap<(String, &'a str), Tree<'a>>,
}

impl<'a> Tree<'a> {
    fn of(names: &[&'a str]) -> Self {
        let mut root = Tree::default();
        for name in names {
            let mut node = &mut root;
            let mut rest: &'a str = name;
            while let Some((folder, tail)) = rest.split_once('/') {
                node = node
                    .folders
                    .entry((folder.to_lowercase(), folder))
                    .or_default();
                rest = tail;
            }
            node.looks.push(name);
        }
        root
    }

    fn count(&self) -> usize {
        self.looks.len() + self.folders.values().map(Tree::count).sum::<usize>()
    }

    fn holds(&self, name: &str) -> bool {
        self.looks.contains(&name) || self.folders.values().any(|t| t.holds(name))
    }

    /// The rows of this level at `depth`: each folder's heading, folded
    /// unless the user opened it or it holds the chosen look, with its
    /// rows under it when open; then the looks of this level.
    fn rows(
        &self,
        under: &str,
        depth: usize,
        at: &Listing,
        look_row: &dyn Fn(&str, usize) -> Row,
        out: &mut Vec<Row>,
    ) {
        for ((_, folder), tree) in &self.folders {
            let path = match under {
                "" => (*folder).to_string(),
                under => format!("{under}/{folder}"),
            };
            let key = folder_key(&path);
            let locked = tree.holds(at.chosen);
            let folded = at.open.get(&key).is_none_or(|open| !open) && !locked;
            out.push(Row::Heading {
                key,
                label: (*folder).to_string(),
                count: tree.count(),
                folded,
                own: false,
                locked,
                depth,
            });
            if !folded {
                tree.rows(&path, depth + 1, at, look_row, out);
            }
        }
        out.extend(self.looks.iter().map(|n| look_row(n, depth)));
    }
}

/// The look list grouped by body, one row a look whatever tables it
/// has: None first; then the open frame's own body, marked and open;
/// then every other body by name, folded with its count; then the
/// general looks (film presets, anyone's `.cube`, a fitted table whose
/// body cannot be read), open; then the chosen look when the directory
/// has not got it.
///
/// The general looks are laid out as the look directory's folders hold
/// them: each folder a heading, folded until the user opens it, over
/// its own folders and looks, at any depth; the looks at the top of
/// the directory after the folders.
///
/// A group the user opened or folded stays so ([`Listing::open`]),
/// whichever frame is open; a group holding the chosen look is open
/// whatever it was, so the list shows what the edit says, as it always
/// has. A look with no table for the picture's curve is listed, off,
/// with the curves it has, not hidden: the list is where the user
/// finds a look to refit.
///
/// With no fitted table to group, there is no General heading: the
/// list is the directory's folders and looks, as it was before any
/// look was fitted.
pub fn grouped(looks: &[Entry], at: Listing) -> Vec<Row> {
    let curve = at.curve;
    let known = known_bodies(looks, at.camera);
    // Each look's tables, its own file first, once: the list asks for
    // them by name for every look, and a directory of some thousands
    // would otherwise be read through for each.
    let mut names: Vec<&str> = Vec::new();
    let mut tables: HashMap<&str, Vec<&Entry>> = HashMap::new();
    for e in looks {
        tables
            .entry(e.name.as_str())
            .or_insert_with(|| {
                names.push(&e.name);
                Vec::new()
            })
            .push(e);
    }
    for list in tables.values_mut() {
        list.sort_by_key(|e| e.variant.is_some());
    }
    let look_row = |name: &str, depth: usize| {
        let of = tables.get(name).map_or(&[][..], Vec::as_slice);
        Row::Look {
            name: name.to_string(),
            label: of.first().map_or(name, |e| e.label()).to_string(),
            curves: curves_among(of)
                .iter()
                .map(|c| c.phrase())
                .collect::<Vec<_>>()
                .join(" · "),
            off: table_among(of, curve).is_none(),
            depth,
        }
    };
    let mut rows = vec![Row::Look {
        name: NONE.to_string(),
        label: "None".to_string(),
        curves: String::new(),
        off: false,
        depth: 0,
    }];
    // The looks by name, in the directory's order; then by body, case
    // aside, the body read from whichever of a look's tables says it,
    // its own file first; the general looks apart.
    let mut bodies: BTreeMap<String, (String, Vec<&str>)> = BTreeMap::new();
    let mut general: Vec<&str> = Vec::new();
    for name in names {
        let of = &tables[name];
        let body = of
            .iter()
            .find_map(|e| e.declared_body())
            .or_else(|| of.iter().find_map(|e| e.body(&known)));
        match body {
            Some(body) => bodies
                .entry(body.to_lowercase())
                .or_insert_with(|| (body.clone(), Vec::new()))
                .1
                .push(name),
            None => general.push(name),
        }
    }
    let tree = Tree::of(&general);
    if bodies.is_empty() {
        tree.rows("", 0, &at, &look_row, &mut rows);
    } else {
        let own_key = at.camera.trim().to_lowercase();
        let mut order: Vec<(String, Vec<&str>, bool)> = Vec::new();
        if let Some((label, members)) = bodies.remove(&own_key).filter(|_| !own_key.is_empty()) {
            order.push((label, members, true));
        }
        order.extend(bodies.into_values().map(|(l, m)| (l, m, false)));
        let heading = |key: String,
                       label: String,
                       count: usize,
                       own: bool,
                       locked: bool,
                       folded_by_default: bool| {
            let set = at.open.get(&key).map(|open| !open);
            let folded = set.unwrap_or(folded_by_default) && !locked;
            let row = Row::Heading {
                key,
                label,
                count,
                folded,
                own,
                locked,
                depth: 0,
            };
            (row, folded)
        };
        for (label, members, own) in order {
            let locked = members.contains(&at.chosen);
            let (row, folded) = heading(label.clone(), label, members.len(), own, locked, !own);
            rows.push(row);
            if !folded {
                rows.extend(members.into_iter().map(|n| look_row(n, 1)));
            }
        }
        if !general.is_empty() {
            let locked = general.contains(&at.chosen);
            let label = "General".to_string();
            let (row, folded) = heading(
                GENERAL.to_string(),
                label,
                general.len(),
                false,
                locked,
                false,
            );
            rows.push(row);
            if !folded {
                tree.rows("", 1, &at, &look_row, &mut rows);
            }
        }
    }
    if at.chosen != NONE && !looks.iter().any(|e| e.name == at.chosen) {
        rows.push(Row::Look {
            name: at.chosen.to_string(),
            label: format!("{} (missing)", at.chosen),
            curves: String::new(),
            off: false,
            depth: 0,
        });
    }
    rows
}

/// What the Look section says when the chosen look has no table for
/// the picture's curve, and whether a refit is the answer (a look the
/// camera match fitted). None when it has one, or no look is chosen
/// or listed.
pub fn mismatch(looks: &[Entry], chosen: &str, curve: DisplayCurve) -> Option<(String, bool)> {
    let tables = tables_of(looks, chosen);
    if tables.is_empty() || table_for(looks, chosen, curve).is_some() {
        return None;
    }
    let has: Vec<String> =
        tables
            .iter()
            .filter_map(|e| e.made_for().phrase())
            .fold(Vec::new(), |mut v, p| {
                if !v.contains(&p) {
                    v.push(p);
                }
                v
            });
    let has = has.join(" and ");
    let fitted = tables.iter().any(|e| e.is_fitted());
    let text = if fitted {
        format!(
            "No table fitted under {} for this look yet, so it is off for this picture; it \
             has one fitted under {has}.",
            curve.phrase()
        )
    } else {
        format!(
            "Made for {has}, so it is off for this picture under {}.",
            curve.phrase()
        )
    };
    Some((text, fitted))
}

/// That the chosen look's table for `curve` was written by an earlier
/// fit of the camera match than `current`, when it was: the line the
/// Look section shows over its Refit button. Nothing for a table the
/// match did not write, which no refit would touch, or for a look with
/// no table for the curve, which [`mismatch`] speaks for.
pub fn stale(looks: &[Entry], chosen: &str, curve: DisplayCurve, current: u32) -> Option<String> {
    let fit = table_for(looks, chosen, curve)?.fit_version()?;
    (fit < current).then(|| {
        "Fitted by an earlier version of the camera match, which can turn a picture's color \
         noise into blotches of lightness. Refit it to bring it up to date."
            .to_string()
    })
}

/// What is wrong with the chosen look, if anything: that the
/// directory has not got it. A look that will not read says so in the
/// log and the picture goes out without it.
pub fn warning(looks: &[Entry], chosen: &str) -> String {
    if chosen == NONE {
        return String::new();
    }
    if looks.iter().any(|e| e.name == chosen) {
        return String::new();
    }
    format!("{chosen} is not in the look directory; the picture goes out without it.")
}

#[cfg(test)]
mod tests;
