//! The export sheet's Name: each frame's file name, without its
//! extension, from the pattern, the tokens filled from the frame.
//!
//! `{name}` and `{seq}` need nothing but the frame's place; the date
//! tokens and `{camera}` need the frame's [`Shot`], which the window takes
//! from the library's index and reads from the file only for a frame
//! the index has no row for ([`read_shot`]). `{title}` is the sidecar's,
//! which the caller has, and `{folder}` the frame's folder under its
//! library root ([`folder_of`]). The pattern `{name}`
//! names each file exactly as its source is named, as exports always
//! were.

use crate::naming::{self, Day, EXPORT_TOKENS, Fields, PatternError};
use crate::sheet::NAME;
use greycard_library::Roots;
use std::path::{Path, PathBuf};

/// What the date tokens and `{camera}` fill from: the camera's own capture
/// time, in EXIF's or the index's form, and the camera as the panel
/// names it (make and model, the make not said twice).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Shot {
    pub taken: Option<String>,
    pub milliseconds: Option<u16>,
    pub camera: String,
}

/// One frame of an export as its name is made: its file, and what the
/// pattern needs of it, each left at its default when it needs none.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Frame {
    pub source: PathBuf,
    /// For a pattern that [`wants_shot`].
    pub shot: Option<Shot>,
    /// The shift of its capture time (`Meta::time_shift`), in seconds.
    pub shift: i64,
    /// `Meta::title`, for a pattern that [`wants_title`]; empty when it
    /// has none.
    pub title: String,
    /// [`folder_of`] it, for a pattern that [`wants_folder`].
    pub folder: String,
}

/// Whether the pattern needs a frame's [`Shot`].
pub fn wants_shot(pattern: &str) -> bool {
    wants_date(pattern) || pattern.contains("{camera")
}

/// Whether the pattern needs a frame's capture day, and so its shift.
pub fn wants_date(pattern: &str) -> bool {
    pattern.contains("{date")
        || [
            "{yyyy}", "{mm}", "{dd}", "{hours}", "{mins}", "{secs}", "{ms}",
        ]
        .iter()
        .any(|token| pattern.contains(token))
}

/// Whether the pattern needs a frame's title.
pub fn wants_title(pattern: &str) -> bool {
    pattern.contains("{title}")
}

/// Whether the pattern needs a frame's folder.
pub fn wants_folder(pattern: &str) -> bool {
    pattern.contains("{folder}")
}

/// What `{folder}` is for the frames in `dir`: its levels under the
/// library root it is in, joined by `/`, and nothing for the root
/// itself. For a folder under no root, its own name, so that frames of
/// two such folders are not sent to one. `dir` is canonical, as the
/// roots are; the disk is not asked.
pub fn folder_of(roots: &Roots, dir: &Path) -> String {
    match roots.root_of(dir) {
        Some(root) => naming::levels_under(root, dir).unwrap_or_default(),
        None => dir
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default(),
    }
}

/// A frame's [`Shot`] from the file itself, for one the index has no
/// row for: a raw's metadata from the pieces of the file it is in (a
/// few hundred kilobytes, not the file), a picture's from its header.
/// A file that will not read has none, and its day is the file's.
pub fn read_shot(path: &Path) -> Shot {
    let read = std::panic::catch_unwind(|| {
        if greycard_core::picture::is_picture_path(path) {
            greycard_core::picture::probe_path(path)
        } else {
            greycard_core::decode::index_read_path(path).map(|(probe, ..)| probe)
        }
    });
    match read {
        Ok(Ok(p)) => Shot {
            taken: p.taken,
            milliseconds: p.milliseconds,
            camera: greycard_core::raw::camera_name(&p.make, &p.model),
        },
        Ok(Err(e)) => {
            tracing::warn!("export name: reading {}: {e}", path.display());
            Shot::default()
        }
        Err(_) => {
            tracing::warn!("export name: reading {} panicked", path.display());
            Shot::default()
        }
    }
}

/// What a pattern fills from one frame, the `seq`th of the export. The
/// day is the capture time moved by the shift, as the export's own
/// dates are; with none, the day the file was last written, and with
/// no file either, today.
fn fields(frame: &Frame, seq: usize) -> Fields {
    let Frame {
        source,
        shot,
        shift,
        title,
        folder,
    } = frame;
    let name = source
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    let Some(shot) = shot else {
        let day = Day {
            year: 1970,
            month: 1,
            day: 1,
            hour: 0,
            minute: 0,
            second: 0,
        };
        return Fields {
            day,
            milliseconds: 0,
            name,
            camera: String::new(),
            seq,
            total: 0,
            date_seq: 1,
            folder: folder.clone(),
            title: title.clone(),
        };
    };
    let taken = shot
        .taken
        .as_deref()
        .and_then(|t| greycard_core::exif::shifted(t, *shift))
        .and_then(|t| Day::from_exif(&t));
    let day = taken.unwrap_or_else(|| modified_day(source));
    Fields {
        day,
        milliseconds: if taken.is_some() {
            shot.milliseconds.unwrap_or(0)
        } else {
            0
        },
        name,
        camera: shot.camera.clone(),
        seq,
        total: 0,
        date_seq: 1,
        folder: folder.clone(),
        title: title.clone(),
    }
}

/// The local day and time a file was last written: what a card's
/// clock stamped it with, near enough, when the EXIF says nothing. On
/// a FAT card the time is stored without a zone and read through the
/// mount's idea of one, so a frame taken near midnight can land on
/// the day either side.
pub fn modified_day(file: &Path) -> Day {
    use chrono::{Datelike, Timelike};
    let when = std::fs::metadata(file)
        .and_then(|m| m.modified())
        .unwrap_or_else(|_| std::time::SystemTime::now());
    let local: chrono::DateTime<chrono::Local> = when.into();
    Day {
        year: local.year(),
        month: local.month(),
        day: local.day(),
        hour: local.hour(),
        minute: local.minute(),
        second: local.second(),
    }
}

/// The pattern as the export reads it: blank is `{name}`.
fn read(pattern: &str) -> &str {
    match pattern.trim() {
        "" => NAME,
        p => p,
    }
}

/// The frame's stem when the pattern names it no other way.
fn own(source: &Path) -> String {
    source
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "export".into())
}

/// The stem of `frame`, the `seq`th of `count` frames, from
/// `pattern`; the error when the pattern makes none.
pub fn stem(
    pattern: &str,
    frame: &Frame,
    seq: usize,
    count: usize,
) -> Result<String, PatternError> {
    let pattern = read(pattern);
    if pattern == NAME {
        return Ok(own(&frame.source));
    }
    naming::export_stem(pattern, &fields(frame, seq), count)
}

/// Each frame's stem from `pattern`, in the set's order: `{seq}` is
/// the frame's place in it. A frame the pattern makes no name for is
/// named as its source is, and the first reason is handed back for
/// the log.
pub fn stems(pattern: &str, frames: &[Frame]) -> (Vec<String>, Option<String>) {
    let mut problem = None;
    let stems = frames
        .iter()
        .enumerate()
        .map(|(i, frame)| {
            stem(pattern, frame, i + 1, frames.len()).unwrap_or_else(|e| {
                problem.get_or_insert_with(|| said(pattern, &e));
                own(&frame.source)
            })
        })
        .collect();
    (stems, problem)
}

/// Whether the pattern itself is refused: an unknown or unclosed
/// token, or nothing a file can be named, whatever the frame.
pub fn refused(pattern: &str) -> bool {
    let sample = Fields {
        day: Day {
            year: 2026,
            month: 1,
            day: 1,
            hour: 0,
            minute: 0,
            second: 0,
        },
        milliseconds: 0,
        name: "IMG_0001".into(),
        camera: "Camera".into(),
        seq: 1,
        total: 0,
        date_seq: 1,
        folder: "Folder".into(),
        title: "Title".into(),
    };
    naming::export_stem(read(pattern), &sample, 1).is_err()
}

/// The log's line for a pattern that names no file.
fn said(pattern: &str, e: &PatternError) -> String {
    let why = match e {
        PatternError::Unknown(t) => {
            format!("{{{t}}} is not a token; {}", EXPORT_TOKENS.join(" "))
        }
        e => e.to_string(),
    };
    format!("export name {pattern}: {why}; named as {NAME} instead")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(source: impl Into<PathBuf>, shot: Option<Shot>, shift: i64, title: &str) -> Frame {
        Frame {
            source: source.into(),
            shot,
            shift,
            title: title.into(),
            folder: String::new(),
        }
    }

    /// [`super::stem`] of a frame with no folder.
    fn stem(
        pattern: &str,
        source: &Path,
        shot: Option<&Shot>,
        shift: i64,
        title: &str,
        seq: usize,
        count: usize,
    ) -> Result<String, PatternError> {
        let frame = frame(source, shot.cloned(), shift, title);
        super::stem(pattern, &frame, seq, count)
    }

    #[test]
    fn name_is_the_source_s_own_and_reads_nothing() {
        // A file that is not there: nothing is read for these tokens.
        let p = Path::new("/nowhere/IMG_0042.CR3");
        assert_eq!(stem("{name}", p, None, 0, "", 1, 1).unwrap(), "IMG_0042");
        assert_eq!(stem("  ", p, None, 0, "", 1, 1).unwrap(), "IMG_0042");
        assert_eq!(
            stem("trip {seq:101}-{name}", p, None, 0, "", 3, 12).unwrap(),
            "trip 103-IMG_0042"
        );
        assert!(!wants_shot("trip {seq:101}-{name}"));
        assert!(wants_shot("{camera}") && !wants_date("{camera}"));
        assert!(wants_date("{date:%Y}"));
        // `{name}` alone keeps a name `safe` would change.
        let odd = Path::new("/nowhere/.CON.CR3");
        assert_eq!(stem("{name}", odd, None, 0, "", 1, 1).unwrap(), ".CON");
    }

    #[test]
    fn time_tokens_use_the_shifted_capture_time() {
        let p = Path::new("/nowhere/IMG.CR3");
        let shot = Shot {
            taken: Some("2026:12:31 23:59:59".into()),
            milliseconds: Some(7),
            camera: String::new(),
        };
        let pattern = "{yyyy}{mm}{dd}-{hours}{mins}{secs}-{ms}";
        for token in ["{hours}", "{mins}", "{secs}", "{ms}"] {
            assert!(wants_date(token), "{token} needs the shifted capture time");
            assert!(!refused(token), "{token} should be accepted");
        }
        assert_eq!(
            stem(pattern, p, Some(&shot), 2, "", 1, 1).unwrap(),
            "20270101-000001-007"
        );
    }

    /// The day is the capture time moved by the shift, in either
    /// spelling; with none, the file's day, and with no file, today's.
    #[test]
    fn the_date_is_the_shifted_capture_day_else_the_file_s() {
        let p = Path::new("/nowhere/IMG_0042.CR3");
        let shot = Shot {
            taken: Some("2026:10:30 23:30:00".into()),
            milliseconds: None,
            camera: "Canon EOS R5".into(),
        };
        let at = |shot: &Shot, shift| stem("{date} {camera}", p, Some(shot), shift, "", 1, 1);
        assert_eq!(at(&shot, 0).unwrap(), "2026-10-30 Canon EOS R5");
        assert_eq!(at(&shot, 3600).unwrap(), "2026-10-31 Canon EOS R5");
        let indexed = Shot {
            taken: Some("2026-10-30 23:30:00".into()),
            ..shot.clone()
        };
        assert_eq!(at(&indexed, 3600).unwrap(), "2026-10-31 Canon EOS R5");
        let today = modified_day(p);
        let none = Shot::default();
        assert_eq!(
            stem("{date}", p, Some(&none), 0, "", 1, 1).unwrap(),
            format!("{:04}-{:02}-{:02}", today.year, today.month, today.day)
        );
    }

    #[test]
    fn date_parts_name_each_frames_shifted_capture_day() {
        let pattern = "{yyyy}/{mm}/{yyyy}-{mm}-{dd}-{name}";
        for token in ["{yyyy}", "{mm}", "{dd}"] {
            assert!(wants_date(token), "{token} needs the capture day");
            assert!(wants_shot(token), "{token} needs the shot");
            assert!(!refused(token), "{token} is a valid export name");
        }
        let frames = vec![
            frame(
                "/nowhere/A.CR3",
                Some(Shot {
                    taken: Some("2026:12:31 23:30:00".into()),
                    milliseconds: None,
                    camera: String::new(),
                }),
                3600, // Deliberately do a 3600 second shift to test date rollover
                "",
            ),
            frame(
                "/nowhere/B.CR3",
                Some(Shot {
                    taken: Some("2026-09-04 12:00:00".into()),
                    milliseconds: None,
                    camera: String::new(),
                }),
                0,
                "",
            ),
        ];
        let (names, problem) = stems(pattern, &frames);
        assert_eq!(names, ["2027/01/2027-01-01-A", "2026/09/2026-09-04-B"]);
        assert_eq!(problem, None);
    }

    /// The time of day is the shifted capture time's, and a shift
    /// across midnight moves the day with it, either way.
    #[test]
    fn the_time_of_day_is_the_shifted_capture_time() {
        let p = Path::new("/nowhere/IMG_0042.CR3");
        let shot = Shot {
            taken: Some("2026:12:31 23:30:15".into()),
            milliseconds: None,
            camera: String::new(),
        };
        let at = |shift| stem("{date:%Y%m%d-%H%M%S}", p, Some(&shot), shift, "", 1, 1).unwrap();
        assert_eq!(at(0), "20261231-233015");
        assert_eq!(at(45 * 60), "20270101-001515");
        assert_eq!(at(-(23 * 3600 + 31 * 60)), "20261230-235915");
        // The index's spelling, with its `T`.
        let indexed = Shot {
            taken: Some("2026-12-31T23:30:15".into()),
            ..shot.clone()
        };
        assert_eq!(
            stem("{date:%H.%M.%S}", p, Some(&indexed), 30 * 60, "", 1, 1).unwrap(),
            "00.00.15"
        );
        // A day alone shifts from its midnight.
        let day = Shot {
            taken: Some("2026:12:31".into()),
            ..shot.clone()
        };
        assert_eq!(
            stem("{date:%Y%m%d-%H%M%S}", p, Some(&day), -1, "", 1, 1).unwrap(),
            "20261230-235959"
        );
        // The pattern is not refused for it.
        assert!(!refused("{date:%H%M%S}"));
        assert!(refused("{date:%h%M%s}"));
    }

    /// With no capture time the file's own, to the second, in local
    /// time; with no frame read at all, the epoch's day at midnight.
    #[test]
    fn the_fallbacks_carry_a_time_too() {
        let dir = crate::testing::scratch_dir("export-name-mtime");
        let file = dir.join("IMG_0042.CR3");
        std::fs::write(&file, b"not a raw").unwrap();
        let when = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_790_000_000);
        std::fs::File::options()
            .write(true)
            .open(&file)
            .unwrap()
            .set_modified(when)
            .unwrap();
        let local: chrono::DateTime<chrono::Local> = when.into();
        let want = local.format("%Y%m%d-%H%M%S").to_string();
        let pattern = "{date:%Y%m%d-%H%M%S}";
        assert_eq!(
            stem(pattern, &file, Some(&Shot::default()), 0, "", 1, 1).unwrap(),
            want
        );
        // A capture time that is no date falls back the same way.
        let junk = Shot {
            taken: Some("    :  :     ".into()),
            milliseconds: None,
            camera: String::new(),
        };
        assert_eq!(
            stem(pattern, &file, Some(&junk), 0, "", 1, 1).unwrap(),
            want
        );
        assert_eq!(
            stem("{yyyy}/{mm}/{dd}", &file, Some(&junk), 0, "", 1, 1).unwrap(),
            local.format("%Y/%m/%d").to_string()
        );
        crate::testing::remove_dir_retry(&dir);
        let epoch = Day {
            year: 1970,
            month: 1,
            day: 1,
            hour: 0,
            minute: 0,
            second: 0,
        };
        assert_eq!(fields(&frame(&file, None, 0, ""), 1).day, epoch);
    }

    #[test]
    fn a_bad_pattern_names_as_the_source_and_says_why() {
        let frames: Vec<Frame> = vec![
            frame("/nowhere/A.CR3", None, 0, ""),
            frame("/nowhere/B.CR3", None, 0, ""),
        ];
        let (stems_got, problem) = stems("{name}-{lens}", &frames);
        assert_eq!(stems_got, ["A", "B"]);
        let problem = problem.unwrap();
        assert!(problem.contains("{lens} is not a token"), "{problem}");
        assert!(problem.contains("{camera}"), "{problem}");
        let (_, problem) = stems("{name", &frames);
        assert!(problem.unwrap().contains("no }"));
        let (stems_got, problem) = stems("...", &frames);
        assert_eq!(stems_got, ["A", "B"]);
        assert!(problem.unwrap().contains("names nothing"));
        // A good one says nothing.
        let (stems_got, problem) = stems("{seq}_{name}", &frames);
        assert_eq!(stems_got, ["1_A", "2_B"]);
        assert_eq!(problem, None);
        // `{date-seq}` is the import's alone.
        assert!(refused("{date-seq}") && refused("{name") && refused(" . "));
        assert!(!refused("") && !refused("{date:%Y%m%d}-{seq:7}"));
    }

    #[test]
    fn total_is_the_size_of_each_export_set() {
        let frames: Vec<Frame> = vec![
            frame("/nowhere/A.CR3", None, 0, ""),
            frame("/nowhere/B.CR3", None, 0, ""),
        ];
        assert_eq!(stems("{seq} of {total}", &frames).0, ["1 of 2", "2 of 2"]);
        assert_eq!(stems("{seq} of {total}", &frames[..1]).0, ["1 of 1"]);
    }

    /// `{folder}` is the path under the frame's root, nothing in the
    /// root itself, and the folder's own name under no root.
    #[test]
    fn a_folder_names_its_frame_s_place_under_its_root() {
        assert!(wants_folder("{folder}/{name}") && !wants_folder("{name}"));
        assert!(!wants_shot("{folder}/{name}"));
        assert!(!refused("{folder}/{name}") && !refused("{folder}"));
        let roots = Roots::from_list(vec!["/photos".into(), "/mnt/work".into()]);
        let of = |dir: &str| folder_of(&roots, Path::new(dir));
        assert_eq!(of("/photos/Travel/2024/Corsica"), "Travel/2024/Corsica");
        assert_eq!(
            of("/mnt/work/2026-10-19_24 Budapest"),
            "2026-10-19_24 Budapest"
        );
        assert_eq!(of("/photos"), "");
        assert_eq!(of("/photos2/Travel/Corsica"), "Corsica");
        assert_eq!(of("/"), "");

        let frames = [
            "/photos/Travel/2024/A.ARW",
            "/photos/B.ARW",
            "/else/day/C.ARW",
        ]
        .map(|f| Frame {
            folder: of(Path::new(f).parent().unwrap().to_str().unwrap()),
            ..frame(f, None, 0, "")
        });
        assert_eq!(
            stems("{folder}/{name}", &frames),
            (
                ["Travel/2024/A", "B", "day/C"].map(String::from).to_vec(),
                None
            )
        );
    }

    /// Each frame with no title has its own file's name in its place.
    #[test]
    fn a_title_names_its_frame_and_a_missing_one_falls_back() {
        assert!(wants_title("{date}_{title}") && !wants_title("{name}"));
        assert!(!wants_shot("{title}"));
        assert!(!refused("{title}") && !refused("{date}_{title}"));
        assert!(refused("{title:x}"));
        let frame =
            |file: &str, title: &str| frame(Path::new("/nowhere").join(file), None, 0, title);
        let frames = [
            frame("A.ARW", "Dusk"),
            frame("B.ARW", ""),
            frame("C.arw", ""),
            frame("D.jpg", ""),
        ];
        assert_eq!(
            stems("{title}", &frames),
            (["Dusk", "B", "C", "D"].map(String::from).to_vec(), None)
        );
        assert_eq!(
            stems("{seq}-{title}", &frames).0,
            ["1-Dusk", "2-B", "3-C", "4-D"]
        );
    }

    /// Frames of one set with the same title are numbered, whatever the
    /// policy.
    #[test]
    fn frames_with_one_title_are_numbered() {
        use greycard_render::export::{OnExists, Settings};
        let settings = Settings::default();
        let frames: Vec<Frame> = ["A.ARW", "B.ARW", "C.ARW"]
            .iter()
            .map(|f| frame(Path::new("/nowhere").join(f), None, 0, "Dusk"))
            .collect();
        let sources: Vec<_> = frames.iter().map(|f| (f.source.clone(), None)).collect();
        let (names, _) = stems("{title}", &frames);
        let out = Path::new("/nowhere/out");
        for policy in [OnExists::Overwrite, OnExists::Increment, OnExists::Skip] {
            let written: Vec<_> = crate::queue::named_as(
                &sources,
                &names,
                Some(out),
                None,
                &settings,
                policy,
                &|_| None,
            )
            .into_iter()
            .map(|(path, _)| path)
            .collect();
            assert_eq!(
                written,
                ["Dusk.jpg", "Dusk-1.jpg", "Dusk-2.jpg"].map(|f| out.join(f)),
                "{policy:?}"
            );
        }
    }
}
