//! The index's rows standing in for sidecars, as the window holds a
//! frame's sidecar: read from disk, or a stand-in made from the frame's
//! row with nothing read. The window's rules for which it may write and
//! when it reads the rest are its own (the editor's `rows` module).

use std::path::Path;

use greycard_edit::Sidecar;
use greycard_edit_io::on_disk::{
    CameraStars, FrameShape, FrameStart, Fresh, Lift, Trouble, load_sidecar_stars,
};

use crate::RowMeta;

/// What a reader knows of a frame before its sidecar is read, from its
/// row: its capture lift and what its file says inside it (its camera's
/// stars, the words in its packet), each as the row has it, or nothing,
/// to read from the file's head where the load needs it.
#[derive(Debug, Clone, PartialEq)]
pub struct Knows {
    pub lift: Lift,
    pub stars: CameraStars,
}

impl Knows {
    /// Nothing known: both read from the raw's head where needed.
    pub const NOTHING: Knows = Knows {
        lift: Lift::Read,
        stars: CameraStars::Read,
    };
}

/// What a frame's row stands in for while its sidecar has not been
/// read, kept beside the sidecar in `State::from_row`.
#[derive(Debug, Clone, PartialEq)]
pub struct FromRow {
    /// The sidecar was read from disk, or there is none to read
    /// (`--no-sidecars`): the row stands in for nothing, and the
    /// sidecar in memory is the whole of it.
    pub read: bool,
    /// The quarter turns and the mirror the row says the picture is
    /// shown at, used while the sidecar stands in; once read, the
    /// sidecar's own edit says.
    pub turns: (u8, bool),
    /// The file's content hash and its mtime stamp, from the row: the
    /// key its thumbnails are kept under in the cache, for a frame
    /// whose file cannot be read (its root offline).
    pub key: Option<(String, u64)>,
    /// The row says the sidecar holds a develop: a read that finds no
    /// sidecar then is not believed over it.
    pub edited: bool,
    /// The row says the sidecar records an export, for the mark on the
    /// frame's cell while the sidecar stands in.
    pub exported: bool,
    /// Crop and learned-denoise flags from the index row, used before the sidecar is read.
    pub edit_marks: crate::EditMarks,
    /// The row says the frame has a `.gcd` ([`RowMeta::gcd`]), marks
    /// alone or more: a read that finds none then is not believed over
    /// it either.
    pub gcd: bool,
    /// The frame's ISO as the row had it (`Some(None)`: the camera
    /// gave none), kept past the read; `None` for a frame never
    /// stood in for. What a learned blend is judged against.
    pub iso: Option<Option<u32>>,
    /// The hash of the sidecar the row was read from, `None` for none:
    /// a row that comes in with another says the sidecar changed under
    /// the frame (`edited::changed`).
    pub sidecar: Option<String>,
    /// The last read of the sidecar did not take, and why: it could not
    /// be read, or it was not there though the row says it holds a
    /// develop. The frame stands in still, and nothing is written over
    /// the file; the next request for it reads it again.
    pub unread: Option<String>,
    /// The read that did not take ([`Self::unread`]) found no `.gcd`
    /// where the row says the frame has one: out of reach, maybe for a
    /// moment. False for one that would not read.
    pub missing: bool,
    /// The develop key of the frame's edit as the row has it, so its
    /// edit's pictures are found without the sidecar being read, its
    /// root offline included; `None` for a row not yet read for one, or
    /// one whose edit could not be read.
    pub develop_key: Option<u64>,
    /// The versions the row says the sidecar keeps, each with its own
    /// marks and key: what a version's cell stands in with.
    pub versions: Vec<crate::VersionRow>,
    /// The frame's start as the row has it (`RowMeta::start`), `None`
    /// for a row not read for it: what a read of the sidecar gives its
    /// lines with no state, or reads for itself.
    pub start: Option<FrameStart>,
    /// The camera's stars as the row has them ([`RowMeta::camera_stars`]):
    /// a load of a raw with no `.gcd` takes them from here, with no read
    /// of the raw.
    pub camera_stars: Option<u8>,
    /// The words in the file's packet as the row has them
    /// ([`RowMeta::camera_words`]), taken with the stars.
    pub camera_words: Option<Box<greycard_edit::Meta>>,
}

impl FromRow {
    /// A frame whose sidecar has been read, or has nothing to read.
    pub fn read() -> Self {
        FromRow {
            read: true,
            turns: (0, false),
            key: None,
            edited: false,
            exported: false,
            edit_marks: crate::EditMarks::default(),
            gcd: false,
            iso: None,
            sidecar: None,
            unread: None,
            missing: false,
            develop_key: None,
            versions: Vec::new(),
            start: None,
            camera_stars: None,
            camera_words: None,
        }
    }

    /// What a read of the frame's sidecar knows of its start: the
    /// row's, or none, to read from the file.
    pub fn lift(&self) -> Lift {
        self.start.map_or(Lift::Read, Lift::Known)
    }

    /// What a read of the frame's sidecar knows of what its file says
    /// inside it: the row's, or none, to read from the file's head.
    pub fn stars(&self) -> CameraStars {
        stars_of(self.camera_stars, self.camera_words.as_deref())
    }

    /// [`Self::lift`] and [`Self::stars`].
    pub fn knows(&self) -> Knows {
        Knows {
            lift: self.lift(),
            stars: self.stars(),
        }
    }

    /// A frame standing in from `row`.
    pub fn of(row: &RowMeta) -> Self {
        FromRow {
            read: false,
            turns: row.shown_turns(),
            key: Some((row.hash.clone(), row.mtime.max(0) as u64)),
            edited: row.edited,
            exported: row.exported,
            edit_marks: row.marks,
            gcd: row.gcd,
            iso: Some(row.iso),
            sidecar: row.sidecar_hash.clone(),
            unread: None,
            missing: false,
            develop_key: row.develop_key.filter(|&k| k != 0),
            versions: row.versions.clone(),
            start: row.start,
            camera_stars: row.camera_stars,
            camera_words: row.camera_words.clone(),
        }
    }

    /// The marks of version `version` of the frame as the row has
    /// them, the file's own for none: whether it shows as edited and
    /// as exported.
    pub fn marks(&self, version: Option<&str>) -> (bool, bool) {
        match version {
            None => (self.edited, self.exported),
            Some(id) => self
                .versions
                .iter()
                .find(|v| v.id == id)
                .map_or((false, false), |v| (v.edited, v.exported)),
        }
    }

    /// Crop and learned-denoise flags from the index row for `version`, or for the file itself when `None`.
    pub fn edit_marks(&self, version: Option<&str>) -> crate::EditMarks {
        match version {
            None => self.edit_marks,
            Some(id) => self
                .versions
                .iter()
                .find(|v| v.id == id)
                .map_or_else(crate::EditMarks::default, |v| v.marks),
        }
    }
}

/// The versions a row lists, as a stand-in sidecar keeps them: each
/// with the default edit `default` makes, so a version's cell stands
/// where it will once the sidecar is read.
pub fn versions_of_row(
    row: &RowMeta,
    default: impl Fn() -> greycard_edit::Line,
) -> Vec<greycard_edit::Version> {
    row.versions
        .iter()
        .map(|v| greycard_edit::Version {
            id: v.id.clone(),
            name: v.name.clone(),
            made: v.made.max(0) as u64,
            named: 0,
            line: default(),
        })
        .collect()
}

impl Default for FromRow {
    fn default() -> Self {
        Self::read()
    }
}

/// A frame's sidecar as the browser first holds it, with what a merge
/// carries beside it.
#[derive(Debug, Clone, PartialEq)]
pub struct Held {
    pub sidecar: Sidecar,
    pub from_row: FromRow,
    /// The frame's row in the index, when the read that brought this
    /// asked the index and it had one.
    pub id: Option<i64>,
    /// Read from disk, and the `.gcd` was not there or could not be
    /// read: the default stands in the sidecar. Over a frame standing
    /// in from its row, that is not taken as the frame's sidecar
    /// (the editor's `rows::take`).
    pub trouble: Option<Trouble>,
    /// The `.gcd` was not there, and the reader looked again and found it
    /// surely deleted rather than out of reach (the editor's
    /// `rows::look_again`, `Sidecar::surely_none_in`); false when nobody
    /// looked.
    pub gone: bool,
}

/// The frames whose sidecars were read from disk since the process
/// started, for the tests that say a view of the roots reads none:
/// by path, since the tests run beside each other.
#[cfg(any(test, feature = "fixtures"))]
pub static DISK_READS: std::sync::Mutex<Vec<std::path::PathBuf>> =
    std::sync::Mutex::new(Vec::new());

/// A stand-in for `path`'s sidecar from its row: the row's meta, the
/// frame's default edit with the lift its row holds (none while the
/// row is not read for it: the frame's load reads it), nothing read.
/// With sidecars off there is nothing to stand in for, and the frame is
/// held as read, its lift the row's, or read from a RAF's head while a
/// pass has not filled the row. `fresh` is
/// what a raw's new edit starts with, as the sidecar read will start it
/// when there is none.
pub fn from_row(path: &Path, row: &RowMeta, write_sidecars: bool, fresh: Fresh) -> Held {
    if !write_sidecars {
        // Nothing to stand in for, but the camera's stars, as the
        // row has them, or the raw's head when it has none yet: never
        // the row's rating, which may be a sidecar's.
        let knows = Knows {
            lift: row.start.map_or(Lift::Read, Lift::Known),
            stars: stars_of(row.camera_stars, row.camera_words.as_deref()),
        };
        return from_disk_knowing(path, None, fresh, |_, _| None, knows);
    }
    // The start as the row knows it, its capture's lift and all: a
    // listing opens no raw.
    let lift = Lift::Known(row.start.unwrap_or_default());
    let default = || greycard_edit_io::on_disk::fresh_sidecar_lifted(path, fresh, lift).line;
    Held {
        sidecar: Sidecar {
            line: default(),
            meta: row.meta.clone(),
            // The versions the row lists, standing in as the file's
            // own line does, so each has its cell.
            versions: versions_of_row(row, default),
            ..Sidecar::default()
        },
        from_row: FromRow::of(row),
        id: Some(row.id),
        trouble: None,
        gone: false,
    }
}

/// `path`'s sidecar read from disk, as a folder's open always read it,
/// with `sidecars` where the editor's setting puts a sidecar (none with
/// sidecars off, when nothing is read): a Lightroom develop beside a
/// raw with no edit of ours is taken and written there. `fresh` is
/// what a raw with no sidecar starts with; `shape` says the frame's
/// shape where a state waits on it (`on_disk::frame_shape` off the
/// window's thread); `lift` what is known of the frame's capture lift,
/// which its lines with no state carry from here.
pub fn from_disk(
    path: &Path,
    sidecars: Option<greycard_edit::Placement>,
    fresh: Fresh,
    shape: FrameShape,
    lift: Lift,
) -> Held {
    let stars = CameraStars::Read;
    from_disk_knowing(path, sidecars, fresh, shape, Knows { lift, stars })
}

/// What a read knows of what a frame's file says inside it from a
/// row's `camera_stars` and `camera_words`: both, or nothing, to read
/// from the file's head (a row a pass has not read for both).
pub fn stars_of(
    camera_stars: Option<u8>,
    camera_words: Option<&greycard_edit::Meta>,
) -> CameraStars {
    match (camera_stars, camera_words) {
        (Some(s), Some(words)) => CameraStars::Given(Box::new(greycard_edit_io::xmp::Inside {
            stars: (s > 0).then_some(s),
            words: words.clone(),
            // What an open takes from inside the file, the stars and the
            // words; the mark is the index's to keep.
            made_from: None,
        })),
        _ => CameraStars::Read,
    }
}

/// [`from_disk`] with the frame's lift and, for a raw with no `.gcd`,
/// its camera's stars taken as `knows` says.
pub fn from_disk_knowing(
    path: &Path,
    sidecars: Option<greycard_edit::Placement>,
    fresh: Fresh,
    shape: FrameShape,
    knows: Knows,
) -> Held {
    let Knows { lift, stars } = knows;
    let Some(placement) = sidecars else {
        // Nothing to read beside it, but what the file says inside it,
        // which the index's row has too: the window shows what a search
        // finds.
        let mut held = from_nothing(path, fresh, lift);
        let inside = match stars {
            CameraStars::Read => greycard_edit_io::on_disk::inside_read(path),
            CameraStars::Given(inside) => Some(*inside),
        };
        let nothing_beside = greycard_edit_io::xmp::Adoption::default();
        greycard_edit_io::xmp::inside_under(&mut held.sidecar, nothing_beside, || inside);
        return held;
    };
    #[cfg(any(test, feature = "fixtures"))]
    DISK_READS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .push(path.to_path_buf());
    let (sidecar, trouble) = load_sidecar_stars(path, Some(placement), fresh, shape, lift, stars);
    Held {
        sidecar,
        from_row: FromRow::read(),
        id: None,
        trouble,
        gone: false,
    }
}

/// A frame with sidecars off: its default (a picture's own, as a
/// sidecar read would start it), a raw's lens section as `fresh`
/// says, and its lift as `lift` knows it.
pub fn from_nothing(path: &Path, fresh: Fresh, lift: Lift) -> Held {
    Held {
        sidecar: greycard_edit_io::on_disk::fresh_sidecar_lifted(path, fresh, lift),
        from_row: FromRow::read(),
        id: None,
        trouble: None,
        gone: false,
    }
}

#[cfg(test)]
mod tests {
    use crate::fixture::{Rated, write_rated_dng};
    use greycard_edit::meta::Change;
    use greycard_edit::{Placement, Sidecar, sync};
    use greycard_edit_io::on_disk::{CameraStars, Lift, frame_shape, load_sidecar_stars};

    /// A raw whose camera wrote no rating, loaded as the window loads
    /// one with no row (its head read for the stars), against the same
    /// load told there are none, which reads nothing and is master's
    /// load: the first `.gcd` after a save with no rating given, after a
    /// 3, and after a 0 on the 0 shown, is byte for byte master's, and
    /// the 0 moves nothing, so writes nothing, on either.
    #[test]
    fn a_raw_with_no_camera_rating_writes_master_s_first_gcd() {
        let dir = std::env::temp_dir().join(format!(
            "greycard-library-no-camera-rating-{}",
            std::process::id()
        ));
        greycard_core::testing::remove_dir_retry(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let raw = dir.join("IMG_0001.dng");
        let unrated = Rated {
            packet: None,
            tag: None,
        };
        write_rated_dng(&raw, (320, 240), &unrated);
        let read = |stars| {
            let beside = Some(Placement::Beside);
            load_sidecar_stars(
                &raw,
                beside,
                Default::default(),
                frame_shape,
                Lift::Read,
                stars,
            )
            .0
        };
        let (ours, master) = (read(CameraStars::Read), read(CameraStars::stars(None)));
        greycard_core::testing::remove_dir_retry(&dir);
        let stamp = sync::Stamp {
            at: 1_000,
            host: "desk".into(),
        };
        let first = |s: Sidecar, change: Option<Change>| {
            let mut all = [s];
            let moved = change.map(|c| greycard_edit::meta_into(&mut all, &[0], c).1);
            let [mut s] = all;
            s.advance(&stamp);
            (moved, s.to_json())
        };
        for change in [None, Some(Change::Rating(3)), Some(Change::Rating(0))] {
            let (a, b) = (
                first(ours.clone(), change.clone()),
                first(master.clone(), change.clone()),
            );
            assert_eq!(a, b, "{change:?}");
        }
        let (moved, _) = first(ours, Some(Change::Rating(0)));
        assert_eq!(moved, Some(vec![]), "a 0 on the 0 shown writes nothing");
    }
}
