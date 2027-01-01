//! The export sheet's choices as the panel names them, and export
//! presets: a set of those choices kept by name.
//!
//! An export preset is not a develop preset (`greycard_edit::preset`):
//! it says how a picture is written, not how it looks, so it lives in
//! the settings file beside the sheet's last choices rather than in a
//! sidecar or the preset directory.

use greycard_render::border::{Border, Color as BorderColor};
use greycard_render::export::{self, Metadata, OnExists, Sharpen, Space};
use greycard_render::watermark::{Kind, Mark, Position};
use serde::{Deserialize, Serialize};
use std::path::{Component, Path, PathBuf};

/// The watermark's kinds by the sheet's names.
pub const MARK_OFF: &str = "Off";
pub const MARK_TEXT: &str = "Text";
pub const MARK_IMAGE: &str = "Image";

/// Where the files go, by the names the settings keep: beside each
/// frame's own file, or in the one folder the Output folder row shows.
pub const BESIDE: &str = "Beside each original";
pub const IN_FOLDER: &str = "In the Output folder";

/// Everything the export sheet asks, by the names it shows. The field
/// names in the file are the ones the settings have always used for
/// the sheet, `export_` and all, so a settings file from before
/// presets still reads.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Sheet {
    #[serde(rename = "export_format")]
    pub format: String,
    #[serde(rename = "export_quality")]
    pub quality: f32,
    #[serde(rename = "export_size")]
    pub size: String,
    /// The long edge typed for a custom size, as typed.
    #[serde(rename = "export_custom")]
    pub custom: String,
    /// One of `export::Enlarge::name`: how much larger than the picture
    /// a Full export is made.
    #[serde(rename = "export_enlarge")]
    pub enlarge: String,
    #[serde(rename = "export_space")]
    pub space: String,
    #[serde(rename = "export_embed")]
    pub embed: bool,
    #[serde(rename = "export_sharpen")]
    pub sharpen: String,
    /// What an export does when a file of that name is already there:
    /// Increment, Overwrite or Skip.
    #[serde(rename = "export_on_exists")]
    pub on_exists: String,
    /// A folder to export into inside where `place` says; empty for
    /// right there.
    #[serde(rename = "export_subfolder")]
    pub subfolder: String,
    /// Where the files go: [`BESIDE`] or [`IN_FOLDER`]. Empty in a
    /// sheet from before it was kept, which is read as that sheet was
    /// written ([`Sheet::takes_folder`]).
    #[serde(rename = "export_place", default)]
    pub place: String,
    /// The pattern each file is named by: `{name}`, `{num}`, `{seq}`,
    /// `{date}`, `{yyyy}`, `{mm}`, `{dd}`, `{hours}`, `{mins}`, `{secs}`,
    /// `{ms}`, `{camera}`, and `{title}` among literal text.
    #[serde(rename = "export_name")]
    pub name: String,
    /// All, No edit or None.
    #[serde(rename = "export_metadata")]
    pub metadata: String,
    /// Off, Text or Image.
    #[serde(rename = "export_mark")]
    pub mark: String,
    #[serde(rename = "export_mark_text")]
    pub mark_text: String,
    /// The PNG's path.
    #[serde(rename = "export_mark_image")]
    pub mark_image: String,
    /// White or Black, for text.
    #[serde(rename = "export_mark_color")]
    pub mark_color: String,
    /// One of the nine by `watermark::Position::name`.
    #[serde(rename = "export_mark_position")]
    pub mark_position: String,
    /// The mark's width, percent of the export's long edge.
    #[serde(rename = "export_mark_size")]
    pub mark_size: f32,
    /// The margin, percent of the export's long edge.
    #[serde(rename = "export_mark_margin")]
    pub mark_margin: f32,
    /// Percent.
    #[serde(rename = "export_mark_opacity")]
    pub mark_opacity: f32,
    /// A border round the picture, added outside it.
    #[serde(rename = "export_border")]
    pub border: bool,
    /// The border's width, percent of the picture's long edge.
    #[serde(rename = "export_border_width")]
    pub border_width: f32,
    /// One of `border::Color::name`.
    #[serde(rename = "export_border_color")]
    pub border_color: String,
}

impl Default for Sheet {
    fn default() -> Self {
        Self {
            format: export::Format::Jpeg.name().into(),
            quality: 92.0,
            size: "Full".into(),
            custom: "1600".into(),
            enlarge: export::Enlarge::default().name().into(),
            space: Space::Srgb.name().into(),
            embed: true,
            sharpen: Sharpen::default().name().into(),
            on_exists: OnExists::default().name().into(),
            subfolder: String::new(),
            place: BESIDE.into(),
            name: NAME.into(),
            metadata: Metadata::default().name().into(),
            mark: MARK_OFF.into(),
            mark_text: String::new(),
            mark_image: String::new(),
            mark_color: "White".into(),
            mark_position: Position::default().name().into(),
            mark_size: 15.0,
            mark_margin: 2.0,
            mark_opacity: 60.0,
            border: false,
            border_width: 5.0,
            border_color: BorderColor::default().name().into(),
        }
    }
}

/// A reason as a sentence: a capital first, a full stop last.
fn sentence(reason: &str) -> String {
    let mut chars = reason.chars();
    let Some(first) = chars.next() else {
        return String::new();
    };
    let mut out: String = first.to_uppercase().chain(chars).collect();
    if !out.ends_with('.') {
        out.push('.');
    }
    out
}

impl Sheet {
    /// The export these choices ask for. A name from another version
    /// is the default's. A text or image mark with nothing to draw is
    /// still asked for, so the export refuses it rather than write the
    /// picture unmarked (`Mark::check`).
    pub fn settings(&self) -> export::Settings {
        let defaults = export::Settings::default();
        export::Settings {
            format: export::Format::from_name(&self.format).unwrap_or(defaults.format),
            quality: self.quality.round().clamp(1.0, 100.0) as u8,
            long_edge: export::long_edge(&self.size, &self.custom),
            // Only the picture's own size is enlarged: a typed number
            // that is no size is left as it is.
            enlarge: (self.size == export::FULL)
                .then(|| export::Enlarge::from_name(&self.enlarge))
                .flatten()
                .unwrap_or_default(),
            space: export::Output::from_key(&self.space).unwrap_or(defaults.space),
            embed_profile: self.embed,
            sharpen: Sharpen::from_name(&self.sharpen).unwrap_or(defaults.sharpen),
            metadata: Metadata::from_name(&self.metadata).unwrap_or_default(),
            border: self.border(),
            watermark: self.watermark(),
            // Not the sheet's: the settings', laid on by whoever runs
            // the export.
            rights: export::Rights::default(),
            // Nor the sheet's: a file to look at is dithered.
            dither: defaults.dither,
        }
    }

    /// The sheet's answer to a file of that name being there already.
    pub fn on_exists(&self) -> OnExists {
        OnExists::from_name(&self.on_exists).unwrap_or_default()
    }

    /// Whether the files go to the one folder chosen; when not, each
    /// goes beside its own original. A sheet from before the choice was
    /// kept went beside each original with a subfolder, and to the
    /// folder with none, and still does.
    pub fn takes_folder(&self) -> bool {
        match self.place.as_str() {
            IN_FOLDER => true,
            "" => self.subfolder.trim().is_empty(),
            _ => false,
        }
    }

    /// `place` as one of the two it can be.
    pub fn place(&self) -> &'static str {
        if self.takes_folder() {
            IN_FOLDER
        } else {
            BESIDE
        }
    }

    /// The folder an export goes into under each frame's own, or under
    /// the one chosen ([`Sheet::takes_folder`]); none when nothing is
    /// typed. Only names going down are taken (`export`, `export/web`): a path that is
    /// whole or climbs out would land the frames of a set wherever it
    /// pointed rather than beside each. Name's tokens are refused: a
    /// Subfolder is a literal folder name.
    pub fn subfolder(&self) -> Result<Option<PathBuf>, String> {
        let typed = self.subfolder.trim();
        if typed.is_empty() {
            return Ok(None);
        }
        if typed.contains('{') || typed.contains('}') {
            return Err(format!(
                "the subfolder {typed} holds a token; tokens go in Name"
            ));
        }
        // A `.` is passed over: what is left has to name a folder, so
        // a frame's export never lands on the frame's own name.
        let mut path = PathBuf::new();
        for c in Path::new(typed).components() {
            match c {
                Component::Normal(name) => path.push(name),
                Component::CurDir => {}
                _ => {
                    return Err(format!(
                        "the subfolder {typed} is not under the frame's folder"
                    ));
                }
            }
        }
        if path.as_os_str().is_empty() {
            return Err(format!("the subfolder {typed} names no folder"));
        }
        Ok(Some(path))
    }

    /// The folder name the export will use for a typed `Subfolder`,
    /// as the sheet shows it (`export/web`, always with `/`), and the
    /// reason it is refused when it is. Both empty when none is typed.
    /// It reads the field through [`Sheet::subfolder`], the one the
    /// export itself goes by, so a label can never name a folder the
    /// export would not write to.
    pub fn subfolder_shown(typed: &str) -> (String, String) {
        let sheet = Sheet {
            subfolder: typed.into(),
            ..Sheet::default()
        };
        match sheet.subfolder() {
            Ok(None) => (String::new(), String::new()),
            Ok(Some(path)) => {
                let parts: Vec<_> = path.iter().map(|c| c.to_string_lossy()).collect();
                (parts.join("/"), String::new())
            }
            Err(e) => (String::new(), sentence(&e)),
        }
    }

    /// `name` kept to `room` characters for a label, the front cut
    /// off (the end of a path is the folder that matters) and marked.
    pub fn elide_front(name: &str, room: usize) -> String {
        let count = name.chars().count();
        if count <= room {
            return name.to_string();
        }
        let tail: String = name.chars().skip(count - (room - 1)).collect();
        format!("\u{2026}{tail}")
    }

    fn border(&self) -> Option<Border> {
        self.border.then(|| Border {
            width: self.border_width.clamp(0.5, 25.0) / 100.0,
            color: BorderColor::from_name(&self.border_color).unwrap_or_default(),
        })
    }

    fn watermark(&self) -> Option<Mark> {
        let kind = match self.mark.as_str() {
            MARK_TEXT => Kind::Text {
                text: self.mark_text.trim().to_string(),
                white: self.mark_color != "Black",
            },
            MARK_IMAGE => Kind::Image {
                path: self.mark_image.trim().into(),
            },
            _ => return None,
        };
        Some(Mark {
            kind,
            position: Position::from_name(&self.mark_position).unwrap_or_default(),
            size: self.mark_size.clamp(0.5, 100.0) / 100.0,
            margin: self.mark_margin.clamp(0.0, 50.0) / 100.0,
            opacity: self.mark_opacity.clamp(0.0, 100.0) / 100.0,
        })
    }

    /// The choices that make a difference, and only those: a custom
    /// edge under a named size, an enlarging under any but Full, a quality for a lossless format and a
    /// watermark's settings with the watermark off change nothing, and
    /// the sliders are compared at the step they show.
    fn normalized(&self) -> Sheet {
        let step = |v: f32| (v * 10.0).round() / 10.0;
        let mut s = self.clone();
        s.quality = s.quality.round();
        if !export::Format::from_name(&s.format).is_some_and(export::Format::has_quality) {
            s.quality = 0.0;
        }
        if s.size != export::CUSTOM {
            s.custom.clear();
        }
        if s.size != export::FULL {
            s.enlarge = Sheet::default().enlarge;
        }
        s.custom = s.custom.trim().to_string();
        s.place = s.place().into();
        s.subfolder = s.subfolder.trim().to_string();
        s.name = s.name.trim().to_string();
        if s.name.is_empty() {
            s.name = NAME.into();
        }
        s.mark_size = step(s.mark_size);
        s.mark_margin = step(s.mark_margin);
        s.mark_opacity = step(s.mark_opacity);
        s.border_width = step(s.border_width);
        if !s.border {
            let off = Sheet::default();
            s.border_width = off.border_width;
            s.border_color = off.border_color;
        }
        match s.mark.as_str() {
            MARK_TEXT => s.mark_image.clear(),
            MARK_IMAGE => {
                s.mark_text.clear();
                s.mark_color.clear();
            }
            _ => {
                let off = Sheet::default();
                s.mark_text.clear();
                s.mark_image.clear();
                s.mark_color = off.mark_color;
                s.mark_position = off.mark_position;
                s.mark_size = off.mark_size;
                s.mark_margin = off.mark_margin;
                s.mark_opacity = off.mark_opacity;
            }
        }
        s
    }

    /// Whether the two write the same file.
    pub fn same(&self, other: &Sheet) -> bool {
        self.normalized() == other.normalized()
    }
}

/// A sheet kept by name.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ExportPreset {
    pub name: String,
    #[serde(flatten)]
    pub sheet: Sheet,
}

/// The Name pattern that names each file as the source is named.
pub const NAME: &str = "{name}";

/// The picker's entry for no preset. No preset can take the name, in
/// any case.
pub const NO_PRESET: &str = "None";

/// Whether a name is the picker's own and not a preset's.
pub fn reserved(name: &str) -> bool {
    name.trim().eq_ignore_ascii_case(NO_PRESET)
}

/// The preset of that name: exactly, else the one preset whose name
/// matches ignoring case, as a name typed on the command line may be.
/// Two that match only ignoring case are an error, not a guess; the
/// picker's None is never a preset.
pub fn lookup<'a>(presets: &'a [ExportPreset], name: &str) -> anyhow::Result<&'a ExportPreset> {
    let name = name.trim();
    let usable = || presets.iter().filter(|p| !reserved(&p.name));
    if let Some(p) = usable().find(|p| p.name == name) {
        return Ok(p);
    }
    let matches: Vec<&ExportPreset> = usable()
        .filter(|p| p.name.eq_ignore_ascii_case(name))
        .collect();
    match matches.as_slice() {
        [one] => Ok(one),
        [] => {
            let known: Vec<&str> = usable().map(|p| p.name.as_str()).collect();
            anyhow::bail!(
                "no export preset {name:?}; the settings have {}",
                if known.is_empty() {
                    "none".to_string()
                } else {
                    known.join(", ")
                }
            )
        }
        many => {
            let names: Vec<&str> = many.iter().map(|p| p.name.as_str()).collect();
            anyhow::bail!(
                "export preset {name:?} could be any of {}; give the name as written",
                names.join(", ")
            )
        }
    }
}

/// `lookup` for the sheet, which only needs to know.
pub fn find<'a>(presets: &'a [ExportPreset], name: &str) -> Option<&'a ExportPreset> {
    lookup(presets, name).ok()
}

/// Whether saving as `name` would replace a preset: one of that name
/// in any case.
pub fn exists(presets: &[ExportPreset], name: &str) -> bool {
    let name = name.trim();
    presets.iter().any(|p| p.name.eq_ignore_ascii_case(name))
}

/// Keep `sheet` as `name`: in the place of one of that name in any
/// case, which takes the name as now typed, else at the end. The name
/// is trimmed; an empty one, or the picker's None, keeps nothing.
pub fn save_as(presets: &mut Vec<ExportPreset>, name: &str, sheet: &Sheet) -> bool {
    let name = name.trim();
    if name.is_empty() || reserved(name) {
        return false;
    }
    let preset = ExportPreset {
        name: name.to_string(),
        sheet: sheet.clone(),
    };
    match presets
        .iter()
        .position(|p| p.name.eq_ignore_ascii_case(name))
    {
        Some(i) => {
            presets[i] = preset;
            // Any other left over in another case from before goes.
            let mut k = 0;
            presets.retain(|p| {
                k += 1;
                k - 1 == i || !p.name.eq_ignore_ascii_case(name)
            });
        }
        None => presets.push(preset),
    }
    true
}

/// Forget the preset of that name; whether there was one.
pub fn delete(presets: &mut Vec<ExportPreset>, name: &str) -> bool {
    let before = presets.len();
    presets.retain(|p| p.name != name);
    presets.len() != before
}

#[cfg(test)]
mod tests {
    use super::*;

    fn web() -> Sheet {
        Sheet {
            format: "JPEG".into(),
            quality: 85.0,
            size: "2048".into(),
            space: "sRGB".into(),
            metadata: "No edit".into(),
            mark: MARK_TEXT.into(),
            mark_text: "© J. O.".into(),
            mark_position: "Bottom right".into(),
            mark_size: 20.0,
            mark_opacity: 50.0,
            ..Sheet::default()
        }
    }

    /// Enlarge is the Full size's alone, and a sheet kept from before it
    /// enlarges nothing.
    #[test]
    fn a_sheet_enlarges_at_full_size_alone() {
        let of = |size: &str, custom: &str, enlarge: &str| {
            Sheet {
                size: size.into(),
                custom: custom.into(),
                enlarge: enlarge.into(),
                ..Sheet::default()
            }
            .settings()
        };
        assert_eq!(of("Full", "1600", "2x").enlarge, export::Enlarge::X200);
        assert!(!of("2048", "1600", "2x").enlarges());
        assert!(!of("Custom", "no size", "2x").enlarges());
        assert!(!of("Full", "1600", "9x").enlarges());
        let old: Sheet = serde_json::from_str(r#"{"export_size": "Full"}"#).unwrap();
        assert!(!old.settings().enlarges());
    }

    #[test]
    fn a_sheet_is_the_export_it_names() {
        let s = web().settings();
        assert_eq!(s.format, export::Format::Jpeg);
        assert_eq!(s.quality, 85);
        assert_eq!(s.long_edge, Some(2048));
        assert_eq!(s.metadata, Metadata::NoEdit);
        let mark = s.watermark.expect("a mark");
        assert_eq!(
            mark.kind,
            Kind::Text {
                text: "© J. O.".into(),
                white: true
            }
        );
        assert_eq!(mark.position, Position::BottomRight);
        assert!((mark.size - 0.2).abs() < 1e-6 && (mark.opacity - 0.5).abs() < 1e-6);
        // A mark with nothing to draw is still asked for, and refused.
        let empty = Sheet {
            mark_text: "  ".into(),
            ..web()
        };
        let asked = empty.settings().watermark.expect("still a mark");
        assert!(asked.check().is_err());
        let no_png = Sheet {
            mark: MARK_IMAGE.into(),
            mark_image: String::new(),
            ..web()
        };
        let err = no_png.settings().watermark.unwrap().check().unwrap_err();
        assert!(err.to_string().contains("PNG"), "{err}");
        // Off is no mark.
        assert!(
            Sheet {
                mark: MARK_OFF.into(),
                ..web()
            }
            .settings()
            .watermark
            .is_none()
        );
        let image = Sheet {
            mark: MARK_IMAGE.into(),
            mark_image: "/x/logo.png".into(),
            ..web()
        };
        assert_eq!(
            image.settings().watermark.unwrap().kind,
            Kind::Image {
                path: "/x/logo.png".into()
            }
        );
        // Names from another version fall back.
        let odd = Sheet {
            format: "HEIF".into(),
            metadata: "Some".into(),
            ..Sheet::default()
        };
        assert_eq!(odd.settings(), export::Settings::default());
    }

    /// A preset or a settings file naming a space no longer offered
    /// (Dot Gain 20%, which never shipped) reads back with its name and
    /// exports in sRGB, as one from another version does.
    #[test]
    fn a_removed_space_exports_in_srgb() {
        let json = r#"{"name":"Press","export_space":"Dot Gain 20%"}"#;
        let preset: ExportPreset = serde_json::from_str(json).unwrap();
        assert_eq!(preset.sheet.space, "Dot Gain 20%");
        assert_eq!(preset.sheet.settings().space, Space::Srgb);
        let grey = Sheet {
            space: Space::GreyGamma22.name().into(),
            ..Sheet::default()
        };
        assert_eq!(grey.settings().space, Space::GreyGamma22);
        // ProPhoto is kept by its name, which a build before it reads
        // as this one reads Dot Gain 20%.
        let json = r#"{"name":"Print","export_space":"ProPhoto RGB"}"#;
        let preset: ExportPreset = serde_json::from_str(json).unwrap();
        assert_eq!(preset.sheet.settings().space, Space::ProPhotoRgb);
    }

    /// A preset of a profile loaded from a file keeps the file's path
    /// as its space, and its settings export in that profile; with the
    /// file gone, they refuse the export with the file's name rather
    /// than fall back to sRGB.
    #[test]
    fn a_profile_files_preset_round_trips_and_refuses_when_it_is_gone() {
        let dir = crate::testing::scratch_dir("sheet-profile");
        let path = dir.join("Paper Luster.icc");
        std::fs::write(&path, Space::AdobeRgb.icc().unwrap()).unwrap();
        let preset = ExportPreset {
            name: "Print".into(),
            sheet: Sheet {
                space: path.to_string_lossy().into_owned(),
                ..web()
            },
        };
        let json = serde_json::to_string(&preset).unwrap();
        let back: ExportPreset = serde_json::from_str(&json).unwrap();
        assert_eq!(back, preset);
        let settings = back.sheet.settings();
        match &settings.space {
            export::Output::File(p) => {
                assert_eq!(p.path(), path);
                assert_eq!(p.description(), "Adobe RGB (compatible)");
            }
            other => panic!("{other:?}"),
        }
        assert!(settings.space.check().is_ok());
        assert!(settings.describe().contains("Adobe RGB (compatible)"));
        std::fs::remove_file(&path).unwrap();
        let gone = back.sheet.settings();
        assert!(matches!(gone.space, export::Output::Unusable { .. }));
        let err = gone.space.check().unwrap_err().to_string();
        assert!(err.contains("Paper Luster.icc"), "{err}");
        // A whole path is a profile file whatever its name ends in, and
        // refused when it is none; a relative one is a name from
        // another version, never read against the working folder.
        let odd = Sheet {
            space: dir.join("notes").to_string_lossy().into_owned(),
            ..Sheet::default()
        };
        assert!(odd.settings().space.check().is_err());
        let relative = Sheet {
            space: "paper.icc".into(),
            ..Sheet::default()
        };
        assert_eq!(relative.settings().space, Space::Srgb);
        crate::testing::remove_dir_retry(&dir);
    }

    /// A WebP preset keeps its format by name, as a PNG one does, and
    /// its quality, which a lossless format has none of, makes no edit.
    #[test]
    fn a_webp_preset_round_trips() {
        let preset = ExportPreset {
            name: "Web lossless".into(),
            sheet: Sheet {
                format: export::Format::WebP.name().into(),
                ..web()
            },
        };
        let json = serde_json::to_string(&preset).unwrap();
        assert!(json.contains(r#""export_format":"WebP""#), "{json}");
        let back: ExportPreset = serde_json::from_str(&json).unwrap();
        assert_eq!(back, preset);
        assert_eq!(back.sheet.settings().format, export::Format::WebP);
        assert!(
            Sheet {
                quality: 60.0,
                ..back.sheet.clone()
            }
            .same(&back.sheet)
        );
    }

    /// A JPEG XL preset keeps its format by name, and its quality is one
    /// of its choices, as a JPEG's is.
    #[test]
    fn a_jpeg_xl_preset_round_trips() {
        let preset = ExportPreset {
            name: "Archive".into(),
            sheet: Sheet {
                format: export::Format::JpegXl.name().into(),
                quality: 100.0,
                ..web()
            },
        };
        let json = serde_json::to_string(&preset).unwrap();
        assert!(json.contains(r#""export_format":"JPEG XL""#), "{json}");
        let back: ExportPreset = serde_json::from_str(&json).unwrap();
        assert_eq!(back, preset);
        assert_eq!(back.sheet.settings().format, export::Format::JpegXl);
        assert!(
            !Sheet {
                quality: 60.0,
                ..back.sheet.clone()
            }
            .same(&back.sheet)
        );
    }

    /// The 8-bit TIFF keeps its format by name, in a preset as in the
    /// settings file; a build without it reads the name as one from
    /// another version, the default's JPEG.
    #[test]
    fn an_8_bit_tiff_preset_round_trips() {
        let preset = ExportPreset {
            name: "Scan".into(),
            sheet: Sheet {
                format: export::Format::Tiff8.name().into(),
                ..web()
            },
        };
        let json = serde_json::to_string(&preset).unwrap();
        assert!(json.contains(r#""export_format":"TIFF 8-bit""#), "{json}");
        let back: ExportPreset = serde_json::from_str(&json).unwrap();
        assert_eq!(back, preset);
        assert_eq!(back.sheet.settings().format, export::Format::Tiff8);
        let sixteen = Sheet {
            format: export::Format::Tiff.name().into(),
            ..web()
        };
        assert_eq!(sixteen.settings().format, export::Format::Tiff);
    }

    #[test]
    fn a_border_is_asked_for_only_when_on_and_its_width_is_kept_in_range() {
        assert_eq!(Sheet::default().settings().border, None);
        let on = Sheet {
            border: true,
            border_width: 3.0,
            border_color: "Dark grey".into(),
            ..web()
        };
        let b = on.settings().border.expect("a border");
        assert!((b.width - 0.03).abs() < 1e-6);
        assert_eq!(b.color, BorderColor::DarkGrey);
        let wide = Sheet {
            border_width: 80.0,
            border_color: "Purple".into(),
            ..on.clone()
        };
        let b = wide.settings().border.unwrap();
        assert!((b.width - 0.25).abs() < 1e-6);
        assert_eq!(b.color, BorderColor::White);
        let thin = Sheet {
            border_width: 0.0,
            ..on.clone()
        };
        assert!((thin.settings().border.unwrap().width - 0.005).abs() < 1e-6);
        // Its fields with it off change nothing; with it on, they do.
        let off = Sheet {
            border: false,
            ..on.clone()
        };
        assert!(off.same(&Sheet {
            border_width: 12.0,
            border_color: "Black".into(),
            ..off.clone()
        }));
        assert!(!on.same(&off));
        assert!(!on.same(&Sheet {
            border_width: 4.0,
            ..on.clone()
        }));
        assert!(!on.same(&Sheet {
            border_color: "Match".into(),
            ..on.clone()
        }));
    }

    #[test]
    fn a_preset_keeps_its_name_pattern_and_an_older_one_names_as_before() {
        let preset = ExportPreset {
            name: "Numbered".into(),
            sheet: Sheet {
                name: "{date}_{seq:101}".into(),
                ..web()
            },
        };
        let json = serde_json::to_string(&preset).unwrap();
        assert!(
            json.contains(r#""export_name":"{date}_{seq:101}""#),
            "{json}"
        );
        let back: ExportPreset = serde_json::from_str(&json).unwrap();
        assert_eq!(back, preset);
        // A preset or settings file from before names each file as the
        // source is named.
        let old: ExportPreset =
            serde_json::from_str(r#"{"name":"Old","export_format":"PNG"}"#).unwrap();
        assert_eq!(old.sheet.name, NAME);
        // Another pattern writes another file; spaces round it and an
        // empty field do not.
        assert!(!back.sheet.same(&web()));
        for typed in [" {name} ", ""] {
            assert!(
                Sheet {
                    name: typed.into(),
                    ..web()
                }
                .same(&web()),
                "{typed:?}"
            );
        }
    }

    #[test]
    fn a_preset_keeps_its_border_and_an_older_one_has_none() {
        let preset = ExportPreset {
            name: "Framed".into(),
            sheet: Sheet {
                border: true,
                border_width: 7.5,
                border_color: "Light grey".into(),
                ..web()
            },
        };
        let json = serde_json::to_string(&preset).unwrap();
        assert!(json.contains("\"export_border\":true"), "{json}");
        let back: ExportPreset = serde_json::from_str(&json).unwrap();
        assert_eq!(back, preset);
        let b = back.sheet.settings().border.unwrap();
        assert!((b.width - 0.075).abs() < 1e-6);
        assert_eq!(b.color, BorderColor::LightGrey);
        // A preset written before the border reads as one without.
        let old: ExportPreset =
            serde_json::from_str(r#"{"name":"Old","export_format":"PNG","export_mark":"Off"}"#)
                .unwrap();
        assert!(!old.sheet.border);
        assert_eq!(old.sheet.settings().border, None);
        assert_eq!(old.sheet.border_width, 5.0);
    }

    #[test]
    fn only_a_change_that_writes_another_file_is_an_edit() {
        let a = web();
        assert!(a.same(&a.clone()));
        // A custom edge under a named size, the slider a hair off.
        let b = Sheet {
            custom: "999".into(),
            quality: 85.2,
            ..a.clone()
        };
        assert!(a.same(&b));
        // The image path with a text mark, and every mark field with
        // no mark.
        assert!(a.same(&Sheet {
            mark_image: "/elsewhere.png".into(),
            ..a.clone()
        }));
        let off = Sheet {
            mark: MARK_OFF.into(),
            ..a.clone()
        };
        assert!(off.same(&Sheet {
            mark_text: "other".into(),
            mark_size: 3.0,
            ..off.clone()
        }));
        // An enlarging under a size it is not read at; at Full it is.
        let twice = |size: &str| Sheet {
            size: size.into(),
            enlarge: export::Enlarge::X200.name().into(),
            ..a.clone()
        };
        let plain = |size: &str| Sheet {
            enlarge: export::Enlarge::Off.name().into(),
            ..twice(size)
        };
        assert!(plain("2048").same(&twice("2048")));
        assert!(!plain(export::FULL).same(&twice(export::FULL)));
        // What does change the file.
        assert!(!a.same(&Sheet {
            quality: 86.0,
            ..a.clone()
        }));
        assert!(!a.same(&Sheet {
            mark_text: "other".into(),
            ..a.clone()
        }));
        assert!(!a.same(&Sheet {
            mark_position: "Top left".into(),
            ..a.clone()
        }));
        assert!(!a.same(&off));
        // Where it goes, though not a space around the name.
        let sub = Sheet {
            subfolder: "export".into(),
            ..a.clone()
        };
        assert!(!a.same(&sub));
        assert!(sub.same(&Sheet {
            subfolder: " export ".into(),
            ..a.clone()
        }));
        for s in [&a, &sub] {
            assert!(!s.same(&Sheet {
                place: IN_FOLDER.into(),
                ..s.clone()
            }));
        }
    }

    #[test]
    fn a_subfolder_only_goes_down_from_the_frame_s() {
        let with = |typed: &str| {
            Sheet {
                subfolder: typed.into(),
                ..Sheet::default()
            }
            .subfolder()
        };
        assert_eq!(with(""), Ok(None));
        assert_eq!(with("  "), Ok(None));
        assert_eq!(with(" export "), Ok(Some(PathBuf::from("export"))));
        assert_eq!(with("export/web"), Ok(Some(PathBuf::from("export/web"))));
        assert!(with("../export").is_err());
        assert!(with("export/../..").is_err());
        assert!(with("/tmp/export").is_err());
        assert!(with(".").is_err());
        assert_eq!(with("./export/."), Ok(Some(PathBuf::from("export"))));
        // What the labels show is what the export goes by.
        let shown = |typed: &str| Sheet::subfolder_shown(typed);
        assert_eq!(shown(""), (String::new(), String::new()));
        assert_eq!(shown("   "), (String::new(), String::new()));
        assert_eq!(shown(" ./export//web/ ").0, "export/web");
        assert!(shown("../out").0.is_empty() && !shown("../out").1.is_empty());
        assert!(shown(".").0.is_empty() && !shown(".").1.is_empty());
        assert_eq!(Sheet::elide_front("export", 10), "export");
        assert_eq!(
            Sheet::elide_front("exports/for-the-web", 10),
            "\u{2026}r-the-web"
        );
        // A settings file from before the field reads as none.
        let old: Sheet = serde_json::from_str(r#"{"export_format":"PNG"}"#).unwrap();
        assert_eq!(old.subfolder(), Ok(None));
        assert!(old.takes_folder());
    }

    #[test]
    fn a_sheet_from_before_its_place_was_kept_goes_where_it_went() {
        let read = |json: &str| serde_json::from_str::<Sheet>(json).unwrap();
        // With a subfolder, beside each original; with none, the folder.
        let sub = read(r#"{"export_subfolder":"web"}"#);
        assert_eq!(sub.place(), BESIDE);
        let plain = read(r#"{"export_format":"PNG"}"#);
        assert_eq!(plain.place(), IN_FOLDER);
        assert_eq!(Sheet::default().place(), BESIDE, "a new one is beside");
        // The place said is the same sheet, and is what is kept.
        for old in [&sub, &plain] {
            let said = Sheet {
                place: old.place().into(),
                ..old.clone()
            };
            assert!(said.same(old));
            assert_eq!(read(&serde_json::to_string(&said).unwrap()), said);
        }
        // A place from another version is beside each original.
        let other = read(r#"{"export_place":"Elsewhere"}"#);
        assert_eq!(other.place(), BESIDE);
    }

    #[test]
    fn a_subfolder_refuses_name_tokens() {
        let with = |typed: &str| {
            Sheet {
                subfolder: typed.into(),
                ..Sheet::default()
            }
            .subfolder()
        };
        for typed in ["{yyyy}", "a/{name}", "}"] {
            assert_eq!(
                with(typed),
                Err(format!(
                    "the subfolder {typed} holds a token; tokens go in Name"
                ))
            );
        }
        assert_eq!(with("export/web"), Ok(Some(PathBuf::from("export/web"))));
        // The line under the field names the Name field instead of a
        // folder the export would not write to.
        assert_eq!(
            Sheet::subfolder_shown("{yyyy}"),
            (
                String::new(),
                "The subfolder {yyyy} holds a token; tokens go in Name.".into()
            )
        );
    }

    #[test]
    fn presets_save_replace_and_delete_by_name() {
        let mut list = Vec::new();
        assert!(!save_as(&mut list, "  ", &web()));
        assert!(save_as(&mut list, " Web ", &web()));
        assert!(save_as(&mut list, "Print", &Sheet::default()));
        assert_eq!(list.len(), 2);
        assert_eq!(list[0].name, "Web");
        // Saved again under the same name: in its place.
        let smaller = Sheet {
            size: "1024".into(),
            ..web()
        };
        assert!(save_as(&mut list, "Web", &smaller));
        assert_eq!(list.len(), 2);
        assert_eq!(list[0].sheet, smaller);
        assert_eq!(
            find(&list, "web").map(|p| &p.name),
            Some(&"Web".to_string())
        );
        assert!(find(&list, "Nope").is_none());
        // Another case is the same preset: replaced, renamed.
        assert!(exists(&list, "WEB"));
        assert!(save_as(&mut list, "WEB", &web()));
        assert_eq!(list.len(), 2);
        assert_eq!(list[0].name, "WEB");
        assert!(delete(&mut list, "WEB"));
        assert!(!delete(&mut list, "WEB"));
        assert_eq!(list.len(), 1);
        // The picker's None is no name, in any case.
        for none in ["None", "none", " NONE "] {
            assert!(!save_as(&mut list, none, &web()));
        }
        assert_eq!(list.len(), 1);
    }

    #[test]
    fn a_name_is_found_once_or_not_at_all() {
        let named = |n: &str| ExportPreset {
            name: n.into(),
            sheet: Sheet::default(),
        };
        // An older file with a preset called none, and two that differ
        // only in case.
        let list = vec![named("none"), named("Web"), named("web"), named("Print")];
        assert!(find(&list, "None").is_none());
        assert!(find(&list, "none").is_none());
        assert_eq!(find(&list, "Web").unwrap().name, "Web");
        assert_eq!(find(&list, "web").unwrap().name, "web");
        assert_eq!(find(&list, "print").unwrap().name, "Print");
        let err = lookup(&list, "WEB").unwrap_err().to_string();
        assert!(err.contains("Web, web"), "{err}");
        let err = lookup(&list, "Nope").unwrap_err().to_string();
        assert!(
            err.contains("Web, web, Print") && !err.contains("none,"),
            "{err}"
        );
    }
}
