use super::*;
use crate::Library;
use crate::fixture::{A7, R5, R6, write_frame};
use crate::index::tests::scratch;
use std::path::PathBuf;

const SONY: &str = "make LIKE 'Sony%'";

/// A test's own readers: one maker's EXIF, at `version`.
fn sony(version: u32) -> [Reader; 1] {
    [reader("exif test-sony", raises(version), Fills::Exif, SONY)]
}

/// That many raises.
fn raises(n: u32) -> &'static [&'static str] {
    &["a fix of a test's own"; 64][..n as usize]
}

/// A library over two Canon frames and a Sony one, indexed.
struct Shoot {
    dir: greycard_core::testing::Scratch,
    db: PathBuf,
    folder: PathBuf,
}

impl Shoot {
    fn new(what: &str) -> Shoot {
        let dir = scratch(what);
        let (db, folder) = (dir.join("library.sqlite"), dir.join("shoot"));
        std::fs::create_dir_all(&folder).unwrap();
        write_frame(&folder.join("a.tif"), &R5, 1);
        write_frame(&folder.join("b.tif"), &R6, 2);
        write_frame(&folder.join("c.tif"), &A7, 3);
        let shoot = Shoot { dir, db, folder };
        shoot.pass(&mut shoot.open());
        shoot
    }

    fn open(&self) -> Library {
        Library::open(&self.db).unwrap()
    }

    fn pass(&self, lib: &mut Library) {
        lib.index_folder(&self.folder, &mut |_| {}).unwrap();
    }

    fn end(self, lib: Library) {
        drop(lib);
        greycard_core::testing::remove_dir_retry(&self.dir);
    }
}

fn settle_at(lib: &mut Library, readers: &[Reader]) {
    let path = lib.path.clone();
    settle_under(&mut lib.conn, &path, readers).unwrap();
}

/// The names of the rows `rows` holds for.
fn named(lib: &Library, rows: &str) -> Vec<String> {
    lib.conn
        .prepare(&format!(
            "SELECT name FROM files WHERE {rows} ORDER BY name"
        ))
        .unwrap()
        .query_map([], |r| r.get(0))
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap()
}

/// What the index holds of the tests' own readers, by name: the real
/// ones are left out, so a raise of one fails no test here.
fn kept(lib: &Library) -> Vec<(String, String)> {
    lib.conn
        .prepare(
            "SELECT name, value FROM meta WHERE name GLOB 'reader*'
             AND (name LIKE '% exif test-sony' OR name LIKE '% of-a-newer-build') ORDER BY name",
        )
        .unwrap()
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap()
}

fn pairs(of: &[(&str, &str)]) -> Vec<(String, String)> {
    of.iter()
        .map(|(n, v)| (n.to_string(), v.to_string()))
        .collect()
}

/// A raised version has that maker's files read again by the next pass
/// and no other's: every row's lens and focal length are spoiled, and
/// only the Sony's come back. Settled again, nothing is marked.
#[test]
fn a_raised_reader_reads_its_makers_files_again_once() {
    let shoot = Shoot::new("readers-raised");
    let mut lib = shoot.open();
    let focal = "focal = -1";
    assert_eq!(named(&lib, SONY), ["c.tif"]);
    let spoil = |lib: &Library| {
        lib.conn.execute("UPDATE files SET focal = -1", []).unwrap();
    };

    spoil(&lib);
    settle_at(&mut lib, &sony(1));
    assert_eq!(named(&lib, "exif_unread = 1"), ["c.tif"]);
    assert_eq!(kept(&lib), pairs(&[("reader exif test-sony", "1")]));
    shoot.pass(&mut lib);
    assert_eq!(named(&lib, focal), ["a.tif", "b.tif"]);
    assert_eq!(named(&lib, "exif_unread = 1"), [""; 0]);

    // The same build again: nothing marked, nothing written.
    spoil(&lib);
    let writes = lib.conn.total_changes();
    settle_at(&mut lib, &sony(1));
    assert_eq!(lib.conn.total_changes(), writes);
    shoot.pass(&mut lib);
    assert_eq!(named(&lib, focal), ["a.tif", "b.tif", "c.tif"]);

    // The next fix.
    settle_at(&mut lib, &sony(2));
    assert_eq!(named(&lib, "exif_unread = 1"), ["c.tif"]);
    assert_eq!(kept(&lib), pairs(&[("reader exif test-sony", "2")]));
    shoot.end(lib);
}

/// An older build over a newer one's index marks nothing, however
/// often it opens it, and leaves the newer version where it was. What
/// it may have read meanwhile the newer build reads again when it is
/// back, once.
#[test]
fn an_older_build_lowers_nothing_and_the_newer_reads_after_it() {
    let shoot = Shoot::new("readers-older");
    let mut lib = shoot.open();
    settle_at(&mut lib, &sony(3));
    // Its marks not all read when the older build opens the index and
    // reads them as it knows how.
    let both = pairs(&[
        ("reader exif test-sony", "3"),
        ("reader_older exif test-sony", "2"),
    ]);
    settle_at(&mut lib, &sony(2));
    assert_eq!(kept(&lib), both);
    shoot.pass(&mut lib);
    assert_eq!(named(&lib, "exif_unread = 1"), [""; 0]);
    let writes = lib.conn.total_changes();
    for _ in 0..3 {
        settle_at(&mut lib, &sony(2));
    }
    assert_eq!(lib.conn.total_changes(), writes, "no loop");
    assert_eq!(kept(&lib), both);

    settle_at(&mut lib, &sony(3));
    assert_eq!(named(&lib, "exif_unread = 1"), ["c.tif"]);
    assert_eq!(kept(&lib), pairs(&[("reader exif test-sony", "3")]));
    shoot.pass(&mut lib);
    let writes = lib.conn.total_changes();
    settle_at(&mut lib, &sony(3));
    assert_eq!(lib.conn.total_changes(), writes, "once");
    shoot.end(lib);
}

/// A build from before a key leaves word of itself too, and one between
/// two others reads what the oldest may have left.
#[test]
fn what_each_build_leaves_and_marks() {
    let held = |kept, older| Held { kept, older };
    for (was, version, now, marks) in [
        (held(0, None), 0, held(0, None), false),
        (held(0, None), 2, held(2, None), true),
        (held(2, None), 2, held(2, None), false),
        (held(3, None), 1, held(3, Some(1)), false),
        (held(3, Some(1)), 1, held(3, Some(1)), false),
        (held(3, Some(1)), 0, held(3, Some(0)), false),
        (held(3, Some(1)), 2, held(3, Some(2)), true),
        (held(3, Some(2)), 1, held(3, Some(1)), false),
        (held(3, Some(1)), 3, held(3, None), true),
        (held(3, Some(1)), 4, held(4, None), true),
    ] {
        assert_eq!(was.settled(version), (now, marks), "{was:?} at {version}");
    }
}

/// An open for writing settles the index, whether its schema was this
/// build's or was brought up to it; one that only reads, and one that
/// takes the index only as it is, write nothing. Seen by a newer
/// build's key, which this one leaves word beside.
#[test]
fn only_an_open_for_writing_settles_the_readers() {
    let shoot = Shoot::new("readers-open");
    let newer = pairs(&[("reader of-a-newer-build", "5")]);
    let settled = pairs(&[
        ("reader of-a-newer-build", "5"),
        ("reader_older of-a-newer-build", "0"),
    ]);
    let mark = |lib: &Library| {
        lib.conn
            .execute_batch(
                "DELETE FROM meta WHERE name GLOB 'reader*';
                 INSERT INTO meta (name, value) VALUES ('reader of-a-newer-build', '5');",
            )
            .unwrap();
    };
    let lib = shoot.open();
    assert_eq!(kept(&lib), []);
    mark(&lib);
    drop(lib);
    let lib = Library::open_read_only(&shoot.db).unwrap();
    assert_eq!(kept(&lib), newer);
    drop(lib);
    let lib = Library::open_current(&shoot.db, std::time::Duration::from_secs(5)).unwrap();
    assert_eq!(kept(&lib), newer);
    drop(lib);
    let lib = shoot.open();
    assert_eq!(kept(&lib), settled);

    mark(&lib);
    lib.conn
        .execute_batch(&format!(
            "PRAGMA user_version = {};",
            crate::SCHEMA_VERSION - 1
        ))
        .unwrap();
    drop(lib);
    let lib = shoot.open();
    assert_eq!(kept(&lib), settled);
    shoot.end(lib);
}

/// A lock held past the wait fails no open: the index opens as it was,
/// and the next open settles it.
#[test]
fn a_locked_index_opens_and_is_settled_later() {
    let shoot = Shoot::new("readers-locked");
    let lib = shoot.open();
    lib.conn
        .execute(
            "INSERT INTO meta (name, value) VALUES ('reader of-a-newer-build', '5')",
            [],
        )
        .unwrap();
    lib.conn.execute_batch("BEGIN IMMEDIATE;").unwrap();
    let other = Library::open_with_busy(&shoot.db, false, |_| false).unwrap();
    assert_eq!(kept(&other).len(), 1);
    drop(other);
    lib.conn.execute_batch("COMMIT;").unwrap();
    drop(lib);
    let lib = shoot.open();
    assert_eq!(kept(&lib).len(), 2);
    shoot.end(lib);
}

/// What is unread of a row, by `Fills`, in one text; empty for a row
/// with nothing to read again.
const UNREAD: &str =
    "CASE WHEN style_read = 0 AND style_failed IS NULL THEN 'maker-note ' ELSE '' END
    || CASE WHEN exif_unread = 1 THEN 'exif ' ELSE '' END
    || CASE WHEN lift IS NULL THEN 'start ' ELSE '' END
    || CASE WHEN camera_words IS NULL THEN 'words ' ELSE '' END
    || CASE WHEN focus IS NULL AND id NOT IN (SELECT file FROM looks) THEN 'score ' ELSE '' END
    || CASE WHEN sidecar_hash IS NULL AND name IN ('21.hif', '22.cr3') THEN 'sidecar ' ELSE '' END";

/// Each reader marks its own rows, all of them, and only for what it
/// fills: a row of every kind and maker the entries tell apart, near
/// misses among them (another maker's file of the format, the maker's
/// file of another), everything of each read before each raise.
#[test]
fn each_reader_marks_its_own_rows_and_no_others() {
    // Name, make, and whether a maker was read into the row.
    let rows = [
        ("01.RAF", "Fujifilm", true),
        ("02.raf", "Fujifilm", false),
        ("03.jpg", "Fujifilm", true),
        ("04.orf", "OLYMPUS CORPORATION", false),
        ("05.ORF", "OM Digital Solutions", true),
        ("06.3FR", "Hasselblad", false),
        ("07.arw", "Hasselblad", false),
        ("08.3fr", "Another", false),
        ("09.DNG", "Leica Camera AG", false),
        ("10.jpeg", "Leica Camera AG", false),
        ("11.dng", "Ricoh", false),
        ("12.TIF", "Ricoh", false),
        ("13.dng", "Another", false),
        ("14.rw2", "Panasonic", true),
        ("15.tiff", "Panasonic", false),
        ("16.ARW", "Sony", true),
        ("17.png", "Another", false),
        ("18.jxl", "Another", false),
        ("19.heic", "Another", false),
        ("20.heif", "Another", false),
        ("21.hif", "Another", false),
        ("22.cr3", "Canon", false),
    ];
    // The one row with a `.gcd`; `21.hif` is the one with an XMP alone.
    let gcd = "22.cr3";
    let expected: [(&str, &str, &[&str]); 16] = [
        ("maker-note", "maker-note ", &["01", "03", "05", "14", "16"]),
        ("maker-note fujifilm", "maker-note ", &["01", "02"]),
        ("maker-note olympus", "maker-note ", &["04", "05"]),
        ("maker-note hasselblad", "maker-note ", &["06"]),
        ("maker-note leica", "maker-note ", &["09"]),
        ("maker-note ricoh", "maker-note ", &["11"]),
        ("maker-note dng", "maker-note ", &["09", "11", "13"]),
        ("exif panasonic", "exif ", &["14", "15"]),
        ("exif sony", "exif ", &["16"]),
        ("start fujifilm", "start ", &["01", "02"]),
        ("start dng", "start ", &["09", "11", "13"]),
        (
            "words",
            "words ",
            &["03", "09", "10", "11", "12", "13", "15", "17", "18"],
        ),
        ("score dng", "score ", &["09", "11", "13"]),
        (
            "score picture",
            "score ",
            &["12", "15", "18", "19", "20", "21"],
        ),
        ("sidecar", "sidecar ", &["22"]),
        ("xmp", "sidecar ", &["21"]),
    ];
    let keys: Vec<&str> = READER_VERSIONS.iter().map(|r| r.key).collect();
    assert_eq!(
        keys,
        expected.map(|(key, ..)| key),
        "each entry has its rows here"
    );

    let mut lib = Library::open_in_memory().unwrap();
    for (name, make, maker) in rows {
        lib.conn
            .execute(
                "INSERT INTO files (path, folder, folder_text, name, size, mtime, hash, make, maker)
                 VALUES (CAST(?1 AS BLOB), x'2f', '/', ?1, 1, 1, ?1, ?2, ?3)",
                params![name, make, maker.then_some(make)],
            )
            .unwrap();
    }
    for (r, (key, fills, marked)) in READER_VERSIONS.iter().zip(expected) {
        // Everything read.
        lib.conn
            .execute_batch(&format!(
                "DELETE FROM meta WHERE name GLOB 'reader*';
                 UPDATE files SET style_read = 1, style_failed = 'x', exif_unread = NULL,
                     lift = 0, camera_words = '{{}}', focus = 1,
                     sidecar = CASE WHEN name = '{gcd}' THEN x'2f' END,
                     sidecar_hash = CASE WHEN name IN ('{gcd}', '21.hif') THEN 'h' END;
                 INSERT OR REPLACE INTO looks SELECT id, mtime, x'00', 1 FROM files;"
            ))
            .unwrap();
        let unread = |lib: &Library| -> Vec<(String, String)> {
            lib.conn
                .prepare(&format!("SELECT name, {UNREAD} FROM files ORDER BY name"))
                .unwrap()
                .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
                .unwrap()
                .collect::<rusqlite::Result<_>>()
                .unwrap()
        };
        assert!(unread(&lib).iter().all(|(_, u)| u.is_empty()), "{key}");
        settle_at(&mut lib, &[reader(r.key, raises(1), r.fills, r.rows)]);
        let want: Vec<(String, String)> = rows
            .iter()
            .map(|(name, ..)| {
                let own = marked.contains(&&name[..2]);
                (name.to_string(), if own { fills } else { "" }.to_string())
            })
            .collect();
        assert_eq!(unread(&lib), want, "{key}");
    }
}

/// What each kind of mark leaves unread, a pass over the folder reads,
/// so nothing is left marked. The score is the
/// scorer's, by `focus IS NULL`.
#[test]
fn a_pass_reads_what_each_mark_leaves() {
    let shoot = Shoot::new("readers-each");
    greycard_edit::Sidecar::default()
        .save(&shoot.folder.join("a.tif"))
        .unwrap();
    let mut lib = shoot.open();
    shoot.pass(&mut lib);
    let beside = "sidecar IS NOT NULL AND sidecar_hash IS NULL";
    for (fills, unread, rows) in [
        (Fills::MakerNote, "style_read = 0", 3),
        (Fills::Exif, "exif_unread = 1", 3),
        (Fills::Start, "lift IS NULL", 3),
        (Fills::Words, "camera_words IS NULL", 3),
        (Fills::Sidecar, beside, 1),
    ] {
        assert_eq!(named(&lib, unread), [""; 0], "{fills:?}");
        settle_at(&mut lib, &[reader("test", raises(1), fills, "name <> ''")]);
        assert_eq!(named(&lib, unread).len(), rows, "{fills:?}");
        shoot.pass(&mut lib);
        assert_eq!(named(&lib, unread), [""; 0], "{fills:?}");
        lib.conn
            .execute("DELETE FROM meta WHERE name GLOB 'reader*'", [])
            .unwrap();
    }
    shoot.end(lib);
}
