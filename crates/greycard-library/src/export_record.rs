//! An export noted in a frame's sidecar on disk, for a frame no window
//! holds: the headless export's every frame, and one the window has let
//! go of since its export began.

use std::path::Path;

use greycard_edit::{Edit, Exported, HandedOver, Line, Placement, Sidecar};
use greycard_edit_io::on_disk::{
    FrameShape, Fresh, Trouble, file_name, line_never_developed, migrate_from_file,
    read_sidecar_fresh,
};
use greycard_edit_io::xmp;

pub fn not_kept(source: &Path) {
    log::info!(
        "{}: exported or handed over under an edit that is no state of its history \
         (undone and replaced since, or the command line's); not recorded",
        file_name(source)
    );
}

/// The version the export was of is no longer in the sidecar (deleted,
/// or taken out by a join since the set was queued): nothing to record
/// it on.
pub fn no_version(source: &Path, version: Option<&str>) {
    log::warn!(
        "{}: no version {}; not recorded",
        file_name(source),
        version.unwrap_or("(the file's own)")
    );
}

/// A record of a frame: an export made of it, or its raw handed to
/// another app.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Record {
    Export(Exported),
    HandedOver(HandedOver),
}

impl Record {
    /// What it is, for the log.
    pub fn kind(&self) -> &'static str {
        match self {
            Record::Export(_) => "export",
            Record::HandedOver(_) => "hand-over",
        }
    }

    /// Noted on `line`, on the state that is `edit`
    /// (`Line::record_export`, `Line::record_handed`); false when no
    /// state is.
    pub fn note(self, line: &mut Line, edit: &Edit) -> bool {
        match self {
            Record::Export(e) => line.record_export(edit, e),
            Record::HandedOver(h) => line.record_handed(edit, h),
        }
    }
}

/// [`record_on_disk`] of an export.
#[allow(clippy::too_many_arguments)]
pub fn record_export_on_disk(
    source: &Path,
    edit: &Edit,
    version: Option<&str>,
    exported: Exported,
    placement: Placement,
    xmp: bool,
    shape: FrameShape,
    starts: &[Fresh],
) -> bool {
    let record = Record::Export(exported);
    record_on_disk(source, edit, version, record, placement, xmp, shape, starts)
}

/// The window's `record_export` for a frame no window holds: its sidecar read
/// from where it is and brought up to date as an open brings it, the
/// record noted on the state that is `edit`, and written back where
/// `placement` says, the frame's `.xmp` with it when `xmp` asks, as
/// every sidecar write of the window's does (`write_sidecar`); true
/// when it was written. The window's for a frame it has let go of,
/// and the headless `--export`'s for every frame. `shape` says the
/// frame's shape where a state waits on it: the window's mapped header
/// read on its own thread, the unmapped one off it (§724). `starts` is
/// what a raw with no edit starts from by the settings, now and then
/// before, as [`take_seed`] takes them.
#[allow(clippy::too_many_arguments)]
pub fn record_on_disk(
    source: &Path,
    edit: &Edit,
    version: Option<&str>,
    record: Record,
    placement: Placement,
    xmp: bool,
    shape: FrameShape,
    starts: &[Fresh],
) -> bool {
    // Read as an open reads it (`read_sidecar_said`): the `.gcd`, a
    // picture's own default where there is none, and what an `.xmp`
    // beside the frame says that the sidecar has not taken yet. Read
    // without the `.xmp`, the write below would put the `.gcd`'s old
    // rating and turn over whatever another tool wrote there since.
    let (mut sidecar, trouble) = read_sidecar_fresh(
        source,
        starts.first().unwrap_or(&Fresh::default()),
        shape,
        greycard_edit_io::on_disk::Lift::Read,
    );
    if let Some(Trouble::Unreadable(e)) = trouble {
        log::warn!(
            "{}: sidecar: {e}; {} not recorded",
            file_name(source),
            record.kind()
        );
        return false;
    }
    // A newer build's (§724): read, never written, nor its XMP.
    if let Err(e) = sidecar.writable() {
        log::warn!(
            "{}: sidecar: {e}; {} not recorded",
            file_name(source),
            record.kind()
        );
        return false;
    }
    // The edit was rendered from the sidecar as an open leaves it, so
    // an older build's is brought up to date the same way before the
    // two are compared; otherwise a version 3 Original crop is never
    // the state its own export was made from.
    migrate_from_file(&mut sidecar, source, shape);
    // The same seed for a frame the window has let go of, by the rule
    // a load decides it by.
    take_seed(&mut sidecar, source, version, edit, starts);
    let Some(mut line) = sidecar.line_mut(version) else {
        no_version(source, version);
        return false;
    };
    if !line.recorded() {
        // A line nobody developed records no root for an export made
        // with no window: the exports alone, which are no state, so a
        // window developing the frame meanwhile joins it rather
        // than keep this file aside. The window's own export records
        // the root, on the copy it holds.
        if *line.current() != *edit {
            not_kept(source);
            return false;
        }
        let Record::Export(exported) = record else {
            // A hand-over has nothing but a state to be noted on.
            log::info!(
                "{}: handed over with no window holding it, undeveloped; not recorded",
                file_name(source)
            );
            return false;
        };
        line.record_export_of_start(exported);
    } else if !record.note(&mut line, edit) {
        not_kept(source);
        return false;
    }
    if xmp {
        // As `write_sidecar` writes it: the camera's tag and the
        // frame's turns composed, or no orientation when the file
        // will not say its tag.
        let turn = greycard_core::decode::stance_path(source)
            .ok()
            .map(|s| xmp::Turn::new(s.orientation, sidecar.xmp_turn()));
        let taken = || camera_time_of(source);
        let base = sidecar.xmp_base();
        let had = sidecar.xmp.as_ref();
        match xmp::save_merged(source, &sidecar.meta, turn, taken, had, base.as_ref()) {
            Ok(Some((mark, took))) => {
                sidecar.xmp_written(mark, took);
                sidecar.make_owed_turn(|_| None);
            }
            Ok(None) => {}
            Err(e) => xmp::not_written(source, &e),
        }
    }
    // Checked (§233): a window or a second run may have saved the frame
    // since the read above, and the record joins with it rather than go
    // over it.
    match sidecar.save_checked(source, placement, &greycard_edit::sync::Stamp::now()) {
        Ok(_) => true,
        Err(e) => {
            log::warn!("{}: sidecar not saved: {e}", file_name(source));
            false
        }
    }
}

/// Give a frame still waiting on its ISO seed the learned blend its
/// export was rendered with (the worker seeds a set's frame as its
/// first open would), as its start before it holds any state (§724), as
/// the open's own seed is taken (`Outcome::Opened`), so the export's
/// record makes the seeded start its root; true when it took it. Nothing
/// when the two differ in anything else: then the export was not of
/// this state, and the seed waits for the open.
///
/// A frame rendered at another start than the one it was read at (the
/// lens switch or the default preset for new edits chosen otherwise
/// while the export ran) takes the rendered one with its seed: one of
/// `starts`, those the settings gave this run, or the start as read with
/// its lens section the other way. Both are the frame untouched.
pub fn take_seed(
    sidecar: &mut Sidecar,
    source: &Path,
    version: Option<&str>,
    rendered: &Edit,
    starts: &[Fresh],
) -> bool {
    if greycard_core::picture::is_picture_path(source) {
        return false;
    }
    let Some(mut line) = sidecar.line_mut(version) else {
        return false;
    };
    // One seeded already (opened) is at its start as well: its blend is
    // the frame's, so the render's must be the same.
    let waiting = line_never_developed(&line);
    let blend = line.current().noise.learned_strength;
    if line.recorded() || !waiting && blend != rendered.noise.learned_strength {
        return false;
    }
    let mut seeded = line.current().clone();
    seeded.noise.learned_strength = rendered.noise.learned_strength;
    if !waiting && seeded == *rendered {
        return false;
    }
    if seeded != *rendered {
        seeded.lens.enabled = rendered.lens.enabled;
        // Never developed, it was at one start; it is at the other now.
        if seeded != *rendered {
            let given = |f: &Fresh| f.start_like(source, &seeded) == *rendered;
            if !starts.iter().any(given) {
                return false;
            }
            seeded = rendered.clone();
        }
        log::info!(
            "{}: untouched, its start taken as the export was rendered",
            file_name(source)
        );
    }
    // No state to rewrite (§724): the start takes the seed, and the
    // export's record makes it the root.
    line.seed(|e| *e = seeded);
    true
}

/// The file at `path`'s capture time as its camera wrote it, read from
/// the file itself (the EXIF, no samples), in the index's form. For a
/// caller with no window state: an XMP written off the window's thread.
pub fn camera_time_of(path: &Path) -> Option<String> {
    crate::normalize_taken(probe_of(path)?.taken.as_deref()?)
}

/// The file at `path`'s probe, a picture's or a raw's, read from its
/// head: what a caller with no row for it goes by. Slow on a share.
pub fn probe_of(path: &Path) -> Option<greycard_core::decode::Probe> {
    if greycard_core::picture::is_picture_path(path) {
        greycard_core::picture::probe_path(path)
    } else {
        greycard_core::decode::probe_path(path)
    }
    .ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The ISO's seed an export took for a raw's line never opened goes
    /// to that line alone: not to a version at the same default (which
    /// waits for its own open or export), not to one edited apart, and
    /// never to a picture file's.
    #[test]
    fn an_export_s_seed_goes_to_the_line_exported_alone() {
        let raw = Path::new("/shoot/IMG_0001.CR3");
        let mut sidecar = Sidecar::default();
        let copy = sidecar.new_version(None, Some("Copy")).unwrap();
        let apart = sidecar.new_version(None, Some("Apart")).unwrap();
        let mut moved = Edit::default();
        moved.light.exposure = 0.3;
        sidecar.line_mut(Some(&apart)).unwrap().record(moved);
        let mut rendered = Edit::default();
        rendered.noise.learned_strength = 0.42;
        assert!(take_seed(&mut sidecar, raw, None, &rendered, &[]));
        assert_eq!(sidecar.current().noise.learned_strength, 0.42);
        let strength =
            |s: &Sidecar, v: &str| s.line(Some(v)).unwrap().current().noise.learned_strength;
        assert_eq!(
            strength(&sidecar, &copy),
            Edit::default().noise.learned_strength,
            "the copy waits for its own"
        );
        assert_ne!(
            strength(&sidecar, &apart),
            0.42,
            "a line edited apart keeps its own"
        );
        // The copy's own export seeds its line, and the file's own stays.
        assert!(take_seed(&mut sidecar, raw, Some(&copy), &rendered, &[]));
        assert_eq!(strength(&sidecar, &copy), 0.42);
        // A line edited apart is never seeded, whatever was rendered.
        let mut seeded = sidecar.line(Some(&apart)).unwrap().current().clone();
        seeded.noise.learned_strength = 0.9;
        assert!(
            !take_seed(&mut sidecar, raw, Some(&apart), &seeded, &[]),
            "developed already"
        );
        assert_eq!(
            sidecar.current().noise.learned_strength,
            0.42,
            "the file's own as it was"
        );
        assert!(
            !take_seed(&mut sidecar, raw, Some("none"), &rendered, &[]),
            "no such version"
        );
        let mut picture = Sidecar::default();
        assert!(
            !take_seed(
                &mut picture,
                Path::new("/shoot/scan.tif"),
                None,
                &rendered,
                &[]
            ),
            "a picture has no ISO to seed from"
        );
    }

    /// An export rendered at a default preset's start, landing on the
    /// frame once the preset is chosen otherwise: any start the settings
    /// gave this run is the frame untouched, and the picture written is
    /// the one recorded.
    #[test]
    fn an_export_at_a_default_preset_s_start_is_the_frame_untouched() {
        use greycard_edit::{Preset, Section};
        let raw = Path::new("/shoot/IMG_0001.CR3");
        let mut look = Edit::default();
        look.light.tone.contrast = 1.3;
        let preset = Preset::from_edit("Soft", &look, &[Section::Light]);
        let (before, now) = (Fresh::with_preset(true, &preset), Fresh::default());
        let mut rendered = before.start(raw).clone();
        rendered.noise.learned_strength = 0.42;
        let read = || greycard_edit_io::on_disk::fresh_sidecar(raw, &now);
        let mut sidecar = read();
        let starts = [now.clone(), before.clone()];
        assert!(take_seed(&mut sidecar, raw, None, &rendered, &starts));
        assert_eq!(*sidecar.current(), rendered);
        assert!(!crate::develop_marks(&sidecar, raw, None).0);
        let mut unknown = read();
        assert!(!take_seed(
            &mut unknown,
            raw,
            None,
            &rendered,
            std::slice::from_ref(&now)
        ));
        assert_eq!(unknown.current(), now.start(raw));
        // One opened, its seed taken, and the preset chosen otherwise
        // while the export ran.
        let mut opened = read();
        opened.line.seed(|e| e.noise.learned_strength = 0.42);
        let was = opened.clone();
        assert!(take_seed(&mut opened, raw, None, &rendered, &starts));
        assert_eq!(*opened.current(), rendered);
        assert!(!crate::develop_marks(&opened, raw, None).0);
        // Another blend is not that frame's export.
        let mut other = was;
        let mut apart = rendered.clone();
        apart.noise.learned_strength = 0.6;
        assert!(!take_seed(&mut other, raw, None, &apart, &starts));
    }

    /// A raw read at the default and exported from the window at the
    /// default with the lens section off, which a new edit starts at
    /// with lens corrections off for new edits, is the frame untouched
    /// both ways: it takes the rendered state, and is still not edited.
    /// Anything else apart, it is not the state exported.
    #[test]
    fn an_export_at_a_new_edit_without_lens_is_recorded_on_the_default() {
        let raw = Path::new("/shoot/IMG_0001.CR3");
        let mut rendered = Edit::raw_without_lens();
        rendered.noise.learned_strength = 0.42;
        let mut sidecar = Sidecar::default();
        assert!(take_seed(&mut sidecar, raw, None, &rendered, &[]));
        assert_eq!(*sidecar.current(), rendered);
        assert!(crate::is_untouched(sidecar.current(), None, raw, None));
        assert!(!crate::develop_marks(&sidecar, raw, None).0);
        let mut moved = rendered.clone();
        moved.light.exposure = 0.3;
        let mut sidecar = Sidecar::default();
        assert!(!take_seed(&mut sidecar, raw, None, &moved, &[]));
        assert_eq!(*sidecar.current(), Edit::default());
    }

    /// The export record of a frame the window let go of reads its
    /// sidecar with the reader's own shape (§724): the window's mapped
    /// An export of a frame a newer greycard made (§724) is not recorded:
    /// its sidecar is read-only, and neither it nor an XMP is written.
    #[test]
    fn an_export_of_a_newer_build_s_frame_is_not_recorded() {
        let dir =
            std::env::temp_dir().join(format!("greycard-record-newer-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let raw = dir.join("IMG_0000.CR3");
        std::fs::write(&raw, b"not a raw").unwrap();
        let path = Sidecar::path_for(&raw);
        let newer = r#"{"floors": {"read": 10, "write": NEWER}, "current": {"version": NEWER, "light": {"exposure": 0.5}}}"#
            .replace("NEWER", &(greycard_edit::Floors::KNOWN + 1).to_string());
        std::fs::write(&path, &newer).unwrap();
        let shown = Sidecar::load_as_file(&raw)
            .unwrap()
            .unwrap()
            .current()
            .clone();
        let exported = Exported {
            file: "/out/IMG_0000.jpg".into(),
            preset: None,
            at: 1_700_000_000,
            fingerprint: None,
            bytes: None,
            hash: None,
        };
        assert!(!record_export_on_disk(
            &raw,
            &shown,
            None,
            exported,
            Placement::Beside,
            true,
            |_, _| None,
            &[],
        ));
        assert_eq!(std::fs::read_to_string(&path).unwrap(), newer);
        assert!(greycard_edit_io::xmp::paths_of(&raw).is_empty(), "no XMP");
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// An export of a raw its camera rated 3 and with no `.gcd`: the
    /// first `.gcd`, written by the export's record, has the stars.
    #[test]
    fn an_export_s_record_writes_the_camera_s_stars_in_the_first_gcd() {
        use crate::fixture::{Rated, camera_packet, write_rated_dng};
        let dir =
            std::env::temp_dir().join(format!("greycard-record-stars-{}", std::process::id()));
        greycard_core::testing::remove_dir_retry(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let raw = dir.join("IMG_0001.dng");
        let three = camera_packet("3");
        let rated = Rated {
            packet: Some(&three),
            tag: None,
        };
        write_rated_dng(&raw, (320, 240), &rated);
        let exported = Exported {
            file: "/out/IMG_0001.jpg".into(),
            preset: None,
            at: 1_700_000_000,
            fingerprint: None,
            bytes: None,
            hash: None,
        };
        let recorded = record_export_on_disk(
            &raw,
            &Edit::default(),
            None,
            exported,
            Placement::Beside,
            false,
            |_, _| None,
            &[],
        );
        let rating = Sidecar::load_as_file(&raw)
            .ok()
            .flatten()
            .map(|s| s.meta.rating);
        greycard_core::testing::remove_dir_retry(&dir);
        assert!(recorded);
        assert_eq!(rating, Some(3), "the first .gcd has the camera's stars");
    }

    /// The command line's export of a frame a window has open, the
    /// window's slider moved since: the window's next save joins the
    /// export's record, and keeps no copy aside.
    #[test]
    fn an_export_on_disk_joins_the_window_s_next_save() {
        let dir =
            std::env::temp_dir().join(format!("greycard-record-window-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let raw = dir.join("IMG_0000.CR3");
        std::fs::write(&raw, b"not a raw").unwrap();
        let mut first = Edit::default();
        first.light.exposure = 0.25;
        let mut s = Sidecar::default();
        s.record(first);
        s.save(&raw).unwrap();
        let mut window = Sidecar::load_as_file(&raw).unwrap().unwrap();
        let shown = window.current().clone();
        let exported = Exported {
            file: "/out/IMG_0000.jpg".into(),
            preset: None,
            at: 1_700_000_000,
            fingerprint: None,
            bytes: None,
            hash: None,
        };
        assert!(record_export_on_disk(
            &raw,
            &shown,
            None,
            exported.clone(),
            Placement::Beside,
            false,
            |_, _| None,
            &[],
        ));
        let mut moved = shown.clone();
        moved.light.exposure = 0.5;
        window.record(moved);
        let stamp = greycard_edit::sync::Stamp::now();
        let checked = window.save_checked(&raw, Placement::Beside, &stamp);
        assert_eq!(checked.unwrap(), greycard_edit::Checked::Joined);
        let back = Sidecar::load_as_file(&raw).unwrap().unwrap();
        assert_eq!(back.current().light.exposure, 0.5);
        assert_eq!(back.history.last().unwrap().exports, [exported]);
        assert!(greycard_edit::asides_of(&Sidecar::path_for(&raw)).is_empty());
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// The command line's export of a frame nobody developed, a window
    /// holding it at its start: the record is the frame's exports alone,
    /// no state, so when the window develops the frame and saves,
    /// the record joins it and no copy is kept aside.
    #[test]
    fn an_export_of_an_untouched_frame_joins_the_window_s_first_edit() {
        let dir =
            std::env::temp_dir().join(format!("greycard-record-untouched-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let raw = dir.join("IMG_0000.CR3");
        std::fs::write(&raw, b"not a raw").unwrap();
        let fresh = greycard_edit_io::on_disk::Fresh::default();
        let mut window = greycard_edit_io::on_disk::fresh_sidecar(&raw, &fresh);
        let shown = window.current().clone();
        let exported = Exported {
            file: "/out/IMG_0000.jpg".into(),
            preset: None,
            at: 1_700_000_000,
            fingerprint: None,
            bytes: None,
            hash: None,
        };
        assert!(record_export_on_disk(
            &raw,
            &shown,
            None,
            exported.clone(),
            Placement::Beside,
            false,
            |_, _| None,
            &[],
        ));
        let on_disk = Sidecar::load_as_file(&raw).unwrap().unwrap();
        assert!(!on_disk.line.recorded(), "no root recorded");
        assert_eq!(on_disk.line.last_export.as_ref(), Some(&exported));
        let mut moved = shown.clone();
        moved.light.exposure = 0.5;
        window.record(moved);
        let stamp = greycard_edit::sync::Stamp::now();
        let checked = window.save_checked(&raw, Placement::Beside, &stamp);
        assert_eq!(checked.unwrap(), greycard_edit::Checked::Joined);
        let back = Sidecar::load_as_file(&raw).unwrap().unwrap();
        assert_eq!(back.current().light.exposure, 0.5);
        assert_eq!(back.line.last_export.as_ref(), Some(&exported));
        assert_eq!(back.history[0].exports, [exported], "on the start");
        assert!(greycard_edit::asides_of(&Sidecar::path_for(&raw)).is_empty());
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// Exports of a frame nobody developed, with no window: the last to
    /// each file is kept, one an earlier build left as the last export
    /// alone among them, and a run again adds none.
    #[test]
    fn an_untouched_frame_keeps_the_last_export_of_each_file() {
        let dir = std::env::temp_dir().join(format!("greycard-record-each-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let raw = dir.join("IMG_0000.CR3");
        std::fs::write(&raw, b"not a raw").unwrap();
        let fresh = greycard_edit_io::on_disk::Fresh::default();
        let mut start = greycard_edit_io::on_disk::fresh_sidecar(&raw, &fresh);
        let shown = start.current().clone();
        let export = |file: &str, at: u64| Exported {
            file: file.into(),
            preset: None,
            at,
            fingerprint: None,
            bytes: Some(at),
            hash: Some(format!("h{at}")),
        };
        start.line_mut(None).unwrap().last_export = Some(export("/s/IMG_0000.tif", 1));
        start.save(&raw).unwrap();
        for (file, at) in [
            ("/s/IMG_0000.jpg", 2),
            ("/s/IMG_0000.png", 3),
            ("/out/IMG_0000.jpg", 4),
            ("/s/IMG_0000.jpg", 5),
            ("/s/IMG_0000.png", 6),
        ] {
            assert!(record_export_on_disk(
                &raw,
                &shown,
                None,
                export(file, at),
                Placement::Beside,
                false,
                |_, _| None,
                &[],
            ));
        }
        let back = Sidecar::load_as_file(&raw).unwrap().unwrap();
        assert!(!back.line.recorded(), "no root recorded");
        let kept: Vec<(&str, u64)> = back
            .current_exports
            .iter()
            .map(|e| (e.file.as_str(), e.at))
            .collect();
        assert_eq!(
            kept,
            [
                ("/s/IMG_0000.tif", 1),
                ("/out/IMG_0000.jpg", 4),
                ("/s/IMG_0000.jpg", 5),
                ("/s/IMG_0000.png", 6),
            ]
        );
        assert_eq!(back.line.last_export.as_ref().map(|e| e.at), Some(6));
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// header read on its thread, never the unmapped one, which takes a
    /// raw whole. A waiting state is measured by it, and the export is
    /// noted on the state as measured.
    #[test]
    fn an_export_record_measures_with_the_reader_s_shape() {
        use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
        static ASKED: AtomicUsize = AtomicUsize::new(0);
        fn counted(frame: &Path, turn: u8) -> Option<f32> {
            ASKED.fetch_add(1, Relaxed);
            let (w, h) = greycard_core::decode::stance_path(frame)
                .ok()?
                .shown_size(turn % 4)?;
            Some(w as f32 / h as f32)
        }
        let dir =
            std::env::temp_dir().join(format!("greycard-record-shape-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let raw = dir.join("IMG_0000.tif");
        crate::fixture::write_frame_of(&raw, &crate::fixture::R5, 6, 4, &[0; 6 * 4 * 3]);
        let mut placed = Edit::default();
        placed
            .retouch
            .patches
            .push(greycard_edit::retouch::Patch::default());
        let mut s = Sidecar::default();
        s.record(placed);
        assert!(s.turn_by(1, Some(1.5)).is_some());
        let shown = s.current().clone();
        s.shape = None;
        s.save(&raw).unwrap();
        let exported = Exported {
            file: "/out/IMG_0000.jpg".into(),
            preset: None,
            at: 1_700_000_000,
            fingerprint: None,
            bytes: None,
            hash: None,
        };
        assert!(record_export_on_disk(
            &raw,
            &shown,
            None,
            exported,
            Placement::Beside,
            false,
            counted,
            &[],
        ));
        assert!(ASKED.load(Relaxed) > 0, "the reader's shape asked");
        let back = Sidecar::load_as_file(&raw).unwrap().unwrap();
        assert_eq!(back.current_exports.len(), 1, "noted on the state");
        greycard_core::testing::remove_dir_retry(&dir);
    }
}
