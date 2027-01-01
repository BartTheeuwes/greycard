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
mod tests {
    use super::*;
    use greycard_core::lut::{Encoding, Kind, Primaries};

    fn entry(name: &str, title: Option<&str>) -> Entry {
        Entry {
            name: name.into(),
            variant: None,
            path: std::path::PathBuf::new(),
            title: title.map(str::to_string),
            size: 33,
            kind: Kind::Cube3d,
            encoding: Encoding::default(),
            primaries: Primaries::default(),
            comments: Vec::new(),
            place: Place::Own,
        }
    }

    /// Under a camera profile's own curve only a general table is laid
    /// on: one fitted, or made for a curve of ours, is skipped, and its
    /// look is the list's to dim.
    #[test]
    fn only_a_general_table_goes_over_a_profiles_curve() {
        let cube = |comment: &str| {
            let text = format!("{comment}LUT_3D_SIZE 2\n{}", "0 0 0\n".repeat(8));
            let lut = lut::Lut3d::from_cube(&text).unwrap();
            lut::Look::new(std::sync::Arc::new(lut), 1.0).unwrap()
        };
        assert!(over_profile_curve(&cube("")));
        assert!(over_profile_curve(&cube("# a film emulation\n")));
        assert!(!over_profile_curve(&cube("# display_curve: agx\n")));
        assert!(!over_profile_curve(&cube("# display_curve: channels\n")));
        assert!(!over_profile_curve(&cube("# display_curve: filmic\n")));
        let mut fitted_one = entry("R6 Faithful", None);
        fitted_one.comments = vec!["display_curve: agx".into()];
        let looks = vec![fitted_one, entry("Slide", None)];
        let agx = DisplayCurve::Agx;
        assert!(super::fitted(&looks, "R6 Faithful", agx));
        assert!(!super::fitted(&looks, "Slide", agx));
        assert!(!super::fitted(&looks, "none", agx));
    }

    /// The list dims a look under a profile's curve by the one table the
    /// render takes for the edit's curve, not by any of its tables: a
    /// look whose own file is general and whose AgX variant is fitted
    /// goes over the profile's curve under per channel and not under
    /// AgX.
    #[test]
    fn the_table_for_the_curve_decides_the_dimming() {
        let general = entry("Kodak", None);
        let mut agx = entry("Kodak", None);
        agx.variant = Some(DisplayCurve::Agx);
        agx.comments = vec!["display_curve: agx".into()];
        let looks = vec![general, agx];
        assert!(!super::fitted(&looks, "Kodak", DisplayCurve::Channels));
        assert!(super::fitted(&looks, "Kodak", DisplayCurve::Agx));
    }

    /// The grouped list with no fitted table to group: the names and
    /// labels of its rows, which are all looks.
    fn rows(looks: &[Entry], chosen: &str) -> Vec<(String, String)> {
        let open = BTreeMap::new();
        plain(grouped(
            looks,
            Listing {
                chosen,
                camera: "Canon EOS R6m2",
                curve: DisplayCurve::Channels,
                open: &open,
            },
        ))
    }

    fn plain(rows: Vec<Row>) -> Vec<(String, String)> {
        rows.into_iter()
            .map(|r| match r {
                Row::Look { name, label, .. } => (name, label),
                Row::Heading { .. } => panic!("a heading with nothing fitted"),
            })
            .collect()
    }

    fn lines(text: &[&str]) -> Vec<String> {
        text.iter().map(|s| s.to_string()).collect()
    }

    /// A table the match fitted, as its header now reads: the look's
    /// own file under per channel, its variant under another curve.
    fn fitted(name: &str, curve: DisplayCurve, make: &str, model: &str) -> Entry {
        let camera = greycard_core::raw::camera_name(make, model);
        let mut e = entry(name, Some(&fitted_title(name, &camera, Some(40))));
        e.comments = std::iter::once(FITTED.to_string())
            .chain(
                fitted_declarations(curve, make, model, "Canon Faithful", &camera, 40, 2)
                    .into_iter()
                    .map(|(k, v)| format!("{k}: {v}")),
            )
            .collect();
        e.variant = (curve != DisplayCurve::Channels).then_some(curve);
        e
    }

    /// A table the match fitted before the header said anything but
    /// that the match wrote it.
    fn fitted_before(name: &str, camera: &str) -> Entry {
        let mut e = entry(name, Some(&fitted_title(name, camera, Some(40))));
        e.comments = lines(&["encoding: srgb", "primaries: srgb", FITTED]);
        e
    }

    /// Which fit wrote a table: what it declares; 1 for a fitted
    /// table from before the key; nothing for anyone else's table, or
    /// a declaration that is not a number.
    #[test]
    fn a_table_says_which_fit_wrote_it() {
        let now = fitted(
            "Canon EOS R6m2 Faithful",
            DisplayCurve::Agx,
            "Canon",
            "EOS R6m2",
        );
        assert_eq!(now.fit_version(), Some(2));
        assert_eq!(
            fitted_before("Canon EOS R6m2 Faithful", "Canon EOS R6m2").fit_version(),
            Some(1)
        );
        let mut film = entry("Portra", None);
        film.comments = lines(&["encoding: srgb", "fit: 2"]);
        assert_eq!(film.fit_version(), None);
        let mut odd = fitted_before("Canon EOS R6m2 Faithful", "Canon EOS R6m2");
        odd.comments.push("fit: two".into());
        assert_eq!(odd.fit_version(), None);
    }

    /// A custom-named look fitted on its own declared body shows its
    /// own name, while a borrowed look still names the donor body.
    #[test]
    fn a_custom_named_fitted_look_shows_its_own_name() {
        let mut own = fitted(
            "fitted/Reggie's Portra",
            DisplayCurve::Channels,
            "Fujifilm",
            "X-H2",
        );
        // `write_look` puts `file_part(name)` in `TITLE`, not the folder.
        own.title = Some(fitted_title("Reggie's Portra", "Fujifilm X-H2", Some(40)));
        assert_eq!(own.label(), "Reggie's Portra");

        let mut borrowed = entry(
            "fitted/Reggie's Portra",
            Some(&fitted_title(
                "Reggie's Portra",
                "Fujifilm X-Pro2",
                Some(40),
            )),
        );
        borrowed.comments = std::iter::once(FITTED.to_string())
            .chain(
                fitted_declarations(
                    DisplayCurve::Channels,
                    "Fujifilm",
                    "X-Pro1",
                    "Astia",
                    "Fujifilm X-Pro2",
                    40,
                    2,
                )
                .into_iter()
                .map(|(k, v)| format!("{k}: {v}")),
            )
            .collect();
        assert_eq!(
            borrowed.label(),
            "Reggie's Portra (fitted on Fujifilm X-Pro2, 40 frames)"
        );
    }

    /// A fitted look renamed since its fit shows its new name, not the
    /// title the match wrote under the old one, whether fitted on its
    /// own body or borrowed (whose body the picker's note then says);
    /// a look never renamed reads as before, and a title the match did
    /// not mark as its own is shown whatever it says.
    #[test]
    fn a_renamed_fitted_look_shows_its_new_name() {
        let r6 = |name: &str| fitted(name, DisplayCurve::Channels, "Canon", "EOS R6m2");
        let mut renamed = r6("Canon EOS R6m2 Faithful");
        renamed.name = "fitted/My Faithful".into();
        assert_eq!(renamed.label(), "My Faithful");
        let mut agx = fitted(
            "Canon EOS R6m2 Faithful",
            DisplayCurve::Agx,
            "Canon",
            "EOS R6m2",
        );
        agx.name = "My Faithful".into();
        assert_eq!(agx.label(), "My Faithful");
        // Never renamed: the name, as before.
        assert_eq!(
            r6("Canon EOS R6m2 Faithful").label(),
            "Canon EOS R6m2 Faithful"
        );

        // Borrowed: the whole title until renamed, then the name.
        let mut borrowed = fitted(
            "Canon EOS R5m2 Faithful",
            DisplayCurve::Channels,
            "Canon",
            "EOS R5m2",
        );
        borrowed.title = Some(fitted_title(
            "Canon EOS R5m2 Faithful",
            "Canon EOS R6m2",
            Some(40),
        ));
        borrowed.comments = std::iter::once(FITTED.to_string())
            .chain(
                fitted_declarations(
                    DisplayCurve::Channels,
                    "Canon",
                    "EOS R5m2",
                    "Canon Faithful",
                    "Canon EOS R6m2",
                    40,
                    2,
                )
                .into_iter()
                .map(|(k, v)| format!("{k}: {v}")),
            )
            .collect();
        assert_eq!(
            borrowed.label(),
            "Canon EOS R5m2 Faithful (fitted on Canon EOS R6m2, 40 frames)"
        );
        borrowed.name = "R5 Faithful".into();
        assert_eq!(borrowed.label(), "R5 Faithful");
        assert_eq!(
            borrowed.fitted_note("Canon EOS R5m2").as_deref(),
            Some("fitted on Canon EOS R6m2")
        );

        // A title of the same shape in a table the match did not mark,
        // and any other title, are the table's own.
        let theirs = "Portra 400 (fitted on Canon EOS R6m2, 40 frames)";
        assert_eq!(entry("Portra", Some(theirs)).label(), theirs);
        let mut titled = r6("Canon EOS R6m2 Faithful");
        titled.title = Some("Kodak Portra".into());
        titled.name = "My Faithful".into();
        assert_eq!(titled.label(), "Kodak Portra");
    }

    /// The Look section's line over Refit: for the chosen look's table
    /// under the picture's curve, when an earlier fit wrote it; never
    /// for a table of the current fit or a later one, another curve's
    /// table, or a table the match did not write.
    #[test]
    fn an_earlier_fits_table_is_called_stale_under_its_own_curve() {
        let name = "Canon EOS R6m2 Faithful";
        let agx = DisplayCurve::Agx;
        let old = fitted_before(name, "Canon EOS R6m2");
        let new = fitted(name, agx, "Canon", "EOS R6m2");
        let looks = vec![old.clone(), new.clone()];
        // The per-channel table is the old one, the AgX one the new.
        assert!(stale(&looks, name, DisplayCurve::Channels, 2).is_some());
        assert_eq!(stale(&looks, name, agx, 2), None);
        // A later build's tables are not stale to this one.
        assert_eq!(stale(&looks, name, agx, 1), None);
        // No table for the curve: the mismatch line speaks.
        assert_eq!(stale(&[new], name, DisplayCurve::Channels, 2), None);
        let mut film = entry("Portra", None);
        film.comments = lines(&["encoding: srgb"]);
        assert_eq!(stale(&[film], "Portra", DisplayCurve::Channels, 2), None);
    }

    /// The listing's reading of a file: a stem ending in a curve's
    /// word is that look's variant only when its header declares the
    /// curve, so a film preset called `Neon.agx` is a look of its own.
    #[test]
    fn a_variant_is_told_by_its_stem_and_its_header_together() {
        let info = |comments: &[&str]| lut::Info {
            title: None,
            size: 33,
            encoding: Encoding::default(),
            primaries: Primaries::default(),
            kind: Kind::Cube3d,
            comments: lines(comments),
        };
        let agx = entry_of(
            "R6 Faithful.agx",
            PathBuf::new(),
            info(&[FITTED, "display_curve: agx"]),
        );
        assert_eq!(
            (agx.name.as_str(), agx.variant),
            ("R6 Faithful", Some(DisplayCurve::Agx))
        );
        let neon = entry_of("Neon.agx", PathBuf::new(), info(&["made by hand"]));
        assert_eq!((neon.name.as_str(), neon.variant), ("Neon.agx", None));
        let wrong = entry_of(
            "R6 Faithful.agx",
            PathBuf::new(),
            info(&[FITTED, "display_curve: channels"]),
        );
        assert_eq!(wrong.variant, None);
        let own = entry_of("R6 Faithful", PathBuf::new(), info(&[FITTED]));
        assert_eq!((own.name.as_str(), own.variant), ("R6 Faithful", None));
        assert_eq!(
            variant_stem("R6 Faithful", DisplayCurve::Channels),
            "R6 Faithful"
        );
        assert_eq!(
            variant_stem("R6 Faithful", DisplayCurve::Agx),
            "R6 Faithful.agx"
        );
    }

    /// What a table may be applied under: the curve a fitted one
    /// declares; per channel for one fitted before tables declared it,
    /// which is what every one of those was fitted under; any for a
    /// film preset or someone's `.cube`; the curve declared for a
    /// table anyone declares one on, in any of the words the editor
    /// shows; none for a curve this build has not got.
    #[test]
    fn a_table_is_made_for_the_curve_it_was_fitted_under() {
        use DisplayCurve::*;
        let agx = fitted("R6 Faithful", Agx, "Canon", "Canon EOS R6m2");
        assert_eq!(agx.made_for(), MadeFor::Curve(Agx));
        let old = fitted_before("R6 Faithful", "Canon EOS R6m2");
        assert_eq!(old.made_for(), MadeFor::Curve(Channels));
        let preset = entry("Slide Warm", Some("Slide Warm"));
        assert_eq!(preset.made_for(), MadeFor::Any);
        // A title in the match's shape does not make a table fitted:
        // the match's line does.
        let lookalike = entry("x", Some(&fitted_title("x", "Canon EOS R6m2", None)));
        assert_eq!(lookalike.made_for(), MadeFor::Any);
        let mut declared = entry("graded", None);
        for word in ["agx", "AgX", " AGX "] {
            declared.comments = lines(&[&format!("display_curve: {word}")]);
            assert_eq!(declared.made_for(), MadeFor::Curve(Agx), "{word}");
        }
        for word in ["channels", "per channel", "Per channel", "norm"] {
            declared.comments = lines(&[&format!("display_curve: {word}")]);
            assert_eq!(declared.made_for(), MadeFor::Curve(Channels), "{word}");
        }
        let mut future = entry("future", None);
        future.comments = lines(&[FITTED, "display_curve: aces2"]);
        assert_eq!(future.made_for(), MadeFor::Unknown("aces2".into()));
        for c in DisplayCurve::ALL {
            assert!(MadeFor::Any.applies(c));
            assert!(!future.made_for().applies(c));
            assert_eq!(agx.made_for().applies(c), c == Agx);
            assert_eq!(old.made_for().applies(c), c == Channels);
        }
    }

    /// The gate keeps a look whose table applies under the picture's
    /// curve and drops one that does not, and leaves a general table
    /// on under both.
    #[test]
    fn the_gate_drops_a_table_fitted_under_another_curve() {
        use DisplayCurve::*;
        let look = |comments: &[&str]| {
            let mut t = lut::Lut3d::identity(2);
            t.comments = lines(comments);
            Some(lut::Look::new(std::sync::Arc::new(t), 1.0).unwrap())
        };
        let under_agx = [FITTED, "display_curve: agx"];
        assert!(gate(look(&under_agx), Agx).is_some());
        assert!(gate(look(&under_agx), Channels).is_none());
        assert!(gate(look(&[FITTED]), Channels).is_some());
        assert!(gate(look(&[FITTED]), Agx).is_none());
        assert!(gate(look(&["Created by a grading application"]), Agx).is_some());
        assert!(gate(look(&[]), Channels).is_some());
        assert!(gate(None, Agx).is_none());
    }

    /// One look, a table per curve: the picture takes the one for its
    /// curve, the look's own file being the per-channel one; with no
    /// table for its curve the look is off, and a general table is on
    /// under every curve.
    #[test]
    fn a_picture_takes_the_looks_table_for_its_curve() {
        use DisplayCurve::*;
        let looks = vec![
            fitted_before("R6 Faithful", "Canon EOS R6m2"),
            fitted("R6 Faithful", Agx, "Canon", "Canon EOS R6m2"),
            fitted_before("R5 Faithful", "Canon EOS R5m2"),
            entry("Slide Warm", None),
        ];
        assert_eq!(
            table_for(&looks, "R6 Faithful", Channels).unwrap().variant,
            None
        );
        assert_eq!(
            table_for(&looks, "R6 Faithful", Agx).unwrap().variant,
            Some(Agx)
        );
        assert!(table_for(&looks, "R5 Faithful", Channels).is_some());
        assert!(table_for(&looks, "R5 Faithful", Agx).is_none());
        assert!(table_for(&looks, "Slide Warm", Agx).is_some());
        assert_eq!(curves_of(&looks, "R6 Faithful"), [Channels, Agx]);
        assert_eq!(curves_of(&looks, "R5 Faithful"), [Channels]);
        assert!(curves_of(&looks, "Slide Warm").is_empty());
        // An AgX table alone is a look too, off under per channel.
        let only = vec![fitted("R7 Faithful", Agx, "Canon", "Canon EOS R7")];
        assert!(table_for(&only, "R7 Faithful", Channels).is_none());
        assert_eq!(curves_of(&only, "R7 Faithful"), [Agx]);
    }

    /// The header a fit writes reads back as the body, the curve and
    /// the fitting body, with no title parsed. A table from before the
    /// header names the body its title names only when its name starts
    /// with it, so an old borrowed table is not put under its donor:
    /// it goes under a known body its name starts with, else nowhere.
    #[test]
    fn a_fitted_tables_body_comes_from_its_header_then_its_name() {
        let tagged = fitted(
            "Canon EOS R6m2 Faithful",
            DisplayCurve::Agx,
            "Canon",
            "Canon EOS R6m2",
        );
        let mut retitled = tagged.clone();
        retitled.title = Some("My R6".into());
        assert_eq!(retitled.body(&[]).as_deref(), Some("Canon EOS R6m2"));
        assert_eq!(retitled.fitted_on(), Some("Canon EOS R6m2"));
        // Make and model as the raw names them, joined as the panel
        // joins them, the make not said twice.
        let mut split = tagged.clone();
        split.comments = lines(&[FITTED, "make: NIKON CORPORATION", "model: NIKON Z 6_3"]);
        assert_eq!(split.body(&[]).as_deref(), Some("NIKON Z 6_3"));
        split.comments = lines(&[FITTED, "make: FUJIFILM", "model: GFX100S II"]);
        assert_eq!(split.body(&[]).as_deref(), Some("FUJIFILM GFX100S II"));
        let old = fitted_before("Canon EOS R6 Mark II Faithful", "Canon EOS R6 Mark II");
        assert_eq!(old.body(&[]).as_deref(), Some("Canon EOS R6 Mark II"));
        // An old borrowed table: its title names the donor.
        let borrowed = fitted_before("Canon EOS R7 Faithful", "Canon EOS R6 Mark II");
        assert_eq!(borrowed.fitted_on(), Some("Canon EOS R6 Mark II"));
        assert_eq!(borrowed.body(&[]), None);
        let known = [
            "Canon EOS R6 Mark II".to_string(),
            "Canon EOS R7".to_string(),
        ];
        assert_eq!(borrowed.body(&known).as_deref(), Some("Canon EOS R7"));
        // A known body is a whole word of the name, not any prefix.
        let r5 = fitted_before("Canon EOS R5 Mark II Faithful", "Canon EOS R6 Mark II");
        let known = [
            "Canon EOS R5".to_string(),
            "Canon EOS R5 Mark II".to_string(),
        ];
        assert_eq!(r5.body(&known).as_deref(), Some("Canon EOS R5 Mark II"));
        // A known body whose name another body's starts with: the R6
        // is not the R6 Mark III, and an old borrow for the R6 Mark III
        // with no R6 Mark III known goes nowhere.
        let r6iii = fitted_before("Canon EOS R6 Mark III Faithful", "Canon EOS R6 Mark II");
        let known = [
            "Canon EOS R6".to_string(),
            "Canon EOS R6 Mark II".to_string(),
        ];
        assert_eq!(r6iii.body(&known), None);
        let known = [
            "Canon EOS R6".to_string(),
            "Canon EOS R6 Mark III".to_string(),
        ];
        assert_eq!(r6iii.body(&known).as_deref(), Some("Canon EOS R6 Mark III"));
        let r6 = fitted_before("Canon EOS R6 Faithful", "Canon EOS R5");
        assert_eq!(r6.body(&known).as_deref(), Some("Canon EOS R6"));
        let mut unreadable = fitted_before("odd", "x");
        unreadable.title = Some("odd".into());
        assert_eq!(unreadable.body(&known), None);
        assert_eq!(entry("Slide Warm", None).body(&known), None);
        // A borrowed table with a header is for the body it was
        // borrowed for, and says the body it was fitted on.
        let mut borrowed = fitted(
            "Canon EOS R5m2 Faithful",
            DisplayCurve::Agx,
            "Canon",
            "Canon EOS R5m2",
        );
        borrowed.comments.retain(|c| !c.starts_with("fitted_on"));
        borrowed.comments.push("fitted_on: Canon EOS R6m2".into());
        assert_eq!(borrowed.body(&[]).as_deref(), Some("Canon EOS R5m2"));
        assert_eq!(borrowed.fitted_on(), Some("Canon EOS R6m2"));
    }

    fn shape(rows: &[Row]) -> Vec<String> {
        rows.iter()
            .map(|r| match r {
                Row::Heading {
                    label,
                    count,
                    folded,
                    own,
                    locked,
                    depth,
                    ..
                } => format!(
                    "{}# {label} {count}{}{}{}",
                    "  ".repeat(*depth),
                    if *folded { " folded" } else { "" },
                    if *own { " own" } else { "" },
                    if *locked { " locked" } else { "" }
                ),
                Row::Look {
                    name,
                    curves,
                    off,
                    depth,
                    ..
                } => format!(
                    "{}{name}{}{}",
                    "  ".repeat(*depth),
                    if curves.is_empty() {
                        String::new()
                    } else {
                        format!(" [{curves}]")
                    },
                    if *off { " off" } else { "" }
                ),
            })
            .collect()
    }

    fn listing<'a>(
        chosen: &'a str,
        camera: &'a str,
        curve: DisplayCurve,
        open: &'a BTreeMap<String, bool>,
    ) -> Listing<'a> {
        Listing {
            chosen,
            camera,
            curve,
            open,
        }
    }

    /// The list by body, one row a look: the open frame's first,
    /// marked and open; the others folded with their counts; the
    /// general looks in their own group; a look with no table for the
    /// picture's curve off in its group, with the curves it has.
    #[test]
    fn the_list_groups_by_body_with_the_frames_own_first() {
        use DisplayCurve::*;
        let looks = vec![
            fitted("Canon EOS R5m2 Faithful", Agx, "Canon", "Canon EOS R5m2"),
            fitted_before("Canon EOS R6m2 Faithful", "Canon EOS R6m2"),
            fitted("Canon EOS R6m2 Faithful", Agx, "Canon", "Canon EOS R6m2"),
            fitted_before("Canon EOS R6m2 Standard", "Canon EOS R6m2"),
            fitted("FUJIFILM GFX100S II Reala", Agx, "FUJIFILM", "GFX100S II"),
            entry("Slide Warm", None),
        ];
        let none = BTreeMap::new();
        let listed = grouped(&looks, listing("none", "Canon EOS R6m2", Agx, &none));
        assert_eq!(
            shape(&listed),
            [
                "none",
                "# Canon EOS R6m2 2 own",
                "  Canon EOS R6m2 Faithful [per channel · AgX]",
                "  Canon EOS R6m2 Standard [per channel] off",
                "# Canon EOS R5m2 1 folded",
                "# FUJIFILM GFX100S II 1 folded",
                "# General 1",
                "  Slide Warm",
            ]
        );
        // Under per channel the old fit is the one that applies.
        let listed = grouped(&looks, listing("none", "Canon EOS R6m2", Channels, &none));
        assert_eq!(shape(&listed)[3], "  Canon EOS R6m2 Standard [per channel]");
        // A group opened or folded stays so; the group holding the
        // chosen look is open whatever it was set to, and says it is.
        let open: BTreeMap<String, bool> = [
            ("Canon EOS R5m2".to_string(), true),
            (GENERAL.to_string(), false),
            ("FUJIFILM GFX100S II".to_string(), false),
        ]
        .into();
        let listed = grouped(
            &looks,
            listing("FUJIFILM GFX100S II Reala", "Canon EOS R6m2", Agx, &open),
        );
        assert_eq!(
            shape(&listed)[4..],
            [
                "# Canon EOS R5m2 1",
                "  Canon EOS R5m2 Faithful [AgX]",
                "# FUJIFILM GFX100S II 1 locked",
                "  FUJIFILM GFX100S II Reala [AgX]",
                "# General 1 folded",
            ]
        );
        // The R5's group, opened on an R6 frame, is still open on an
        // R5 frame, and is the own group there.
        let listed = grouped(&looks, listing("none", "Canon EOS R5m2", Agx, &open));
        assert_eq!(shape(&listed)[1], "# Canon EOS R5m2 1 own");
        // And the frame's own group folded by the user stays folded.
        let folded: BTreeMap<String, bool> = [("Canon EOS R6m2".to_string(), false)].into();
        let listed = grouped(&looks, listing("none", "Canon EOS R6m2", Agx, &folded));
        assert_eq!(shape(&listed)[1], "# Canon EOS R6m2 2 folded own");
        // No frame open: every body folded, none marked.
        let listed = grouped(&looks, listing("none", "", Agx, &none));
        assert_eq!(
            shape(&listed),
            [
                "none",
                "# Canon EOS R5m2 1 folded",
                "# Canon EOS R6m2 2 folded",
                "# FUJIFILM GFX100S II 1 folded",
                "# General 1",
                "  Slide Warm",
            ]
        );
        // A body with no table of its own: no group for it, the rest
        // as they were.
        let listed = grouped(&looks, listing("none", "Sony ILCE-7M4", Agx, &none));
        assert_eq!(shape(&listed)[1], "# Canon EOS R5m2 1 folded");
        // And a chosen look the directory has not got is last.
        let listed = grouped(&looks, listing("Gone", "Canon EOS R6m2", Agx, &none));
        assert_eq!(shape(&listed).last().unwrap(), "Gone");
    }

    /// The store as it is in use: old tables, two of them borrowed from
    /// another body. On the borrower's frame its table is in its own
    /// group; on the donor's it is not counted as the donor's, and
    /// with nothing naming its body it goes with the general looks.
    #[test]
    fn an_old_borrowed_table_is_not_put_under_its_donor() {
        let looks = vec![
            fitted_before("Canon EOS R6 Mark II Faithful", "Canon EOS R6 Mark II"),
            fitted_before("Canon EOS R7 Faithful", "Canon EOS R6 Mark II"),
            fitted_before("Canon EOS R8 Faithful", "Canon EOS R6 Mark II"),
        ];
        let none = BTreeMap::new();
        let on_r7 = grouped(
            &looks,
            listing("none", "Canon EOS R7", DisplayCurve::Channels, &none),
        );
        assert_eq!(
            shape(&on_r7),
            [
                "none",
                "# Canon EOS R7 1 own",
                "  Canon EOS R7 Faithful [per channel]",
                "# Canon EOS R6 Mark II 1 folded",
                "# General 1",
                "  Canon EOS R8 Faithful [per channel]",
            ]
        );
        let on_r6 = grouped(
            &looks,
            listing(
                "none",
                "Canon EOS R6 Mark II",
                DisplayCurve::Channels,
                &none,
            ),
        );
        assert_eq!(shape(&on_r6)[1], "# Canon EOS R6 Mark II 1 own");
        assert_eq!(shape(&on_r6)[3], "# General 2");
    }

    /// With nothing fitted the list is the plain one it always was.
    #[test]
    fn with_no_fitted_table_the_list_has_no_headings() {
        let looks = vec![
            entry("slide-warm", Some("Slide Warm")),
            entry("faded", None),
        ];
        let open = BTreeMap::new();
        let listed = grouped(
            &looks,
            listing("none", "Canon EOS R6m2", DisplayCurve::Agx, &open),
        );
        assert_eq!(shape(&listed), ["none", "slide-warm", "faded"]);
    }

    /// The Look section's line when the chosen look has no table for
    /// the picture's curve: what it has, and a refit offered for a
    /// fitted look only.
    #[test]
    fn a_mismatch_says_what_the_look_has() {
        use DisplayCurve::*;
        let mut declared = entry("graded", None);
        declared.comments = lines(&["display_curve: channels"]);
        let mut by_hand = entry("by hand", None);
        by_hand.comments = lines(&["display_curve: per channel"]);
        let looks = vec![
            fitted_before("R6 Faithful", "Canon EOS R6m2"),
            fitted_before("R5 Faithful", "Canon EOS R5m2"),
            fitted("R5 Faithful", Agx, "Canon", "Canon EOS R5m2"),
            entry("Slide Warm", None),
            declared,
            by_hand,
        ];
        let (text, refit) = mismatch(&looks, "R6 Faithful", Agx).unwrap();
        assert!(text.starts_with("No table fitted under AgX"), "{text}");
        assert!(text.ends_with("fitted under per channel."), "{text}");
        assert!(refit);
        assert_eq!(mismatch(&looks, "R6 Faithful", Channels), None);
        assert_eq!(mismatch(&looks, "R5 Faithful", Agx), None);
        assert_eq!(mismatch(&looks, "R5 Faithful", Channels), None);
        assert_eq!(mismatch(&looks, "Slide Warm", Agx), None);
        assert_eq!(mismatch(&looks, "none", Agx), None);
        let (text, refit) = mismatch(&looks, "graded", Agx).unwrap();
        assert_eq!(
            text,
            "Made for per channel, so it is off for this picture under AgX."
        );
        assert!(!refit);
        let (text, _) = mismatch(&looks, "by hand", Agx).unwrap();
        assert!(text.starts_with("Made for per channel"), "{text}");
    }

    /// The picker lists None first, then the directory, with the
    /// table's own name where it has one.
    #[test]
    fn the_picker_lists_none_first_then_the_directory() {
        let looks = vec![
            entry("slide-warm", Some("Slide Warm")),
            entry("faded", None),
        ];
        let listed = rows(&looks, "none");
        assert_eq!(
            listed,
            vec![
                ("none".to_string(), "None".to_string()),
                ("slide-warm".to_string(), "Slide Warm".to_string()),
                ("faded".to_string(), "faded".to_string()),
            ]
        );
        assert!(warning(&looks, "none").is_empty());
        assert!(warning(&looks, "faded").is_empty());
    }

    /// A look the edit names and the directory has not got is still a
    /// row, still the chosen one, and says so: the panel says what
    /// the edit says, and a sidecar or a preset from another machine
    /// is how that happens.
    #[test]
    fn a_look_that_is_not_there_is_listed_and_warned_about() {
        let looks = vec![entry("faded", None)];
        let listed = rows(&looks, "Kodachrome-ish");
        assert_eq!(listed.len(), 3);
        assert_eq!(
            listed[2],
            (
                "Kodachrome-ish".to_string(),
                "Kodachrome-ish (missing)".to_string()
            )
        );
        let warning = warning(&looks, "Kodachrome-ish");
        assert!(warning.contains("not in the look directory"), "{warning}");
        // An empty directory is not an error, only an empty list.
        assert_eq!(rows(&[], "none").len(), 1);
    }

    /// A fitted look names the body it came from in its title, shows
    /// its own name when that says it already, and the picker says
    /// "fitted on" only for a frame from another body.
    #[test]
    fn a_fitted_look_says_its_body_on_another_bodys_frame() {
        let own = entry(
            "Canon EOS R6m2 Faithful",
            Some(&fitted_title(
                "Canon EOS R6m2 Faithful",
                "Canon EOS R6m2",
                Some(40),
            )),
        );
        assert_eq!(own.label(), "Canon EOS R6m2 Faithful");
        assert_eq!(own.fitted_on(), Some("Canon EOS R6m2"));
        assert_eq!(
            parse_fitted(own.title.as_deref().unwrap()),
            Some(("Canon EOS R6m2", Some(40)))
        );
        assert_eq!(own.fitted_note("Canon EOS R6m2"), None);
        assert_eq!(
            own.fitted_note("Canon EOS R5m2").as_deref(),
            Some("fitted on Canon EOS R6m2")
        );
        // A borrowed look's row is its whole title, which names the
        // body already: no note under it saying so again.
        let borrowed = entry(
            "Canon EOS R5m2 Faithful",
            Some(&fitted_title(
                "Canon EOS R5m2 Faithful",
                "Canon EOS R6m2",
                Some(40),
            )),
        );
        assert_eq!(
            borrowed.label(),
            "Canon EOS R5m2 Faithful (fitted on Canon EOS R6m2, 40 frames)"
        );
        assert_eq!(borrowed.fitted_note("Canon EOS R5m2"), None);
        // A title from before the frame count still reads.
        assert_eq!(
            parse_fitted("X Faithful (fitted on Canon EOS R6m2)"),
            Some(("Canon EOS R6m2", None))
        );
        // A body with a comma in its name is not taken for a count.
        assert_eq!(
            parse_fitted("X (fitted on Odd, Cam)"),
            Some(("Odd, Cam", None))
        );
        // A look with no body in its title says nothing anywhere.
        let plain = entry("slide-warm", Some("Slide Warm"));
        assert_eq!(plain.fitted_note("Canon EOS R6m2"), None);
        assert_eq!(entry("faded", None).fitted_note("X"), None);
        assert_eq!(fitted_on("Something (fitted on )"), None);
    }

    #[test]
    fn a_choice_reads_and_writes_as_a_name() {
        assert_eq!(LutChoice::default(), LutChoice::None);
        assert_eq!(LutChoice::None.name(), "none");
        assert_eq!(LutChoice::from_name(""), LutChoice::None);
        assert_eq!(LutChoice::from_name("None"), LutChoice::None);
        assert_eq!(
            LutChoice::from_name(" Slide Warm "),
            LutChoice::Named("Slide Warm".into())
        );
        let json = serde_json::to_string(&LutChoice::Named("Slide Warm".into())).unwrap();
        assert_eq!(json, "\"Slide Warm\"");
        let back: LutChoice = serde_json::from_str(&json).unwrap();
        assert_eq!(back, LutChoice::Named("Slide Warm".into()));
    }

    /// The default is no look at a full strength, so choosing one from
    /// the panel shows it whole, and a sidecar written before the
    /// section existed reads as the default.
    #[test]
    fn the_section_defaults_to_no_look_at_full_strength() {
        let look = LookLut::default();
        assert!(look.lut.is_none());
        assert_eq!(look.strength, 1.0);
        assert!(look.is_off());
        assert!(
            look.look_under(&crate::testing::Unasked, DisplayCurve::Channels)
                .is_none()
        );
        let from_nothing: LookLut = serde_json::from_str("{}").unwrap();
        assert_eq!(from_nothing, LookLut::default());
        // And half of the section written out reads with the rest at
        // its default.
        let half: LookLut = serde_json::from_str("{\"strength\": 0.5}").unwrap();
        assert_eq!(half.strength, 0.5);
        assert!(half.lut.is_none());
    }

    /// The section arrived with a default, so no schema bump: a
    /// sidecar written before it reads unchanged and says no look.
    #[test]
    fn a_sidecar_without_the_section_reads_as_no_look() {
        let old = r#"{"version": 3, "light": {"exposure": 0.5}}"#;
        let edit = crate::Edit::from_json(old).unwrap();
        assert_eq!(edit.look_lut, LookLut::default());
        assert_eq!(edit.light.exposure, 0.5);
        // A version 1 sidecar, migrated, likewise.
        let ancient = r#"{"light": {"exposure": 0.5}}"#;
        assert_eq!(
            crate::Edit::from_json(ancient).unwrap().look_lut,
            LookLut::default()
        );
    }

    #[test]
    fn the_section_round_trips_in_a_sidecar_under_the_key_look() {
        let edit = crate::Edit {
            look_lut: LookLut {
                enabled: true,
                lut: LutChoice::Named("Slide Warm".into()),
                strength: 0.6,
            },
            ..crate::Edit::default()
        };
        let json = edit.to_json();
        assert!(json.contains("\"look\""), "{json}");
        assert!(json.contains("\"Slide Warm\""), "{json}");
        let back = crate::Edit::from_json(&json).unwrap();
        assert_eq!(back.look_lut, edit.look_lut);
    }

    /// The switch: off, the look does nothing and keeps its table and
    /// strength, through a sidecar too; on, it is not written, so an
    /// edit from before it writes the bytes it always wrote.
    #[test]
    fn switched_off_a_look_does_nothing_and_keeps_its_values() {
        let mut look = LookLut {
            enabled: true,
            lut: LutChoice::Named("Slide".into()),
            strength: 0.6,
        };
        assert_eq!(look.acting(), Some("Slide"));
        assert!(!look.is_off());
        let json = serde_json::to_string(&look).unwrap();
        assert!(!json.contains("enabled"), "{json}");
        assert_eq!(serde_json::from_str::<LookLut>(&json).unwrap(), look);
        look.enabled = false;
        assert_eq!(look.acting(), None);
        assert!(look.is_off());
        assert!(
            look.look_under(&crate::testing::Unasked, DisplayCurve::Channels)
                .is_none(),
            "no table is asked for"
        );
        let json = serde_json::to_string(&look).unwrap();
        assert!(json.contains("\"enabled\":false"), "{json}");
        assert_eq!(serde_json::from_str::<LookLut>(&json).unwrap(), look);
        assert!(look.rename("Slide", "Print"), "a rename reaches it off");
    }

    /// A film preset is a look and a strength, so a preset carries the
    /// section, and carries it without being asked.
    #[test]
    fn a_preset_carries_the_look() {
        use crate::preset::Section;
        assert!(Section::Look.by_default());
        let from = crate::Edit {
            look_lut: LookLut {
                enabled: true,
                lut: LutChoice::Named("Slide Warm".into()),
                strength: 0.4,
            },
            ..crate::Edit::default()
        };
        let mut onto = crate::Edit::default();
        onto.light.exposure = 1.0;
        Section::Look.copy(&from, &mut onto);
        assert_eq!(onto.look_lut, from.look_lut);
        // And nothing else came with it.
        assert_eq!(onto.light.exposure, 1.0);
        assert!(!Section::Look.same(&from, &crate::Edit::default()));
    }

    /// A name for a look is a file's name on every system: each refusal
    /// says why, and a name all of them take is taken.
    #[test]
    fn a_look_name_is_a_file_name_on_every_system() {
        let refused = |n: &str| name_refusal(n).unwrap_or_else(|| panic!("{n:?} taken"));
        assert_eq!(refused(""), "A look needs a name.");
        assert!(refused("None").contains("no look"));
        assert!(refused("a/b").contains("on any system"));
        assert!(refused("a:b").contains("Windows or macOS"));
        for c in ['\\', '*', '?', '"', '<', '>', '|'] {
            assert!(refused(&format!("a{c}b")).ends_with("on Windows."), "{c}");
        }
        assert!(refused("a\tb").contains("control character"));
        for c in ['\u{200B}', '\u{200E}', '\u{FEFF}', '\u{AD}', '\u{2066}'] {
            assert!(refused(&format!("Ne{c}on")).contains("invisible"), "{c:?}");
        }
        assert!(refused(".hidden").contains("hidden file"));
        assert!(refused("Neon.").contains("end in a dot"));
        assert!(refused("A..B").contains("two dots"));
        for device in [
            "CON", "nul", "Com1", "LPT9", "aux.film", "COM¹", "lpt³", "CONIN$", "conout$",
        ] {
            assert!(refused(device).contains("device"), "{device}");
        }
        assert!(refused("Neon.agx").contains("AgX table of a look called \"Neon\""));
        assert!(refused("Neon.channels").contains("per channel table"));
        assert!(refused(&"x".repeat(NAME_BYTES + 1)).contains("too long"));
        for fine in [
            "Neon Film",
            "Canon EOS R6 Mark II Faithful",
            "Kodak 400 (warm)",
            "COM0",
            "Console",
            "Neon.v2",
            "Été",
            &"x".repeat(NAME_BYTES),
        ] {
            assert_eq!(name_refusal(fine), None, "{fine}");
            assert!(is_a_name(fine), "{fine}");
        }
    }

    #[test]
    fn a_label_prefers_the_tables_own_name() {
        let mut entry = Entry {
            name: "slide-warm".into(),
            variant: None,
            path: PathBuf::new(),
            title: Some("Slide Warm".into()),
            size: 33,
            kind: Kind::Cube3d,
            encoding: Encoding::default(),
            primaries: Primaries::default(),
            comments: Vec::new(),
            place: Place::Own,
        };
        assert_eq!(entry.label(), "Slide Warm");
        assert_eq!(entry.described(), "3D .cube, 33 nodes");
        entry.title = None;
        assert_eq!(entry.label(), "slide-warm");
        // A table that is not the usual sRGB says so.
        entry.encoding = Encoding::Linear;
        assert_eq!(entry.described(), "3D .cube, 33 nodes, linear in sRGB");
    }

    /// A look's name may hold folders under the directory, never
    /// anything that reaches out of it; the rename sheet still takes a
    /// bare name only, a look being renamed in its own folder.
    #[test]
    fn a_name_may_hold_folders_and_nothing_that_climbs_out() {
        for fine in ["Film/Kodak/Portra 400", "Cobalt Canon R5II/Clear", "Top"] {
            assert!(is_a_name(fine), "{fine}");
        }
        for bad in [
            "",
            "/etc/passwd",
            "../x",
            "Film/../../x",
            "Film//x",
            "Film/./x",
            "Film/",
            "Film\\x",
            "a..b",
        ] {
            assert!(!is_a_name(bad), "{bad}");
        }
        assert!(name_refusal("Film/Portra").is_some());
        assert_eq!(file_part("Film/Kodak/Portra"), "Portra");
        assert_eq!(folder_part("Film/Kodak/Portra"), Some("Film/Kodak"));
        assert_eq!(folder_part("Portra"), None);
        assert_eq!(beside("Film/Kodak/Portra", "Gold"), "Film/Kodak/Gold");
        assert_eq!(beside("Portra", "Gold"), "Gold");
        assert_eq!(entry("Film/slide-warm", None).label(), "slide-warm");
        assert_eq!(entry("Film/slide-warm", Some("Slide")).label(), "Slide");
    }

    /// A variant is one of a look in the same folder; a file that is
    /// nothing but a curve's word is no variant of anything, at the top
    /// or in a folder, and neither is a folder's name with a dot in it.
    #[test]
    fn a_variant_in_a_folder_is_its_looks() {
        let made = |stem: &str| {
            let info = lut::Info {
                title: None,
                size: 2,
                encoding: Encoding::default(),
                primaries: Primaries::default(),
                kind: Kind::Cube3d,
                comments: vec!["display_curve: agx".into()],
            };
            let e = entry_of(stem, PathBuf::new(), info);
            (e.name, e.variant)
        };
        let agx = Some(DisplayCurve::Agx);
        assert_eq!(made("Film/Neon.agx"), ("Film/Neon".into(), agx));
        assert_eq!(made("Film v1.2/Neon.agx"), ("Film v1.2/Neon".into(), agx));
        assert_eq!(made("Film.agx/Neon"), ("Film.agx/Neon".into(), None));
        assert_eq!(made("Film/.agx"), ("Film/.agx".into(), None));
        assert_eq!(made(".agx"), (".agx".into(), None));
    }

    /// A row costs its own look's tables, not the directory's: five
    /// thousand looks at one level are listed in well under a second,
    /// in a debug build too.
    #[test]
    fn a_long_list_is_one_pass() {
        let looks: Vec<Entry> = (0..5_000)
            .map(|i| entry(&format!("Look {i:05}"), None))
            .collect();
        let open = BTreeMap::new();
        let t = std::time::Instant::now();
        let rows = grouped(&looks, listing("none", "", DisplayCurve::Channels, &open));
        assert_eq!(rows.len(), 5_001);
        assert!(t.elapsed() < std::time::Duration::from_secs(2));
    }

    /// The general looks as the directory's folders hold them: each
    /// folder a heading over its own, folded until opened, the folders
    /// before the looks of their level; a folder holding the chosen
    /// look is open, and every folder over it.
    #[test]
    fn the_general_looks_follow_the_directorys_folders() {
        use DisplayCurve::*;
        let looks = vec![
            entry("Film/Kodak/Portra", None),
            entry("Film/Kodak/Gold", None),
            entry("Film/Velvia", None),
            entry("Top", None),
        ];
        let none = BTreeMap::new();
        let listed = grouped(&looks, listing("none", "", Channels, &none));
        assert_eq!(shape(&listed), ["none", "# Film 3 folded", "Top"]);
        let open = BTreeMap::from([(folder_key("Film"), true)]);
        let listed = grouped(&looks, listing("none", "", Channels, &open));
        assert_eq!(
            shape(&listed),
            [
                "none",
                "# Film 3",
                "  # Kodak 2 folded",
                "  Film/Velvia",
                "Top"
            ]
        );
        let listed = grouped(&looks, listing("Film/Kodak/Gold", "", Channels, &none));
        assert_eq!(
            shape(&listed),
            [
                "none",
                "# Film 3 locked",
                "  # Kodak 2 locked",
                "    Film/Kodak/Portra",
                "    Film/Kodak/Gold",
                "  Film/Velvia",
                "Top"
            ]
        );
        // A folder's key is its path: Kodak is "/Film/Kodak".
        let heading_keys: Vec<String> = listed
            .iter()
            .filter_map(|r| match r {
                Row::Heading { key, .. } => Some(key.clone()),
                _ => None,
            })
            .collect();
        assert_eq!(heading_keys, ["/Film", "/Film/Kodak"]);
        // Beside a fitted body's group, the folders are under General.
        let mut with_fitted = looks.clone();
        with_fitted.push(fitted(
            "Canon EOS R6m2 Faithful",
            Agx,
            "Canon",
            "Canon EOS R6m2",
        ));
        let listed = grouped(&with_fitted, listing("none", "Canon EOS R6m2", Agx, &none));
        let shown = shape(&listed);
        let general = shown.iter().position(|r| r == "# General 4").unwrap();
        assert_eq!(&shown[general + 1..], ["  # Film 3 folded", "  Top"]);
    }
}
