//! Reader versions: how the index reads files again when a reader
//! learned something and no table changed
//! (`docs/notes/1162-reader-versions-in-the-index.md`).
//!
//! A fix that makes a reader say more of files the index has already
//! read (a maker's style tags, a lens, a lift) adds a line to its
//! entry's raises in [`READER_VERSIONS`], or an entry with one. The next
//! open for writing marks the entry's rows unread, as the reading steps
//! in `MIGRATIONS` did, and the next pass over each folder reads them,
//! once. A fix that adds a column, a table, or an index is still a step
//! of the schema.
//!
//! The index keeps each version in `meta`, by [`KEPT`] and the key. An
//! older build at the same schema may open the index too, and what it
//! reads it reads as it knows how: it lowers nothing, and leaves its
//! own version beside the newer one ([`OLDER`]), so the newer build
//! reads those rows again when it is back.

use std::collections::BTreeMap;
use std::path::Path;

use rusqlite::{Connection, params};

use crate::{META_SCHEMA, Result, index};

/// What a reader fills of a row, and so what is marked unread.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Fills {
    /// The maker's tags: the style, its recipe, the camera's frame, and
    /// the place in a bracket.
    MakerNote,
    /// The EXIF columns, the lens and the GPS among them.
    Exif,
    /// What a new edit starts with: the capture's lift and whether the
    /// file has its own render.
    Start,
    /// The words the file's own packet holds.
    Words,
    /// The focus score and the look, made from the preview.
    Score,
    /// What the row mirrors of the sidecar and the XMP beside the file.
    Sidecar,
}

impl Fills {
    /// The statements that mark `rows` unread, the last of them the one
    /// on `files`.
    fn marks(self, rows: &str) -> Vec<String> {
        let set = match self {
            Fills::MakerNote => "style_read = 0, style_failed = NULL",
            Fills::Exif => "exif_unread = 1",
            Fills::Start => "lift = NULL",
            Fills::Words => "camera_words = NULL",
            Fills::Score => "focus = NULL",
            Fills::Sidecar => "sidecar_hash = NULL",
        };
        let mut marks = Vec::new();
        if self == Fills::Score {
            marks.push(format!(
                "DELETE FROM looks WHERE file IN (SELECT id FROM files WHERE {rows})"
            ));
        }
        marks.push(format!("UPDATE files SET {set} WHERE {rows}"));
        marks
    }
}

/// One reader the index's rows depend on.
struct Reader {
    /// Its name in the index: never renamed or used for another reader.
    key: &'static str,
    /// Why its rows had to be read again, a line for each time: how many
    /// there are is its version, so a line is only ever added.
    raises: &'static [&'static str],
    fills: Fills,
    /// Which rows it reads, a condition on `files`. All of a maker's
    /// rather than the ones a fix is about: a version cannot say which
    /// fix a row lacks.
    rows: &'static str,
}

impl Reader {
    fn version(&self) -> u32 {
        self.raises.len() as u32
    }
}

const fn reader(
    key: &'static str,
    raises: &'static [&'static str],
    fills: Fills,
    rows: &'static str,
) -> Reader {
    Reader {
        key,
        raises,
        fills,
        rows,
    }
}

/// The readers and their versions. To have files read again after a
/// fix, add a line to the raises of the entry that covers them, saying
/// what the reader learned and the pull request
/// (`"DR200 recipes (#1234)"`), or add an entry with that one line. The
/// keys here are the ones past schema steps needed; no raises is as
/// those steps left the rows.
///
/// Lines and not a number, so that two branches which each raise one
/// entry conflict in git: keep both lines, and the version counts both.
const READER_VERSIONS: &[Reader] = &[
    // Every row with a maker already read. A maker the reader has just
    // learned has none yet, and needs an entry of its own by `make`.
    reader("maker-note", &[], Fills::MakerNote, "maker IS NOT NULL"),
    reader(
        "maker-note fujifilm",
        &[],
        Fills::MakerNote,
        "lower(name) LIKE '%.raf'",
    ),
    reader(
        "maker-note olympus",
        &[],
        Fills::MakerNote,
        "make LIKE 'OLYMPUS%' OR make LIKE 'OM Digital%'",
    ),
    reader(
        "maker-note hasselblad",
        &[],
        Fills::MakerNote,
        "make LIKE 'Hasselblad%' AND lower(name) LIKE '%.3fr'",
    ),
    reader(
        "maker-note leica",
        &[],
        Fills::MakerNote,
        "make LIKE 'Leica%' AND lower(name) LIKE '%.dng'",
    ),
    reader(
        "maker-note ricoh",
        &[],
        Fills::MakerNote,
        "make LIKE 'Ricoh%' AND lower(name) LIKE '%.dng'",
    ),
    reader(
        "maker-note dng",
        &[],
        Fills::MakerNote,
        "lower(name) LIKE '%.dng'",
    ),
    reader("exif panasonic", &[], Fills::Exif, "make LIKE 'Panasonic%'"),
    reader("exif sony", &[], Fills::Exif, "make LIKE 'Sony%'"),
    reader(
        "start fujifilm",
        &[],
        Fills::Start,
        "lower(name) LIKE '%.raf'",
    ),
    reader("start dng", &[], Fills::Start, "lower(name) LIKE '%.dng'"),
    // The kinds whose packet is read; another raw's row says none and
    // is not opened to say it again.
    reader(
        "words",
        &[],
        Fills::Words,
        "lower(name) LIKE '%.jpg' OR lower(name) LIKE '%.jpeg'
             OR lower(name) LIKE '%.tif' OR lower(name) LIKE '%.tiff'
             OR lower(name) LIKE '%.png' OR lower(name) LIKE '%.jxl'
             OR lower(name) LIKE '%.dng'",
    ),
    reader("score dng", &[], Fills::Score, "lower(name) LIKE '%.dng'"),
    // The pictures that may decode to linear floats.
    reader(
        "score picture",
        &[],
        Fills::Score,
        "lower(name) LIKE '%.tif' OR lower(name) LIKE '%.tiff'
             OR lower(name) LIKE '%.jxl' OR lower(name) LIKE '%.heic'
             OR lower(name) LIKE '%.heif' OR lower(name) LIKE '%.hif'",
    ),
    // A row whose hash is of an XMP alone has no `sidecar`.
    reader(
        "sidecar",
        &[],
        Fills::Sidecar,
        "sidecar_hash IS NOT NULL AND sidecar IS NOT NULL",
    ),
    reader(
        "xmp",
        &[],
        Fills::Sidecar,
        "sidecar_hash IS NOT NULL AND sidecar IS NULL",
    ),
];

/// Before a key in `meta`: the highest version any build has settled
/// the index at.
const KEPT: &str = "reader ";

/// Before a key in `meta`: the version of an older build that has
/// opened the index since, and so may have read its rows.
const OLDER: &str = "reader_older ";

/// What the index holds of one key.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct Held {
    kept: u32,
    older: Option<u32>,
}

impl Held {
    /// What a build at `version` leaves of this, and whether it marks
    /// the key's rows: where any may have been read by an older reader
    /// than its own.
    fn settled(self, version: u32) -> (Held, bool) {
        let kept = self.kept.max(version);
        let now = Held {
            kept,
            older: (version < kept).then_some(version),
        };
        (now, self.older.unwrap_or(self.kept) < version)
    }
}

/// Every key the index holds a version of. One that will not read is
/// taken as 0, which reads the rows once more.
fn held(conn: &Connection) -> Result<BTreeMap<String, Held>> {
    let mut all = BTreeMap::<String, Held>::new();
    if !conn.table_exists(None, "meta")? {
        return Ok(all);
    }
    let mut stmt = conn.prepare("SELECT name, value FROM meta WHERE name GLOB 'reader*'")?;
    let rows = stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?;
    for row in rows {
        let (name, value) = row?;
        let version = value.parse().unwrap_or(0);
        if let Some(key) = name.strip_prefix(KEPT) {
            all.entry(key.to_string()).or_default().kept = version;
        } else if let Some(key) = name.strip_prefix(OLDER) {
            all.entry(key.to_string()).or_default().older = Some(version);
        }
    }
    Ok(all)
}

/// One key to write.
struct Due<'a> {
    key: String,
    now: Held,
    /// The reader whose rows are marked; none where only what the index
    /// holds of the key changes.
    marks: Option<&'a Reader>,
}

/// What is to be written for `readers`: nothing at most opens. A key
/// the index holds and this build does not know is a newer build's,
/// and is held against version 0.
fn due<'a>(conn: &Connection, readers: &'a [Reader]) -> Result<Vec<Due<'a>>> {
    let mut held = held(conn)?;
    for r in readers {
        held.entry(r.key.to_string()).or_default();
    }
    Ok(held
        .into_iter()
        .filter_map(|(key, was)| {
            let reader = readers.iter().find(|r| r.key == key);
            let (now, marks) = was.settled(reader.map_or(0, Reader::version));
            (now != was || marks).then_some(Due {
                key,
                now,
                marks: reader.filter(|_| marks),
            })
        })
        .collect())
}

/// Settle the index's rows against this build's [`READER_VERSIONS`]:
/// called at every open for writing, once the schema is this build's.
///
/// A failure is said in the log and the index opens as it was: the
/// marks and the versions go in together or not at all, so the next
/// open finds the same to do.
pub(crate) fn settle(conn: &mut Connection, path: &Path) {
    if let Err(e) = settle_under(conn, path, READER_VERSIONS) {
        log::warn!(
            "{}: the files to read again not marked: {e}; left for the next open",
            path.display()
        );
    }
}

fn settle_under(conn: &mut Connection, path: &Path, readers: &[Reader]) -> Result<()> {
    // Asked before the lock is taken: most opens end here.
    if due(conn, readers)?.is_empty() {
        return Ok(());
    }
    // And again under it: another process may have settled them.
    let tx = index::begin(conn)?;
    let due = due(&tx, readers)?;
    // A library made at schema 9 or later before the table was part of it.
    tx.execute_batch(META_SCHEMA)?;
    for Due { key, now, marks } in &due {
        if let Some(reader) = marks {
            let mut rows = 0;
            for sql in reader.fills.marks(reader.rows) {
                rows = tx.execute(&sql, [])?;
            }
            log::info!(
                "{}: reader \"{key}\" at version {}: {rows} files to read again",
                path.display(),
                reader.version()
            );
        }
        for (prefix, version) in [(KEPT, Some(now.kept)), (OLDER, now.older)] {
            let name = format!("{prefix}{key}");
            match version {
                Some(v) => tx.execute(
                    "INSERT INTO meta (name, value) VALUES (?, ?) \
                     ON CONFLICT(name) DO UPDATE SET value = excluded.value",
                    params![name, v.to_string()],
                )?,
                None => tx.execute("DELETE FROM meta WHERE name = ?", params![name])?,
            };
        }
    }
    tx.commit()?;
    Ok(())
}

#[cfg(test)]
mod tests;
