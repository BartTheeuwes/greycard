//! The census of what a sidecar writes outside its states: the meta,
//! the lines' records and ids, the versions, the marks. The states have
//! their own (`sparse/census.rs`); this is the rest of the file.
//!
//! A field added to one of these types is read past and dropped by
//! every build before it, on its next save, just as a state's field is.
//! So each type is taken apart whole here ([`fields!`], no `..`), and
//! each enum matched with no catch-all arm: a field or a variant added
//! does not compile until it is entered, and then fails a test until
//! it has its line in [`LATER`], saying one of two things:
//!
//! - [`Since::Level`]: an older build must not write a file holding it.
//!   Give it the next feature level in `levels.rs` ([`FILE_LEVELS`])
//!   with what holds it, so the file's write floor rises while it does.
//! - [`Since::Dropped`]: an older build may drop it, and why that costs
//!   no one anything they typed or chose (a record that a later save
//!   makes again, a proof whose absence only costs a check).
//!
//! [`AT_TEN`] is what every build at schema 10 writes (0.13.0 on): read
//! from that build's own types, and never added to.
//!
//! [`FILE_LEVELS`]: crate::levels::FILE_LEVELS

use std::collections::BTreeSet;

use serde_json::Value;

use super::*;
use crate::levels::{CREDIT_LEVEL, FILE_LEVELS, KNOWN, POSITION_LEVEL, START_LEVEL};
use crate::line::{HeadAt, LineOut, Snapshot, SnapshotOut, Step, StepOut};
use crate::meta::{Flag, Label, Laid, Set, Times};
use crate::sync::Revision;
use crate::xmp::{Adopted, Culled};

/// Where a field outside the states stands with an older build.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Since {
    /// A file holding it is written at this feature level.
    Level(u32),
    /// An older build may drop it, for the reason given.
    Dropped(&'static str),
}

/// A type taken apart whole, with no `..`: each field by its name, its
/// key `as` another where the file names it otherwise, and the fields
/// after `never` not written as keys of their own. Gives each written
/// field as `(type, key)`.
macro_rules! fields {
    (@key $f:ident) => { stringify!($f) };
    (@key $f:ident $k:literal) => { $k };
    ($name:literal, $T:ident $(<$lt:lifetime>)? { $($f:ident $(as $k:literal)?),* $(,)? }
        $(never { $($n:ident),* $(,)? })?) => {{
        // A field missing here does not compile, and rustc suggests a
        // `..`: never add one, it takes the take-apart away.
        #[allow(dead_code)]
        fn whole(v: $T $(<$lt>)?) {
            let $T { $($f: _,)* $($($n: _,)*)? } = v;
        }
        vec![$(($name, fields!(@key $f $($k)?))),*]
    }};
}

/// An enum's variants, by an exhaustive `match` with no `_` arm, as
/// `(enum, variant)`.
macro_rules! variants {
    ($name:literal, $T:ident { $($v:ident),+ $(,)? }) => {{
        #[allow(dead_code)]
        fn whole(v: $T) {
            match v {
                $($T::$v => ()),+
            }
        }
        vec![$(($name, stringify!($v))),+]
    }};
}

/// Every field a sidecar writes outside its states, and every variant
/// of an enum written there, as `(type, key)`.
fn census() -> Vec<(&'static str, &'static str)> {
    let mut all = Vec::new();
    // The writers' own structs, beside the types they write: a key made
    // at the write from no field (the floors, the stop) is entered here.
    all.extend(fields!("Sidecar", SidecarOut<'_> {
        floors,
        stop as "history",
        meta,
        meta_at,
        turn,
        shape,
        xmp,
        xmp_shared,
        turn_owed,
        lightroom,
        saved,
        revisions,
        absorbed,
        set_aside,
        versions,
        removed,
        original_at,
    } never {
        // Version 0's line, its keys at the top: `Line` below.
        line,
    }));
    all.extend(fields!("Line", LineOut<'_> {
        current,
        current_label as "step",
        current_exports as "exported",
        current_handed as "handed_over",
        last_export,
        current_id as "id",
        current_parent as "parent",
        history,
        undone,
        line_id,
        head_at,
        snapshots,
        snapshots_removed,
        cleared,
        sources,
        start_id as "start",
    }));
    all.extend(fields!("Step", StepOut<'_> {
        step,
        exported,
        handed_over,
        id,
        parent,
    } never {
        // The state's keys, flattened: `sparse/census.rs`.
        edit,
    }));
    all.extend(fields!("Snapshot", SnapshotOut<'_> {
        id,
        name,
        named,
        taken,
        edit,
    }));
    all.extend(fields!("Stop", Stop { version }));
    // A source is two numbers, a leaf. Were `mask::Pos` given fields,
    // this does not compile until they are taken apart here.
    let _: fn(&crate::line::Sources) -> Option<&[f32; 2]> = |s| s.values().next();
    all.extend(fields!("Floors", Floors { read, write }));
    all.extend(fields!("Sidecar", Sidecar {
        meta,
        meta_at,
        turn,
        shape,
        xmp,
        xmp_shared,
        turn_owed,
        lightroom,
        saved,
        revisions,
        absorbed,
        set_aside,
        versions,
        removed,
        original_at,
    } never {
        // Version 0's line, its keys at the top: `Line` below.
        line,
        newer,
        baseline,
        xmp_read,
        modified,
        on_disk,
        as_revised,
        start,
    }));
    all.extend(fields!("Line", Line {
        // The state: its census is `sparse/census.rs`.
        current,
        current_label as "step",
        current_exports as "exported",
        current_handed as "handed_over",
        last_export,
        current_id as "id",
        current_parent as "parent",
        history,
        undone,
        line_id,
        head_at,
        snapshots,
        snapshots_removed,
        cleared,
        sources,
        start_id as "start",
    } never {
        current_written,
        redo,
        current_order,
        clear_undo,
        clear_redo,
        recorded,
        seeded,
        unread,
    }));
    // A history entry is its state's keys and these beside them.
    all.extend(fields!("Step", Step {
        label as "step",
        exports as "exported",
        handed as "handed_over",
        id,
        parent,
    } never {
        edit,
        order,
        written,
    }));
    all.extend(fields!("Snapshot", Snapshot {
        id,
        name,
        named,
        taken,
        edit,
    } never {
        written,
    }));
    all.extend(fields!(
        "Version",
        Version {
            id,
            name,
            made,
            named,
            line,
        }
    ));
    all.extend(fields!(
        "Exported",
        Exported {
            file,
            preset,
            at,
            fingerprint,
            bytes,
            hash,
        }
    ));
    all.extend(fields!("HandedOver", HandedOver { app, at }));
    all.extend(fields!("HeadAt", HeadAt { at, install }));
    all.extend(fields!("Measured", Measured { turn, aspect }));
    all.extend(fields!(
        "Meta",
        Meta {
            rating,
            flag,
            label,
            keywords,
            title,
            caption,
            sublocation,
            city,
            state,
            country,
            time_shift,
            position,
            credit,
        }
    ));
    all.extend(fields!(
        "Times",
        Times {
            rating,
            flag,
            label,
            keywords,
            title,
            caption,
            sublocation,
            city,
            state,
            country,
            turn,
            time_shift,
            position,
            credit,
        }
    ));
    all.extend(fields!(
        "Laid",
        Laid {
            rating,
            flag,
            label,
            keywords,
            title,
            caption,
        }
    ));
    all.extend(fields!(
        "Adopted",
        Adopted {
            file,
            len,
            hash,
            place,
            paths,
            credit,
            contact,
            unturned,
        } never {
            said,
            stood,
        }
    ));
    all.extend(fields!("Culled", Culled { rating, label }));
    // Written as one string each, their parts in order.
    all.extend(fields!("Set", Set { at, rev, was }));
    all.extend(fields!("Revision", Revision { at, hash, host }));
    all.extend(variants!("Flag", Flag { None, Pick, Reject }));
    all.extend(variants!(
        "Label",
        Label {
            None,
            Red,
            Yellow,
            Green,
            Blue,
            Purple,
        }
    ));
    all
}

/// What a build at schema 10 (0.13.0, 0.13.1) writes outside the
/// states. Never added to: a field after it has its line in [`LATER`].
const AT_TEN: &[(&str, &str)] = &[
    ("Sidecar", "floors"),
    ("Sidecar", "history"),
    ("Stop", "version"),
    ("Floors", "read"),
    ("Floors", "write"),
    ("Sidecar", "meta"),
    ("Sidecar", "meta_at"),
    ("Sidecar", "turn"),
    ("Sidecar", "shape"),
    ("Sidecar", "xmp"),
    ("Sidecar", "xmp_shared"),
    ("Sidecar", "turn_owed"),
    ("Sidecar", "lightroom"),
    ("Sidecar", "saved"),
    ("Sidecar", "revisions"),
    ("Sidecar", "absorbed"),
    ("Sidecar", "set_aside"),
    ("Sidecar", "versions"),
    ("Sidecar", "removed"),
    ("Sidecar", "original_at"),
    ("Line", "current"),
    ("Line", "step"),
    ("Line", "exported"),
    ("Line", "last_export"),
    ("Line", "id"),
    ("Line", "parent"),
    ("Line", "history"),
    ("Line", "undone"),
    ("Line", "line_id"),
    ("Line", "head_at"),
    ("Line", "snapshots"),
    ("Line", "snapshots_removed"),
    ("Line", "sources"),
    ("Step", "step"),
    ("Step", "exported"),
    ("Step", "id"),
    ("Step", "parent"),
    ("Snapshot", "id"),
    ("Snapshot", "name"),
    ("Snapshot", "named"),
    ("Snapshot", "taken"),
    ("Snapshot", "edit"),
    ("Version", "id"),
    ("Version", "name"),
    ("Version", "made"),
    ("Version", "named"),
    ("Version", "line"),
    ("Exported", "file"),
    ("Exported", "preset"),
    ("Exported", "at"),
    ("HeadAt", "at"),
    ("HeadAt", "install"),
    ("Measured", "turn"),
    ("Measured", "aspect"),
    ("Meta", "rating"),
    ("Meta", "flag"),
    ("Meta", "label"),
    ("Meta", "keywords"),
    ("Meta", "title"),
    ("Meta", "caption"),
    ("Meta", "time_shift"),
    ("Times", "rating"),
    ("Times", "flag"),
    ("Times", "label"),
    ("Times", "keywords"),
    ("Times", "title"),
    ("Times", "caption"),
    ("Times", "turn"),
    ("Times", "time_shift"),
    ("Laid", "rating"),
    ("Laid", "flag"),
    ("Laid", "label"),
    ("Laid", "keywords"),
    ("Laid", "title"),
    ("Laid", "caption"),
    ("Adopted", "file"),
    ("Adopted", "len"),
    ("Adopted", "hash"),
    ("Culled", "rating"),
    ("Culled", "label"),
    ("Set", "at"),
    ("Set", "rev"),
    ("Set", "was"),
    ("Revision", "at"),
    ("Revision", "hash"),
    ("Revision", "host"),
    ("Flag", "None"),
    ("Flag", "Pick"),
    ("Flag", "Reject"),
    ("Label", "None"),
    ("Label", "Red"),
    ("Label", "Yellow"),
    ("Label", "Green"),
    ("Label", "Blue"),
    ("Label", "Purple"),
];

const RECORD: &str = "a record of a raw handed over; the history shows one fewer row";
/// `queue::ours` finds no record holding the file there, so the window
/// asks before writing over it, as over any file it did not write; in a
/// set answered Keep both, `queue::resolve` writes beside it
/// (`name-1.jpg`) rather than passing it over or replacing it.
const PROOF: &str = "the export's file is no longer known as ours: the window asks before \
                     writing over it, and Keep both writes beside it as name-1";

/// The fields and variants added since schema 10, outside the states:
/// each with its level, or why an older build may drop it.
const LATER: &[(&str, &str, Since)] = &[
    // 0.14.0: typed by the user, and in no other file.
    ("Meta", "sublocation", Since::Level(11)),
    ("Meta", "city", Since::Level(11)),
    ("Meta", "state", Since::Level(11)),
    ("Meta", "country", Since::Level(11)),
    // When each was set: a join tells a cleared word from one never
    // typed by it.
    ("Times", "sublocation", Since::Level(11)),
    ("Times", "city", Since::Level(11)),
    ("Times", "state", Since::Level(11)),
    ("Times", "country", Since::Level(11)),
    // Where the frame was taken, a place or withheld, and when it was
    // set: typed or chosen by the user (a GPX track, a paste, Clear
    // position), and in no other file of ours.
    ("Meta", "position", Since::Level(POSITION_LEVEL)),
    ("Times", "position", Since::Level(POSITION_LEVEL)),
    // Who made the frame and its rights, and when they were set.
    ("Meta", "credit", Since::Level(CREDIT_LEVEL)),
    ("Times", "credit", Since::Level(CREDIT_LEVEL)),
    // 0.14.0: the hand-overs to another app (Edit in).
    ("Line", "handed_over", Since::Dropped(RECORD)),
    ("Step", "handed_over", Since::Dropped(RECORD)),
    ("HandedOver", "app", Since::Dropped(RECORD)),
    ("HandedOver", "at", Since::Dropped(RECORD)),
    // 0.14.0: Clear history's tombstones. An older build's save drops
    // them, so a join with a copy that still holds the cleared states
    // brings that history back: a clear undone, nothing typed lost.
    (
        "Line",
        "cleared",
        Since::Dropped(
            "a join with a copy that still holds the cleared states brings them back: the clear \
             is undone, nothing typed is lost",
        ),
    ),
    // 0.16.0: the state a default preset started the line at: what the
    // edited mark and Reset go by, and in no other file.
    ("Line", "start", Since::Level(START_LEVEL)),
    // 0.14.0: an export's proofs.
    ("Exported", "fingerprint", Since::Dropped(PROOF)),
    ("Exported", "bytes", Since::Dropped(PROOF)),
    ("Exported", "hash", Since::Dropped(PROOF)),
    // 0.14.0: whether an XMP mark's location was taken. Dropped, the
    // mark says it was not, and the location is taken once more.
    (
        "Adopted",
        "place",
        Since::Dropped("the packet's location is taken once more"),
    ),
    // 0.15.0: whether an XMP mark's keyword paths were read. Dropped,
    // the mark says they were not, and the keywords are taken again
    // with their paths while still what the flat reading gave.
    (
        "Adopted",
        "paths",
        Since::Dropped("the packet's keyword paths are taken once more"),
    ),
    // Whether an XMP mark's credit was read, as its location.
    (
        "Adopted",
        "credit",
        Since::Dropped("the packet's credit is taken once more"),
    ),
    // Whether its creator's phone and address and its data mining were
    // read, the same.
    (
        "Adopted",
        "contact",
        Since::Dropped("the packet's contact and data mining are taken once more"),
    ),
    // 0.15.1: a turn in the XMP that could not be taken yet. Dropped, it
    // is not taken, as in every build before.
    (
        "Adopted",
        "unturned",
        Since::Dropped("the XMP keeps the turn, and any later write of it there is taken"),
    ),
];

/// Every field and variant outside the states is schema 10's or has its
/// line in [`LATER`], never both, and each line is a field: a field
/// added does not compile until it is in [`census`], and then fails
/// here until it is decided.
#[test]
fn every_field_outside_the_states_is_at_ten_or_decided() {
    let census: BTreeSet<_> = census().into_iter().collect();
    let ten: BTreeSet<_> = AT_TEN.iter().copied().collect();
    let later: BTreeSet<_> = LATER.iter().map(|(t, k, _)| (*t, *k)).collect();
    assert_eq!(ten.len(), AT_TEN.len(), "a line twice in AT_TEN");
    assert_eq!(later.len(), LATER.len(), "a line twice in LATER");
    if let Some(both) = ten.intersection(&later).next() {
        panic!("{both:?} is schema 10's and later's");
    }
    let decided: BTreeSet<_> = ten.union(&later).copied().collect();
    if let Some((t, k)) = census.difference(&decided).next() {
        panic!(
            "{t}.{k} is written outside the states and undecided: give it its line in LATER \
             (sidecar/census.rs), a level from levels.rs's FILE_LEVELS if an older build must \
             not drop it, or why it may"
        );
    }
    if let Some((t, k)) = decided.difference(&census).next() {
        panic!("{t}.{k} is in the census's tables and is no field");
    }
}

/// Each level [`LATER`] gives is one a [`FILE_LEVELS`] entry hands out,
/// and known here.
#[test]
fn every_later_level_is_a_file_level() {
    for (t, k, since) in LATER {
        if let Since::Level(n) = since {
            assert!(
                *n > crate::VERSION && *n <= KNOWN,
                "{t}.{k}: level {n} is not one this build knows"
            );
            assert!(
                FILE_LEVELS.iter().any(|l| l.level == *n),
                "{t}.{k}: no FILE_LEVELS entry gives level {n}; add one with what holds it"
            );
        }
    }
}

/// A sidecar with every field outside the states written, as JSON.
fn full() -> Value {
    let export = serde_json::json!({
        "file": "/out/a.jpg", "preset": "Web", "at": 5,
        "fingerprint": "f", "bytes": 3, "hash": "h"
    });
    let handed = serde_json::json!([{"app": "Other", "at": 6}]);
    let set = |at: u64| Value::String(format!("{at} e011fcfbfec2185079e2ec0835dfbfcd 1286f4d5"));
    let mut meta_at = serde_json::Map::new();
    for k in [
        "rating",
        "flag",
        "label",
        "keywords",
        "title",
        "caption",
        "sublocation",
        "city",
        "state",
        "country",
        "turn",
        "time_shift",
        "position",
        "credit",
    ] {
        meta_at.insert(k.into(), set(100));
    }
    serde_json::json!({
        "floors": {"read": 10, "write": 10},
        "current": {"version": 10, "light": {"exposure": 0.5}},
        "step": "A preset",
        "exported": [export],
        "handed_over": handed,
        "last_export": export,
        "id": "c",
        "parent": "b",
        "history": [
            {"version": 10, "id": "a"},
            {"version": 10, "light": {"exposure": 0.25}, "id": "b", "parent": "a",
             "step": "A look", "exported": [export], "handed_over": handed}
        ],
        "undone": ["z"],
        "line_id": "L",
        "head_at": {"at": 7, "install": "i"},
        "snapshots": [{"id": "s", "name": "Snap", "named": 8, "taken": 4,
                       "edit": {"version": 10}}],
        "snapshots_removed": {"t": 9},
        "cleared": {"y": 9},
        "start": "a",
        "sources": {"k": [0.1, 0.2]},
        "meta": {"rating": 3, "flag": "pick", "label": "red", "keywords": ["k"],
                 "title": "T", "caption": "C", "sublocation": "Bryggen", "city": "Bergen",
                 "state": "Vestland", "country": "Norway", "time_shift": 60,
                 "position": {"lat": 60.397, "lon": 5.324, "alt": 12.5},
                 "credit": {"creator": ["A. Photographer"], "copyright": "© A. Photographer"}},
        "meta_at": meta_at,
        "turn": 1,
        "xmp": {"file": "a.xmp", "len": 3, "hash": "h", "place": true, "paths": true, "credit": true, "contact": true, "unturned": 1},
        "xmp_shared": {"rating": 2, "label": "Red"},
        "turn_owed": 1,
        "lightroom": {"rating": 3, "flag": "pick", "label": "red", "keywords": ["k"],
                      "title": "T", "caption": "C"},
        "saved": 4,
        "revisions": ["0123456789abcdef0123456789abcdef 1 host"],
        "absorbed": ["00112233445566778899aabbccddeeff"],
        "set_aside": ["ffeeddccbbaa99887766554433221100"],
        "versions": [{"id": "v", "name": "V", "made": 2, "named": 3,
                      "line": {"current": {"version": 10}, "id": "vc", "line_id": "v"}}],
        "removed": {"w": 5},
        "original_at": 6
    })
}

/// [`full`] with no recorded state on any line: what a line nobody
/// developed writes (its records, its sources), and the stop a build
/// before floors is refused by, which the location's level asks for.
fn full_unrecorded() -> Value {
    let mut v = full();
    let o = v.as_object_mut().unwrap();
    o.remove("current");
    o.remove("history");
    v["versions"][0]["line"]
        .as_object_mut()
        .unwrap()
        .remove("current");
    v
}

/// The keys of `v` outside its states: a state's (`current`, a
/// snapshot's `edit`) and a map's keys are not walked into, and of a
/// history entry only the keys [`Step`] writes beside its state. A line
/// with no state writes no history but the stop, walked whole.
fn keys_outside_states(v: &Value, out: &mut BTreeSet<String>) {
    const STATES: [&str; 2] = ["current", "edit"];
    const MAPS: [&str; 4] = ["removed", "snapshots_removed", "cleared", "sources"];
    // A value written as an object of its own: the meta's position and
    // its credit.
    const LEAVES: [&str; 2] = ["position", "credit"];
    let step: BTreeSet<&str> = census()
        .into_iter()
        .filter(|(t, _)| *t == "Step")
        .map(|(_, k)| k)
        .collect();
    match v {
        Value::Object(o) => {
            for (k, x) in o {
                out.insert(k.clone());
                if STATES.contains(&k.as_str())
                    || MAPS.contains(&k.as_str())
                    || LEAVES.contains(&k.as_str())
                {
                    continue;
                }
                if k == "history" && o.contains_key("current") {
                    for entry in x.as_array().into_iter().flatten() {
                        for (sk, sx) in entry.as_object().into_iter().flatten() {
                            if step.contains(sk.as_str()) {
                                out.insert(sk.clone());
                                keys_outside_states(sx, out);
                            }
                        }
                    }
                    continue;
                }
                keys_outside_states(x, out);
            }
        }
        Value::Array(a) => a.iter().for_each(|x| keys_outside_states(x, out)),
        _ => {}
    }
}

/// The census's keys are the keys this build writes: a sidecar with
/// every field, read and written back with its states and without
/// them, writes each of them, and none else. A meta time and a revision
/// are written as one string each, and the frame's shape only while a
/// state needs it. Each source is two numbers.
#[test]
fn the_census_is_what_this_build_writes() {
    let mut keys = BTreeSet::new();
    for (name, json) in [("full", full()), ("unrecorded", full_unrecorded())] {
        let s = Sidecar::from_value(json, &Edit::default()).unwrap();
        let written: Value = serde_json::from_str(&s.to_json()).unwrap();
        for sources in [
            &written["sources"],
            &written["versions"][0]["line"]["sources"],
        ] {
            for pos in sources.as_object().into_iter().flatten().map(|(_, p)| p) {
                let pos = pos.as_array().unwrap();
                assert!(pos.len() == 2 && pos.iter().all(Value::is_number), "{name}");
            }
        }
        let mut these = BTreeSet::new();
        keys_outside_states(&written, &mut these);
        if name == "unrecorded" {
            assert_eq!(
                written["history"],
                serde_json::json!([{"version": 10}]),
                "the stop: {written:#}"
            );
        }
        keys.extend(these);
    }
    let objects: BTreeSet<String> = census()
        .into_iter()
        .filter(|(t, _)| !["Set", "Revision", "Measured", "Flag", "Label"].contains(t))
        .filter(|(t, k)| (*t, *k) != ("Sidecar", "shape"))
        .map(|(_, k)| k.to_string())
        .collect();
    assert_eq!(keys, objects);
}

/// A sidecar holding a field [`LATER`] gives a level is written at that
/// level at least: the full one, at the highest.
#[test]
fn the_full_sidecar_is_written_at_its_fields_highest_level() {
    let s = Sidecar::from_value(full(), &Edit::default()).unwrap();
    let highest = LATER
        .iter()
        .filter_map(|(.., since)| match since {
            Since::Level(n) => Some(*n),
            Since::Dropped(_) => None,
        })
        .max()
        .unwrap_or(crate::VERSION);
    assert!(s.floors().write >= highest, "{:?}", s.floors());
}

/// Where a type with a field at a level sits in the file, for
/// [`each_later_field_alone_raises_its_level`]; the file's own line is
/// the top of it, "".
const PLACES: &[(&str, &str)] = &[("Meta", "meta"), ("Times", "meta_at"), ("Line", "")];

/// Each field [`LATER`] gives a level, set alone on a sidecar that holds
/// nothing else (a time alone too), with a state and without, is written
/// at that level, and read back holding it.
#[test]
fn each_later_field_alone_raises_its_level() {
    let full = full();
    for (t, k, since) in LATER {
        let Since::Level(n) = since else {
            continue;
        };
        let place = PLACES
            .iter()
            .find(|(ty, _)| ty == t)
            .unwrap_or_else(|| panic!("{t}.{k}: say where {t} sits in PLACES"))
            .1;
        for recorded in [false, true] {
            // A line with no state holds nothing of its own.
            if *t == "Line" && !recorded {
                continue;
            }
            let mut plain = Sidecar::default();
            if recorded {
                plain.record(crate::testing::exposed(0.5));
            }
            let mut v: Value = serde_json::from_str(&plain.to_json()).unwrap();
            assert_eq!(v["floors"]["write"], crate::VERSION, "{t}.{k}");
            let at = |v: &Value| match place {
                "" => v[*k].clone(),
                place => v[place][*k].clone(),
            };
            match place {
                "" => v[*k] = at(&full),
                place => v[place] = serde_json::json!({ *k: at(&full) }),
            }
            let s = Sidecar::from_value(v, &Edit::default()).unwrap();
            assert_eq!(s.floors().write, *n, "{t}.{k}, recorded {recorded}");
            let back: Value = serde_json::from_str(&s.to_json()).unwrap();
            assert_eq!(at(&back), at(&full), "{t}.{k}");
        }
    }
}
