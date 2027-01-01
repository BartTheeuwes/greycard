//! Pure logic for the top bar's Export menu: quick export presets,
//! preset ordering/pruning, and row subtitle formatting.
//!
//! Window wiring and export dispatch live in `panel::export_menu`.

use std::path::Path;

use crate::sheet::{self, ExportPreset, Sheet};
use crate::tr;
use greycard_render::export::{Output, Settings, Space};

/// Maximum number of presets shown directly in the menu before overflowing
/// into "More presets".
pub const LISTED: usize = 3;

/// Maximum number of recently used preset names kept in settings.
pub const RECENT: usize = 10;

/// Small JPEG quick export: [`full`] with a 2048 px long edge.
pub fn small() -> Sheet {
    Sheet {
        size: "2048".into(),
        ..full()
    }
}

/// Full-size JPEG quick export: default sheet (JPEG quality 92, original size),
/// into the folder asked for.
pub fn full() -> Sheet {
    Sheet {
        place: sheet::IN_FOLDER.into(),
        ..Sheet::default()
    }
}

/// Move `name` to the front of `recent` (deduplicating case-insensitively)
/// and truncate to [`RECENT`].
pub fn used(recent: &mut Vec<String>, name: &str) {
    let lower = name.to_lowercase();
    recent.retain(|n| n.to_lowercase() != lower);
    recent.insert(0, name.to_string());
    recent.truncate(RECENT);
}

/// Filter `recent` to names that still match an existing preset, normalizing
/// each entry to the preset's current casing and dropping duplicates.
pub fn pruned(recent: &[String], presets: &[ExportPreset]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for name in recent {
        if let Some(p) = sheet::find(presets, name)
            && !out.contains(&p.name)
        {
            out.push(p.name.clone());
        }
    }
    out
}

/// Split `presets` into `(top_level, more)` for the Export menu.
///
/// `top_level` contains up to [`LISTED`] presets: recently used ones first,
/// filled with remaining presets sorted alphabetically. `more` contains the
/// rest, sorted alphabetically. Reserved picker names (e.g. "None") are omitted.
pub fn listed<'a>(
    presets: &'a [ExportPreset],
    recent: &[String],
) -> (Vec<&'a ExportPreset>, Vec<&'a ExportPreset>) {
    let mut first: Vec<&ExportPreset> = pruned(recent, presets)
        .iter()
        .filter_map(|n| sheet::find(presets, n))
        .take(LISTED)
        .collect();
    let mut others: Vec<&ExportPreset> = presets
        .iter()
        .filter(|p| !sheet::reserved(&p.name))
        .filter(|p| !first.iter().any(|f| f.name == p.name))
        .collect();
    others.sort_by(|a, b| {
        a.name
            .to_lowercase()
            .cmp(&b.name.to_lowercase())
            .then_with(|| a.name.cmp(&b.name))
    });
    let fill = LISTED.saturating_sub(first.len()).min(others.len());
    first.extend(others.drain(..fill));
    (first, others)
}

/// Format string, with quality where the format has one (e.g. "JPEG, quality 92", "TIFF 16-bit").
fn format_said(settings: &Settings) -> String {
    if settings.format.has_quality() {
        tr!(
            // Export menu: format and quality
            "{format}, quality {quality}",
            format = settings.format.name(),
            quality = settings.quality
        )
    } else {
        settings.format.name().to_string()
    }
}

/// Size label where the sheet asks for one ("2048 px", or "Enlarged
/// 2x"), or `None` for original size.
fn edge_said(settings: &Settings) -> Option<String> {
    if settings.enlarges() {
        // Export menu: an export made larger than the picture, by 1.25x, 1.5x, or 2x
        return Some(tr!("Enlarged {}", settings.enlarge.name()));
    }
    settings.long_edge.map(|n| tr!("{n} px", n = n))
}

/// Destination label beside each original, in a subfolder when there is
/// one ("{sub}, next to each original").
pub fn beside_said(sub: Option<&Path>) -> String {
    match sub {
        // Export menu: subfolder destination next to each original
        Some(sub) => tr!("{}, next to each original", sub.display()),
        // Export menu: destination next to each original
        None => tr!("Beside each original"),
    }
}

/// Format and size summary for a sheet (e.g. "JPEG, quality 92 · 2048 px"
/// or "JPEG, quality 92 · Full size").
pub fn format_and_size(sheet: &Sheet) -> String {
    let settings = sheet.settings();
    let size = edge_said(&settings).unwrap_or_else(|| {
        // Export menu: original/unresized output
        tr!("Full size")
    });
    format!("{} · {size}", format_said(&settings))
}

/// Full subtitle line for a quick export or preset: format, size, optional
/// non-sRGB color space, Watermark, and Border.
pub fn line(sheet: &Sheet) -> String {
    let settings = sheet.settings();
    let mut parts = vec![format_and_size(sheet)];
    if !matches!(settings.space, Output::Space(Space::Srgb)) {
        parts.push(settings.space.name().into_owned());
    }
    if settings.watermark.is_some() {
        parts.push(tr!("Watermark"));
    }
    if settings.border.is_some() {
        parts.push(tr!("Border"));
    }
    parts.join(" · ")
}

/// Destination text for `sheet`, or `None` if it exports right into the
/// folder asked for.
pub fn place(sheet: &Sheet) -> Option<String> {
    let sub = sheet.subfolder().ok().flatten();
    if !sheet.takes_folder() {
        return Some(beside_said(sub.as_deref()));
    }
    // Export menu: subfolder destination inside the folder chosen
    sub.map(|sub| tr!("{}, in the Output folder", sub.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn preset(name: &str) -> ExportPreset {
        ExportPreset {
            name: name.into(),
            sheet: Sheet::default(),
        }
    }

    fn names(list: &[&ExportPreset]) -> Vec<String> {
        list.iter().map(|p| p.name.clone()).collect()
    }

    #[test]
    fn quick_exports_match_defaults_at_two_sizes() {
        assert_eq!(line(&small()), "JPEG, quality 92 · 2048 px");
        assert_eq!(line(&full()), "JPEG, quality 92 · Full size");
        let large = Sheet {
            enlarge: "2x".into(),
            ..full()
        };
        assert_eq!(line(&large), "JPEG, quality 92 · Enlarged 2x");
        let jxl = Sheet {
            format: "JPEG XL".into(),
            ..full()
        };
        assert_eq!(line(&jxl), "JPEG XL, quality 92 · Full size");
        assert_eq!(
            small(),
            Sheet {
                size: "2048".into(),
                ..full()
            }
        );
    }

    /// The size line names an enlarged export in the window's
    /// language.
    #[test]
    fn an_enlarged_export_reads_in_the_window_language() {
        struct Hold;
        impl Drop for Hold {
            fn drop(&mut self) {
                crate::i18n::select_on_this_thread(None);
            }
        }
        let _hold = Hold;
        crate::i18n::select_on_this_thread(Some("zh_TW"));
        let large = Sheet {
            enlarge: "2x".into(),
            ..full()
        };
        assert_eq!(line(&large), "JPEG，品質 92 · 放大 2x");
    }

    #[test]
    fn preset_line_includes_space_watermark_and_border() {
        let archive = Sheet {
            format: "TIFF 16-bit".into(),
            space: "Adobe RGB".into(),
            ..Sheet::default()
        };
        assert_eq!(line(&archive), "TIFF 16-bit · Full size · Adobe RGB");
        let web = Sheet {
            size: "2048".into(),
            mark: sheet::MARK_TEXT.into(),
            mark_text: "me".into(),
            border: true,
            ..Sheet::default()
        };
        assert_eq!(
            line(&web),
            "JPEG, quality 92 · 2048 px · Watermark · Border"
        );
        assert_eq!(format_and_size(&web), "JPEG, quality 92 · 2048 px");
        let custom = Sheet {
            size: "Custom".into(),
            custom: "1080".into(),
            quality: 90.0,
            ..Sheet::default()
        };
        assert_eq!(line(&custom), "JPEG, quality 90 · 1080 px");
        assert_eq!(place(&full()), None);
        assert_eq!(place(&web).as_deref(), Some("Beside each original"));
        let proofs = Sheet {
            subfolder: " proofs ".into(),
            ..Sheet::default()
        };
        assert_eq!(
            place(&proofs).as_deref(),
            Some("proofs, next to each original")
        );
        let inside = Sheet {
            place: sheet::IN_FOLDER.into(),
            ..proofs
        };
        assert_eq!(
            place(&inside).as_deref(),
            Some("proofs, in the Output folder")
        );
    }

    #[test]
    fn presets_listed_recent_first_then_alphabetically() {
        assert_eq!(listed(&[], &[]), (Vec::new(), Vec::new()));
        let two = [preset("Web"), preset("Archive")];
        let (first, more) = listed(&two, &[]);
        assert_eq!(names(&first), ["Archive", "Web"]);
        assert!(more.is_empty());
        let five = [
            preset("Web 2048"),
            preset("print"),
            preset("Archive"),
            preset("Instagram"),
            preset("Client proofs"),
            // Never listed: the picker's None in another case.
            preset("none"),
        ];
        let (first, more) = listed(&five, &[]);
        assert_eq!(names(&first), ["Archive", "Client proofs", "Instagram"]);
        assert_eq!(names(&more), ["print", "Web 2048"]);
        let recent = vec!["print".to_string(), "Web 2048".to_string()];
        let (first, more) = listed(&five, &recent);
        assert_eq!(names(&first), ["print", "Web 2048", "Archive"]);
        assert_eq!(names(&more), ["Client proofs", "Instagram"]);
        // More used than are listed: the three latest.
        let recent: Vec<String> = ["Instagram", "Archive", "print", "Web 2048"]
            .map(String::from)
            .to_vec();
        let (first, more) = listed(&five, &recent);
        assert_eq!(names(&first), ["Instagram", "Archive", "print"]);
        assert_eq!(names(&more), ["Client proofs", "Web 2048"]);
    }

    #[test]
    fn recent_list_deduplicates_and_prunes_deleted() {
        let mut recent = Vec::new();
        used(&mut recent, "Web");
        used(&mut recent, "Print");
        used(&mut recent, "web");
        assert_eq!(recent, ["web", "Print"]);
        used(&mut recent, "Web");
        assert_eq!(recent, ["Web", "Print"]);
        for i in 0..RECENT + 2 {
            used(&mut recent, &format!("p{i}"));
        }
        assert_eq!(recent.len(), RECENT);
        let presets = [preset("Web"), preset("Archive")];
        let recent: Vec<String> = ["Gone", "web", "Web", "Archive"].map(String::from).to_vec();
        assert_eq!(pruned(&recent, &presets), ["Web", "Archive"]);
        let (first, _) = listed(&presets, &recent);
        assert_eq!(names(&first), ["Web", "Archive"]);
    }
}
