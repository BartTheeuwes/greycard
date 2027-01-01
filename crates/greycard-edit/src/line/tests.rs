use super::*;

/// Issue 469: a record's file is named by what follows its last
/// separator of either system, so a record written on Windows is
/// found on macOS or Linux and one written there on Windows.
#[test]
fn a_record_names_its_file_whichever_system_wrote_it() {
    assert_eq!(file_name_of(r"C:\shoot\R.jpg"), "R.jpg");
    assert_eq!(file_name_of("/Users/me/shoot/R.jpg"), "R.jpg");
    assert_eq!(file_name_of(r"\\nas\photos/shoot\R.jpg"), "R.jpg");
    assert_eq!(file_name_of("R.jpg"), "R.jpg");
    let mut line = Line::of(Edit::default(), 0).unwrap();
    let edit = line.current().clone();
    for (file, at) in [(r"C:\shoot\R.jpg", 1), ("/Users/me/shoot/S.JPG", 2)] {
        assert!(line.record_export(
            &edit,
            Exported {
                file: file.into(),
                preset: None,
                at,
                fingerprint: None,
                bytes: Some(1),
                hash: Some("h".into()),
            }
        ));
    }
    let named = |n: &str| {
        line.exports_named(std::ffi::OsStr::new(n))
            .map(|e| e.file.clone())
            .collect::<std::collections::HashSet<String>>()
    };
    assert_eq!(
        named("R.jpg"),
        [r"C:\shoot\R.jpg".to_string()].into(),
        "Windows's"
    );
    assert_eq!(
        named("s.jpg"),
        ["/Users/me/shoot/S.JPG".to_string()].into(),
        "any case"
    );
    assert!(named("shoot").is_empty());
}
use crate::testing::{exposed, scratch};
use crate::{
    Adjustment, Preset, Section, Sidecar, WhiteBalance, apply_preset_into, baseline, describe,
    geometry, sync_into,
};

/// The history list shows the newest step first, and undo leaves
/// the undone ones below the current one rather than dropping
/// them, so the mapping is over the whole line and not over what
/// is still in force.
#[test]
fn a_row_of_the_newest_first_list_names_a_state() {
    let mut sidecar = Sidecar::default();
    for exposure in [1.0, 2.0, 3.0] {
        let mut edit = Edit::default();
        edit.light.exposure = exposure;
        assert!(sidecar.record(edit));
    }
    assert_eq!(sidecar.states(), 4);
    // Row 0 is the newest state, the last row the oldest.
    assert_eq!(sidecar.state_at_row(0), Some(3));
    assert_eq!(sidecar.state_at_row(3), Some(0));
    assert_eq!(sidecar.state_at_row(4), None);
    // A list with nothing chosen reports -1.
    assert_eq!(sidecar.state_at_row(-1), None);
    // Undone steps stay in the list, so the rows do not move.
    assert!(sidecar.undo());
    assert_eq!(sidecar.states(), 4);
    assert_eq!(sidecar.state_at_row(0), Some(3));
    assert_eq!(
        sidecar.state(sidecar.state_at_row(1).unwrap()).unwrap(),
        sidecar.state(sidecar.position()).unwrap()
    );
}

#[test]
fn undo_and_redo_walk_the_history() {
    let mut sidecar = Sidecar::default();
    for exposure in [1.0, 2.0, 3.0] {
        let mut e = Edit::default();
        e.light.exposure = exposure;
        sidecar.record(e);
    }
    assert!(sidecar.undo());
    assert_eq!(sidecar.current.light.exposure, 2.0);
    assert!(sidecar.undo());
    assert_eq!(sidecar.current.light.exposure, 1.0);
    assert!(sidecar.redo());
    assert_eq!(sidecar.current.light.exposure, 2.0);
    // A new state after an undo forgets what was undone.
    let mut e = Edit::default();
    e.light.exposure = 5.0;
    sidecar.record(e);
    assert!(!sidecar.redo());
    assert_eq!(sidecar.history.len(), 3);
    for _ in 0..3 {
        assert!(sidecar.undo());
    }
    assert!(!sidecar.undo());
    assert_eq!(sidecar.current, Edit::default());
}

#[test]
fn go_to_walks_either_way_and_keeps_what_lies_past() {
    let mut sidecar = Sidecar::default();
    for exposure in [1.0, 2.0, 3.0] {
        let mut e = Edit::default();
        e.light.exposure = exposure;
        sidecar.record(e);
    }
    // Four states: the default, then 1, 2, 3; the current is last.
    assert_eq!(sidecar.states(), 4);
    assert_eq!(sidecar.position(), 3);
    assert!(sidecar.go_to(1));
    assert_eq!(sidecar.current.light.exposure, 1.0);
    assert_eq!(sidecar.position(), 1);
    assert_eq!(sidecar.states(), 4);
    // Every state is still there to read, in order.
    let exposures: Vec<f32> = (0..4)
        .map(|i| sidecar.state(i).unwrap().light.exposure)
        .collect();
    assert_eq!(exposures, [0.0, 1.0, 2.0, 3.0]);
    assert!(sidecar.state(4).is_none());
    assert!(sidecar.go_to(3));
    assert_eq!(sidecar.current.light.exposure, 3.0);
    assert!(!sidecar.go_to(3));
    // Past the end stops at the end.
    assert!(sidecar.go_to(0));
    assert!(sidecar.go_to(9));
    assert_eq!(sidecar.position(), 3);
}

#[test]
fn the_cap_keeps_the_earliest_state() {
    let mut sidecar = Sidecar::default();
    let mut first = Edit::default();
    first.light.exposure = -9.0;
    sidecar.record(first.clone());
    for i in 0..(HISTORY + 20) {
        let mut e = Edit::default();
        e.light.exposure = i as f32;
        sidecar.record(e);
    }
    assert_eq!(sidecar.history.len(), HISTORY);
    assert_eq!(sidecar.history[0], Edit::default());
    assert_eq!(sidecar.history[1].edit.light.exposure, 20.0);
}

/// A snapshot renamed on one copy is kept under both names, and
/// each name has one id whichever copy is newer and in whatever order
/// three copies join (§724): a tombstone names one snapshot
/// everywhere.
#[test]
fn a_renamed_snapshot_s_two_ids_do_not_hang_on_the_join_s_order() {
    let mut base = Sidecar::default();
    base.record(crate::testing::exposed(1.0));
    base.take_snapshot("Snapshot 1", 1_700_000_000);
    let stamp = |s: &mut Sidecar, at: u64, host: &str| {
        s.revisions.push(crate::sync::Revision {
            hash: format!("{:032x}", at),
            at,
            host: host.into(),
        });
    };
    let (mut a, mut b, mut c) = (base.clone(), base.clone(), base.clone());
    assert!(a.rename_snapshot(0, "Renamed"));
    stamp(&mut a, 200, "a");
    stamp(&mut b, 100, "b");
    stamp(&mut c, 300, "c");
    let ids = |s: &Sidecar| {
        let mut v: Vec<(String, String)> = s
            .snapshots
            .iter()
            .map(|x| (x.name.clone(), x.id.clone()))
            .collect();
        v.sort();
        v
    };
    let ab = crate::sync::join(&a, &b);
    let ac = crate::sync::join(&a, &c);
    assert_eq!(ab.snapshots.len(), 2);
    assert_eq!(ids(&ab), ids(&ac), "a newer than b, c newer than a: alike");
    assert_eq!(ids(&crate::sync::join(&b, &a)), ids(&ab));
    let three = [
        crate::sync::join(&ab, &c),
        crate::sync::join(&c, &ab),
        crate::sync::join(&crate::sync::join(&b, &c), &a),
    ];
    for j in &three {
        assert_eq!(ids(j), ids(&ab));
    }
    // The one not renamed keeps the id it was taken with.
    let kept = ab
        .snapshots
        .iter()
        .find(|s| s.name == "Snapshot 1")
        .unwrap();
    assert_eq!(kept.id, base.snapshots[0].id);
}

/// What was undone is written (§724): the redo stack as it stands,
/// and what a new step left of it; read back as undone, never to
/// redo; each once by id, the last [`HISTORY`]; a join keeps both
/// copies' less what it holds.
#[test]
fn undone_states_are_written_and_never_redone_across_a_read() {
    let mut s = Sidecar::default();
    for x in [1.0, 2.0, 3.0] {
        s.record(crate::testing::exposed(x));
    }
    assert!(s.undo());
    let undone_id = s.redo[0].id.clone().unwrap();
    // On the redo stack: written as an undone id, read back as one.
    let json = s.to_json();
    let back = Sidecar::from_json(&json, &Edit::default()).unwrap();
    assert!(back.redo.is_empty());
    assert_eq!(back.undone, vec![undone_id.clone()]);
    assert_eq!(back, s, "the redo stack is what the file holds as undone");
    // Only the id: nothing of the state undone is in the file.
    let file: serde_json::Value = serde_json::from_str(&json).unwrap();
    assert_eq!(file["undone"], serde_json::json!([undone_id]));
    assert!(!json.contains("3.0"), "{json}");
    // A new step leaves it undone.
    s.record(crate::testing::exposed(4.0));
    assert!(s.redo.is_empty());
    assert_eq!(s.undone, vec![undone_id.clone()]);
    // At most the cap, each once.
    let mut many = s.clone();
    for n in 0..(HISTORY + 5) {
        many.record(crate::testing::exposed(10.0 + n as f32));
        assert!(many.undo());
        many.record(crate::testing::exposed(500.0 + n as f32));
    }
    assert_eq!(many.undone.len(), HISTORY);
    // A join: both copies' undone, less what the join holds.
    let mut there = s.clone();
    there.undone.clear();
    assert!(there.redo.is_empty());
    let j = crate::sync::join(&s, &there);
    assert!(j.undone.contains(&undone_id));
    let held = j.held_ids();
    assert!(j.undone.iter().all(|u| !held.contains(u.as_str())));
    // An entry that is no id, from a later build, is passed over.
    let mut later: serde_json::Value = serde_json::from_str(&json).unwrap();
    later["undone"] = serde_json::json!([{"delta": 1}, undone_id, 7]);
    let read = Sidecar::from_json(&later.to_string(), &Edit::default()).unwrap();
    assert_eq!(read.undone, vec![undone_id]);
}

/// Record 1, 2, 3; undo; record 3 again: the same state, made from
/// the same one, has the same id. It is live, so no undone id names
/// it, at the step, in the file, or read back from one that has it.
#[test]
fn an_undone_id_never_names_a_state_the_line_holds() {
    let mut s = Sidecar::default();
    for x in [1.0, 2.0, 3.0] {
        s.record(crate::testing::exposed(x));
    }
    assert!(s.undo());
    let three = s.redo[0].id.clone().unwrap();
    assert!(s.record(crate::testing::exposed(3.0)));
    assert_eq!(s.line.current_id.as_deref(), Some(three.as_str()));
    assert!(s.undone.is_empty(), "{:?}", s.undone);
    let json = s.to_json();
    let file: serde_json::Value = serde_json::from_str(&json).unwrap();
    assert!(file.get("undone").is_none(), "{json}");
    // A file that names it anyway reads it as none.
    let mut named = file.clone();
    named["undone"] = serde_json::json!([three]);
    let read = Sidecar::from_json(&named.to_string(), &Edit::default()).unwrap();
    assert!(read.undone.is_empty());
}

/// A line's head says when and where it last moved (§724): a
/// record, an undo, a redo, each. Written and read back; a join
/// keeps the later of two; a line nobody developed writes none.
#[test]
fn a_line_s_head_says_when_and_where_it_last_moved() {
    let mut s = Sidecar::default();
    assert!(s.head_at.is_none());
    // This thread's install id, cleared at the end: nothing
    // process-wide is set.
    crate::testing::INSTALL.set(Some("00c0ffee00c0ffee".into()));
    s.record(crate::testing::exposed(1.0));
    let h = s.head_at.clone().expect("a record moves it");
    assert_eq!(h.install, "00c0ffee00c0ffee");
    assert!(h.at > 1_700_000_000);
    // Nothing of the machine's name is written.
    assert!(!s.to_json().contains(&crate::sync::host()) || crate::sync::host().is_empty());
    s.line.head_at = None;
    assert!(s.undo());
    assert!(s.head_at.is_some(), "an undo moves it");
    s.line.head_at = None;
    assert!(s.redo());
    assert!(s.head_at.is_some(), "a redo moves it");
    assert!(s.to_json().contains("\"head_at\""));
    let back = Sidecar::from_json(&s.to_json(), &Edit::default()).unwrap();
    assert_eq!(back.head_at, s.head_at);
    let at = |at: u64, install: &str| {
        Some(HeadAt {
            at,
            install: install.into(),
        })
    };
    let (mut older, mut newer) = (back.clone(), back.clone());
    older.line.head_at = at(5, "there");
    newer.line.head_at = at(9, "here");
    for j in [
        crate::sync::join(&older, &newer),
        crate::sync::join(&newer, &older),
    ] {
        assert_eq!(j.head_at, at(9, "here"));
    }
    let mut nobody = Sidecar::default();
    nobody.line.head_at = at(1, "x");
    crate::testing::INSTALL.set(None);
    assert!(!nobody.to_json().contains("head_at"));
}

/// A snapshot's id is its own from when it is taken, kept through a
/// rename, whose time is kept; a removal leaves a tombstone; and a
/// file with none is given the same ids by every read (§724).
#[test]
fn a_snapshot_keeps_its_id_through_a_rename_and_leaves_a_tombstone() {
    let mut s = Sidecar::default();
    s.record(crate::testing::exposed(1.0));
    // The same state kept twice in one second: two ids.
    s.take_snapshot("A", 1_700_000_000);
    s.take_snapshot("B", 1_700_000_000);
    let (a, b) = (s.snapshots[0].id.clone(), s.snapshots[1].id.clone());
    assert_ne!(a, b);
    assert_eq!(s.snapshots[0].named, 0);
    assert!(s.rename_snapshot(0, " Warm "));
    assert!(!s.rename_snapshot(0, "Warm"));
    assert!(!s.rename_snapshot(0, "  "));
    assert!(!s.rename_snapshot(5, "x"));
    assert_eq!(
        (s.snapshots[0].id.as_str(), s.snapshots[0].name.as_str()),
        (a.as_str(), "Warm")
    );
    assert!(s.snapshots[0].named > 1_700_000_000);
    let gone = s.remove_snapshot(1).unwrap();
    assert_eq!(gone.id, b);
    assert!(s.remove_snapshot(1).is_none());
    assert!(s.snapshots_removed.contains_key(&b));
    // Written and read back: the id, the rename's time, the tombstone.
    let json = s.to_json();
    assert!(json.contains("\"snapshots_removed\""));
    let back = Sidecar::from_json(&json, &Edit::default()).unwrap();
    assert_eq!(back.snapshots, s.snapshots);
    assert_eq!(back.snapshots_removed, s.snapshots_removed);
    // A file whose snapshots have no ids: each read gives the same,
    // the same state twice in one second two of them.
    let old = r#"{"current":{"version":10,"light":{"exposure":1.0}},
            "snapshots":[{"name":"x","taken":5,"edit":{"version":10}},
                         {"name":"y","taken":5,"edit":{"version":10}}]}"#;
    let (one, two) = (
        Sidecar::from_json(old, &Edit::default()).unwrap(),
        Sidecar::from_json(old, &Edit::default()).unwrap(),
    );
    assert_eq!(one.snapshots[0].id, two.snapshots[0].id);
    assert_ne!(one.snapshots[0].id, one.snapshots[1].id);
    assert!(!one.snapshots[1].id.is_empty());
    // A join: both copies' tombstones, at the later time, but for a
    // snapshot the join keeps (§243: the other copy has it), whose
    // tombstone goes; one renamed on one copy kept under both names,
    // by ids of their own.
    let mut here = one.clone();
    let mut there = one.clone();
    here.remove_snapshot(1);
    there.rename_snapshot(0, "z");
    there.snapshots_removed.insert("gone".into(), 9);
    let j = crate::sync::join(&here, &there);
    assert!(j.snapshots.iter().any(|s| s.id == one.snapshots[1].id));
    assert!(!j.snapshots_removed.contains_key(&one.snapshots[1].id));
    assert_eq!(j.snapshots_removed.get("gone"), Some(&9));
    let names: Vec<_> = j.snapshots.iter().map(|s| s.name.as_str()).collect();
    assert!(names.contains(&"x") && names.contains(&"z"), "{names:?}");
    let mut ids: Vec<_> = j.snapshots.iter().map(|s| &s.id).collect();
    ids.sort();
    ids.dedup();
    assert_eq!(ids.len(), j.snapshots.len());
}

#[test]
fn snapshots_are_kept_named_restored_as_a_step_and_written() {
    let mut sidecar = Sidecar::default();
    let mut e = Edit::default();
    e.light.exposure = 1.0;
    sidecar.record(e.clone());
    assert_eq!(sidecar.take_snapshot("Bright", 1_700_000_000), 0);
    let mut e2 = Edit::default();
    e2.light.exposure = -1.0;
    sidecar.record(e2);
    // Restoring is a step forward, not a step back.
    assert!(sidecar.restore_snapshot(0));
    assert_eq!(sidecar.current, e);
    assert_eq!(sidecar.history.len(), 3);
    assert!(!sidecar.restore_snapshot(0));
    assert!(!sidecar.restore_snapshot(7));
    assert!(sidecar.undo());
    assert_eq!(sidecar.current.light.exposure, -1.0);
    // The snapshot is written and read back; an old sidecar
    // without any reads as none.
    let dir = std::env::temp_dir().join(format!("greycard-snap-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let raw = dir.join("IMG_0002.CR3");
    sidecar.save(&raw).unwrap();
    let back = Sidecar::load_as_file(&raw).unwrap().unwrap();
    assert_eq!(back.snapshots, sidecar.snapshots);
    assert_eq!(back.snapshots[0].name, "Bright");
    std::fs::write(
        Sidecar::path_for(&raw),
        r#"{"current":{"version":1},"history":[]}"#,
    )
    .unwrap();
    let old = Sidecar::load_as_file(&raw).unwrap().unwrap();
    assert!(old.snapshots.is_empty());
    // A snapshot's edit is migrated as the current one is.
    std::fs::write(
        Sidecar::path_for(&raw),
        r#"{"current":{"version":1},"snapshots":[{"name":"x","taken":0,"edit":{"version":1,"noise":{"enabled":true}}}]}"#,
    )
    .unwrap();
    let migrated = Sidecar::load_as_file(&raw).unwrap().unwrap();
    assert!(migrated.snapshots[0].edit.noise.profiled);
    greycard_core::testing::remove_dir_retry(&dir);
}

/// A labeled step is written with its words and read back with
/// them, the current state's and a history state's alike; a step
/// without words writes no `step` key, so a sidecar with no
/// labels writes as one did before labels existed.
#[test]
fn a_labelled_step_round_trips_and_an_unlabelled_one_writes_as_before() {
    let mut sidecar = Sidecar::default();
    sidecar.record(exposed(0.5));
    assert!(sidecar.record_as(exposed(1.0), Some("Preset: Faded film".into())));
    sidecar.record(exposed(1.5));
    assert!(sidecar.record_as(exposed(2.0), Some("Sync from IMG_0001".into())));
    assert_eq!(sidecar.current_label.as_deref(), Some("Sync from IMG_0001"));
    assert_eq!(sidecar.label(2), Some("Preset: Faded film"));
    assert_eq!(sidecar.label(1), None);

    let dir = scratch("labels");
    let raw = dir.join("IMG_0003.CR3");
    sidecar.save(&raw).unwrap();
    let back = Sidecar::load_as_file(&raw).unwrap().unwrap();
    assert_eq!(back.current_label, sidecar.current_label);
    assert_eq!(back.history, sidecar.history);
    assert_eq!(back.label(2), Some("Preset: Faded film"));
    assert_eq!(back.describe(2).as_deref(), Some("Preset: Faded film"));
    assert_eq!(back.describe(4).as_deref(), Some("Sync from IMG_0001"));
    // The rows without words read as they always have.
    assert_eq!(back.describe(3).as_deref(), Some("Exposure +1.50"));

    // Where the words sit in the file: beside the edit's own
    // fields, and nowhere on a step that has none.
    let tree: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(Sidecar::path_for(&raw)).unwrap()).unwrap();
    assert_eq!(tree["step"], "Sync from IMG_0001");
    assert_eq!(tree["history"][2]["step"], "Preset: Faded film");
    assert_eq!(tree["history"][2]["light"]["exposure"], 1.0);
    assert!(tree["history"][1].get("step").is_none());

    let mut plain = Sidecar::default();
    plain.record(exposed(0.5));
    plain.record(exposed(1.0));
    let json = serde_json::to_string_pretty(&plain).unwrap();
    assert!(!json.contains("\"step\""), "{json}");
    // Byte for byte what a history of bare edits wrote, but for
    // each state's id beside it (§233).
    #[derive(Serialize)]
    struct State<'a> {
        #[serde(flatten)]
        edit: serde_json::Value,
        id: &'a Option<String>,
        // Version 10's, beside the id (§724).
        #[serde(skip_serializing_if = "Option::is_none")]
        parent: &'a Option<String>,
    }
    #[derive(Serialize)]
    struct Before<'a> {
        // The file's floors, first (§724).
        floors: crate::Floors,
        current: serde_json::Value,
        id: &'a Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        parent: &'a Option<String>,
        history: Vec<State<'a>>,
        // When and where the head last moved (§724).
        head_at: &'a Option<HeadAt>,
        snapshots: &'a [Snapshot],
        saved: u64,
    }
    let before = Before {
        floors: crate::Floors::OURS,
        current: crate::sparse::written_value(&plain.current),
        id: &plain.current_id,
        parent: &plain.current_parent,
        saved: plain.saved,
        history: plain
            .history
            .iter()
            .map(|s| State {
                edit: crate::sparse::written_value(&s.edit),
                id: &s.id,
                parent: &s.parent,
            })
            .collect(),
        head_at: &plain.head_at,
        snapshots: &plain.snapshots,
    };
    assert_eq!(json, serde_json::to_string_pretty(&before).unwrap());
    greycard_core::testing::remove_dir_retry(&dir);
}

/// A build from before labels reads each state of a labeled
/// sidecar as the plain edit it is: what an edit does not know it
/// ignores, so the history loads whole and the words are dropped.
#[test]
fn a_build_before_labels_reads_a_labelled_history_as_plain_edits() {
    let mut sidecar = Sidecar::default();
    sidecar.record_as(exposed(1.0), Some("Preset: Faded film".into()));
    sidecar.record_as(exposed(2.0), Some("Snapshot: Warm".into()));
    let json = serde_json::to_string(&sidecar).unwrap();
    #[derive(Deserialize)]
    struct Before {
        current: Edit,
        history: Vec<Edit>,
    }
    let old: Before = serde_json::from_str(&json).unwrap();
    assert_eq!(old.current, sidecar.current);
    let edits: Vec<Edit> = sidecar.history.iter().map(|s| s.edit.clone()).collect();
    assert_eq!(old.history, edits);
}

/// A sidecar written before labels, of every schema version,
/// loads with none and its rows read as they did.
#[test]
fn an_old_sidecar_loads_with_no_labels_and_its_rows_read_as_before() {
    let dir = scratch("old-labels");
    let raw = dir.join("IMG_0004.CR3");
    std::fs::write(
        Sidecar::path_for(&raw),
        r#"{"current":{"version":4,"light":{"exposure":1.0,"tone":{"contrast":0.2}}},
               "history":[{"version":1},
                          {"version":2,"light":{"exposure":0.5}},
                          {"version":3,"light":{"exposure":1.0}}],
               "snapshots":[{"name":"a","taken":0,"edit":{"version":4}}]}"#,
    )
    .unwrap();
    let old = Sidecar::load_as_file(&raw).unwrap().unwrap();
    assert_eq!(old.current_label, None);
    assert!(old.history.iter().all(|s| s.label.is_none()));
    for i in 1..old.states() {
        let (before, after) = (old.state(i - 1).unwrap(), old.state(i).unwrap());
        assert_eq!(
            old.describe(i),
            Some(describe(before, after, &old.snapshots)),
            "row {i}"
        );
    }
    assert_eq!(old.describe(1).as_deref(), Some("Exposure +0.50"));
    assert_eq!(old.describe(0), None);
    // A `step` that is not words costs the label, not the state.
    std::fs::write(
        Sidecar::path_for(&raw),
        r#"{"current":{"version":4},"step":7,
               "history":[{"version":4,"light":{"exposure":1.0},"step":["x"]}]}"#,
    )
    .unwrap();
    let odd = Sidecar::load_as_file(&raw).unwrap().unwrap();
    assert_eq!(odd.current_label, None);
    // Written before the baselines per body, it keeps the zero it
    // was made against.
    let mut want = exposed(1.0);
    want.light.baseline = Some(baseline::BEFORE_BODIES);
    // And the first process, which it was made under, and the
    // sharpen's twenty and the Strength's 1.5 it left out then.
    want.process = 1;
    want.sharpen.iterations = crate::Sharpen::ITERATIONS_LEFT_OUT;
    want.noise.strength = crate::Noise::STRENGTH_LEFT_OUT;
    assert_eq!(odd.history[0], want);
    assert_eq!(odd.history[0].label, None);
    greycard_core::testing::remove_dir_retry(&dir);
}

/// The words go with the state they made: undo takes them to the
/// redo stack and redo brings them back; a new step after an
/// undo drops what was undone, words and all.
#[test]
fn undo_carries_a_label_and_a_new_step_drops_the_redos() {
    let mut sidecar = Sidecar::default();
    sidecar.record(exposed(1.0));
    sidecar.record_as(exposed(2.0), Some("Preset: Faded film".into()));
    assert!(sidecar.undo());
    assert_eq!(sidecar.current_label, None);
    assert_eq!(sidecar.redo[0].label.as_deref(), Some("Preset: Faded film"));
    // The undone row still reads by its words.
    assert_eq!(sidecar.describe(2).as_deref(), Some("Preset: Faded film"));
    assert!(sidecar.redo());
    assert_eq!(sidecar.current_label.as_deref(), Some("Preset: Faded film"));
    assert!(sidecar.undo());
    // A new step: the preset's state and its words are gone.
    sidecar.record(exposed(3.0));
    assert!(sidecar.redo.is_empty());
    assert_eq!(sidecar.current_label, None);
    assert!(
        (0..sidecar.states()).all(|i| sidecar.label(i).is_none()),
        "no state keeps the dropped words"
    );
    assert_eq!(sidecar.describe(2).as_deref(), Some("Exposure +3.00"));
    // A step that changes nothing records nothing, words included.
    assert!(!sidecar.record_as(exposed(3.0), Some("Preset: Faded film".into())));
    assert_eq!(sidecar.current_label, None);
    // go_to walks the words with the states.
    sidecar.record_as(exposed(4.0), Some("Sync from IMG_0001".into()));
    assert!(sidecar.go_to(0));
    assert_eq!(sidecar.label(3), Some("Sync from IMG_0001"));
    assert!(sidecar.go_to(3));
    assert_eq!(sidecar.current_label.as_deref(), Some("Sync from IMG_0001"));
}

/// A snapshot restored is a step named for the snapshot, and the
/// row keeps its name after the snapshot is renamed, even when a
/// single control is all that moved.
#[test]
fn a_snapshot_restored_is_named_for_it() {
    let mut sidecar = Sidecar::default();
    sidecar.record(exposed(1.0));
    sidecar.take_snapshot("Bright", 0);
    sidecar.record(exposed(-1.0));
    assert!(sidecar.restore_snapshot(0));
    assert_eq!(sidecar.current_label.as_deref(), Some("Snapshot: Bright"));
    sidecar.snapshots[0].name = "Renamed".into();
    assert_eq!(sidecar.describe(3).as_deref(), Some("Snapshot: Bright"));
}

/// A preset over a set and a sync record their words on each
/// frame that took them, and none on a frame left alone.
#[test]
fn a_preset_and_a_sync_over_frames_record_their_words() {
    let mut sidecars = vec![Sidecar::default(), Sidecar::default(), Sidecar::default()];
    sidecars[2].record(exposed(1.0));
    let preset = Preset::from_edit("Bright", &exposed(1.0), &[Section::Light]);
    let moved = apply_preset_into(
        &mut sidecars,
        &preset,
        &[0, 1, 2],
        None,
        Some("Preset ×3: Bright"),
    );
    assert_eq!(moved, [0, 1]);
    for s in &sidecars[..2] {
        assert_eq!(s.current_label.as_deref(), Some("Preset ×3: Bright"));
        assert_eq!(s.describe(1).as_deref(), Some("Preset ×3: Bright"));
    }
    assert_eq!(sidecars[2].current_label, None);

    let moved = sync_into(
        &mut sidecars,
        &exposed(2.0),
        &[1, 2],
        &[Section::Light],
        Some("Sync from IMG_0001"),
    );
    assert_eq!(moved, [1, 2]);
    for s in &sidecars[1..] {
        assert_eq!(s.current_label.as_deref(), Some("Sync from IMG_0001"));
    }
    assert_eq!(sidecars[1].label(1), Some("Preset ×3: Bright"));
}

/// `Step` takes a `step` key off each state's object before the
/// edit reads the rest, so no field of the edit may be called
/// that: a fully populated edit, every section and list filled,
/// writes no such key among its own.
#[test]
fn no_field_of_an_edit_is_called_step() {
    let mut edit = Edit::default();
    edit.light.exposure = 1.0;
    edit.white_balance = WhiteBalance::Custom {
        temperature: 5000.0,
        tint: 0.01,
    };
    edit.geometry.crop = Some(geometry::Crop {
        x: 0.0,
        y: 0.0,
        w: 0.5,
        h: 0.5,
    });
    edit.adjustments.push(Adjustment::default());
    let tree: serde_json::Value = serde_json::from_str(&edit.to_json()).unwrap();
    let keys: Vec<&String> = tree.as_object().unwrap().keys().collect();
    assert!(!keys.iter().any(|k| *k == "step"), "{keys:?}");
    // And a step with no words, blank or none, writes none.
    let mut sidecar = Sidecar::default();
    sidecar.record_as(exposed(1.0), Some("  ".into()));
    assert_eq!(sidecar.current_label, None);
    sidecar.record(exposed(2.0));
    let json = serde_json::to_string(&sidecar).unwrap();
    assert!(!json.contains("\"step\""), "{json}");
    // The key sits just after `current` when there is one.
    sidecar.record_as(exposed(3.0), Some("Preset: Faded film".into()));
    let json = serde_json::to_string(&sidecar).unwrap();
    let (current, step, history) = (
        json.find("\"current\"").unwrap(),
        json.find("\"step\"").unwrap(),
        json.find("\"history\"").unwrap(),
    );
    assert!(current < step && step < history, "{json}");
}

/// The export records are written beside the states they ride on,
/// read back whole, read one at a time when some will not read,
/// and are nothing at all to a build that does not know them.
#[test]
fn export_records_round_trip_and_an_older_build_reads_past_them() {
    let exposed = |ev: f32| {
        let mut e = Edit::default();
        e.light.exposure = ev;
        e
    };
    let web = Exported {
        file: "/out/IMG_0001.jpg".into(),
        preset: Some("Web".into()),
        at: 1_790_000_000,
        fingerprint: None,
        bytes: None,
        hash: None,
    };
    let mut sidecar = Sidecar::default();
    sidecar.record(exposed(1.0));
    assert!(sidecar.record_export(&exposed(1.0), web.clone()));
    sidecar.record(exposed(2.0));
    assert!(sidecar.record_export(
        &exposed(2.0),
        Exported {
            preset: None,
            ..web.clone()
        }
    ));
    let json = serde_json::to_string(&sidecar).unwrap();
    let back: Sidecar = crate::sidecar::plain(&json).unwrap();
    assert_eq!(back, sidecar);
    assert_eq!(back.history[1].exports, vec![web.clone()]);
    // No preset, no key; and none at all where there were none.
    assert_eq!(json.matches("\"preset\"").count(), 1, "{json}");
    assert_eq!(json.matches("\"exported\"").count(), 2, "{json}");

    // A build from before: the sidecar and each state read as they
    // did, the records unknown fields.
    #[derive(Deserialize)]
    struct Before {
        current: Edit,
        history: Vec<Edit>,
    }
    let before: Before = serde_json::from_str(&json).unwrap();
    assert_eq!(before.current, exposed(2.0));
    assert_eq!(before.history, vec![Edit::default(), exposed(1.0)]);

    // A record that will not read costs itself, not the others,
    // and a key that is not a list costs the records only.
    let mut value: serde_json::Value = serde_json::from_str(&json).unwrap();
    value["history"][1]["exported"] =
        serde_json::json!([{"file": 3}, {"file": "a.jpg", "at": "noon"}]);
    value["exported"] = serde_json::json!("lots");
    let back: Sidecar = crate::sidecar::plain_value(value).unwrap();
    assert_eq!(back.current, exposed(2.0));
    assert!(back.current_exports.is_empty());
    assert_eq!(
        back.history[1].exports,
        vec![Exported {
            file: "a.jpg".into(),
            preset: None,
            at: 0,
            fingerprint: None,
            bytes: None,
            hash: None,
        }]
    );
}

/// A hand-over of the raw is a record under a key of its own: no
/// export, so no exported mark and no last export; read back whole;
/// and to a build without the key, the sidecar it had before, key
/// for key.
#[test]
fn hand_overs_round_trip_and_an_older_build_reads_past_them() {
    // One clock for the test: the sidecar before the hand-overs is
    // compared whole with the one after, and a record between them
    // stamps the head's time.
    crate::testing::fixed(1_000, "desk", || {
        let exposed = |ev: f32| {
            let mut e = Edit::default();
            e.light.exposure = ev;
            e
        };
        let to = |app: &str, at: u64| HandedOver {
            app: app.into(),
            at,
        };
        let mut sidecar = Sidecar::default();
        sidecar.record(exposed(1.0));
        sidecar.record(exposed(2.0));
        let web = Exported {
            file: "/out/IMG_0001.jpg".into(),
            preset: None,
            at: 30,
            fingerprint: None,
            bytes: None,
            hash: None,
        };
        assert!(sidecar.record_export(&exposed(1.0), web.clone()));
        let without = serde_json::to_value(&sidecar).unwrap();
        assert!(sidecar.record_handed(&exposed(1.0), to("PureRAW", 20)));
        assert!(sidecar.record_handed(&exposed(1.0), to("Photo AI", 40)));
        assert!(sidecar.record_handed(&exposed(2.0), to("PureRAW", 50)));
        assert!(!sidecar.record_handed(&exposed(9.0), to("PureRAW", 60)));
        assert_eq!(sidecar.last_export, Some(web));
        // Nothing is a step: undo and redo carry them with their state.
        assert!(sidecar.undo());
        assert_eq!(sidecar.handed(2).len(), 1);
        assert!(sidecar.redo());
        // Each a row above its state, by time among the exports.
        assert_eq!(
            sidecar.rows(),
            [
                Row::Handed {
                    state: 2,
                    handed: 0
                },
                Row::State(2),
                Row::Handed {
                    state: 1,
                    handed: 1
                },
                Row::Exported {
                    state: 1,
                    export: 0
                },
                Row::Handed {
                    state: 1,
                    handed: 0
                },
                Row::State(1),
                Row::State(0),
            ]
        );
        let json = serde_json::to_string(&sidecar).unwrap();
        let back: Sidecar = crate::sidecar::plain(&json).unwrap();
        assert_eq!(back, sidecar);

        // A build from before reads none of a key it does not know, on
        // the line or a state: what it reads is the file without them.
        let mut value: serde_json::Value = serde_json::from_str(&json).unwrap();
        let o = value.as_object_mut().unwrap();
        assert!(o.remove("handed_over").is_some());
        for s in o["history"].as_array_mut().unwrap() {
            s.as_object_mut().unwrap().remove("handed_over");
        }
        assert_eq!(value, without);
        #[derive(Deserialize)]
        struct Before {
            current: Edit,
            history: Vec<Edit>,
            #[serde(default)]
            exported: Vec<Exported>,
        }
        let before: Before = serde_json::from_str(&json).unwrap();
        assert_eq!(before.current, exposed(2.0));
        assert_eq!(before.history, vec![Edit::default(), exposed(1.0)]);
        assert!(before.exported.is_empty());

        // Read loosely, a record at a time.
        let mut value: serde_json::Value = serde_json::from_str(&json).unwrap();
        value["handed_over"] = serde_json::json!([{"app": 3}, {"app": "x", "at": "noon"}]);
        value["history"][1]["handed_over"] = serde_json::json!("lots");
        let back: Sidecar = crate::sidecar::plain_value(value).unwrap();
        assert_eq!(back.current_handed, [to("x", 0)]);
        assert!(back.history[1].handed.is_empty());
        assert_eq!(back.history[1].exports.len(), 1);
    });
}

/// A chosen source changes no state as written (§724): states that
/// show the same once it is taken stay two, each with its id, its
/// words, and its exports, and the redo stack is kept.
#[test]
fn a_chosen_source_merges_no_states_and_moves_no_id() {
    let (placed, done) = a_placed_spot();
    let record = |file: &str| Exported {
        file: file.into(),
        ..Exported::default()
    };
    let mut sidecar = Sidecar::default();
    assert!(sidecar.record_as(placed.clone(), Some("Clone".into())));
    assert!(sidecar.record_export(&placed, record("first.jpg")));
    assert!(sidecar.record(done.clone()));
    assert!(sidecar.record_export(&done, record("second.jpg")));
    assert!(sidecar.undo());
    let before = sidecar.line.clone();
    let ids: Vec<_> = sidecar.history.iter().map(|s| s.id.clone()).collect();
    assert!(sidecar.take_sources(&done.retouch.patches));
    assert_eq!(sidecar.states(), 3);
    assert_eq!(sidecar.current, done, "shown with the source");
    assert_eq!(
        sidecar.current_written().retouch,
        placed.retouch,
        "written without"
    );
    assert_eq!(sidecar.current_label.as_deref(), Some("Clone"));
    assert_eq!(sidecar.current_exports, [record("first.jpg")]);
    assert_eq!(sidecar.redo[0].exports, [record("second.jpg")]);
    assert_eq!(sidecar.current_id, before.current_id);
    let after: Vec<_> = sidecar.history.iter().map(|s| s.id.clone()).collect();
    assert_eq!(ids, after);
    // The file holds the states as they were, and the source beside.
    let json = sidecar.to_json();
    let file: serde_json::Value = serde_json::from_str(&json).unwrap();
    assert!(
        file["current"]["retouch"]["patches"][0]
            .get("source")
            .is_none_or(serde_json::Value::is_null),
        "{json}"
    );
    assert_eq!(file["sources"].as_object().unwrap().len(), 1, "{json}");
    let back = Sidecar::from_json(&json, &crate::Edit::default()).unwrap();
    assert_eq!(back.current, done, "shown with it once read");
}

/// A step recorded over a state shown with a chosen source holds no
/// source: the source is the line's, and shows with the new state
/// too. One placed by hand is the state's own.
#[test]
fn a_step_over_a_chosen_source_records_none() {
    let (placed, done) = a_placed_spot();
    let mut s = Sidecar::default();
    assert!(s.record(placed.clone()));
    assert!(s.take_sources(&done.retouch.patches));
    let mut brighter = s.current.clone();
    brighter.light.exposure = 0.5;
    assert!(s.record(brighter.clone()));
    assert_eq!(s.current, brighter, "shown with it");
    assert_eq!(
        s.current_written().retouch,
        placed.retouch,
        "written without"
    );
    let mut dragged = brighter;
    dragged.retouch.patches[0].source = Some([0.3, 0.3]);
    assert!(s.record(dragged.clone()));
    assert_eq!(*s.current_written(), dragged, "placed by hand: its own");
}

/// Two copies that each chose a source for one patch keep both
/// sources, the lower on a tie, so a join either way shows every
/// state the same (§724).
#[test]
fn a_join_keeps_both_copies_sources_the_lower_on_a_tie() {
    let (placed, done) = a_placed_spot();
    let mut a = Sidecar::default();
    assert!(a.record(placed));
    let mut b = Sidecar::from_json(&a.to_json(), &crate::Edit::default()).unwrap();
    let mut lower = done.clone();
    lower.retouch.patches[0].source = Some([0.01, 0.5]);
    assert!(a.take_sources(&done.retouch.patches));
    assert!(b.take_sources(&lower.retouch.patches));
    for j in [crate::sync::join(&a, &b), crate::sync::join(&b, &a)] {
        assert_eq!(j.states(), 2);
        assert_eq!(j.current, lower, "the lower");
        assert_eq!(j.line.sources.len(), 1);
    }
}

/// A source is kept in the frame its state was placed under and
/// shown turned with its spot: under another turn it is the same
/// source, chosen once, and back at the first turn the first.
#[test]
fn a_source_chosen_under_one_turn_turns_with_its_spot() {
    let (placed, done) = a_placed_spot();
    let chosen = done.retouch.patches[0].source.unwrap();
    let mut s = Sidecar::default();
    assert!(s.record(placed));
    assert!(s.take_sources(&done.retouch.patches));
    s.frame_known(1.5);
    s.turn_by(1, None).unwrap();
    let turned = mask::Turned::new(1, 1.5).offset(chosen);
    assert_eq!(s.current.retouch.patches[0].source, Some(turned));
    assert_eq!(s.line.sources.len(), 1, "chosen once");
    // The engine choosing the same source again under the turn
    // keeps nothing new.
    let again = s.current.clone();
    assert!(!s.take_sources(&again.retouch.patches));
    s.turn_by(3, None).unwrap();
    assert_eq!(s.current, done);
}

/// A step after a turn writes no chosen source into its state: the
/// one shown is the map's, under the new state's key too, and it
/// shows once read again.
#[test]
fn a_step_after_a_turn_keeps_the_chosen_source_out_of_the_state() {
    let (placed, done) = a_placed_spot();
    let mut s = Sidecar::default();
    assert!(s.record(placed));
    assert!(s.take_sources(&done.retouch.patches));
    s.frame_known(1.5);
    s.turn_by(1, None).unwrap();
    let shown = s.current.retouch.patches[0].source;
    let mut e = s.current().clone();
    e.light.exposure = 0.5;
    assert!(s.record(e));
    assert_eq!(s.current_written().retouch.patches[0].source, None);
    assert_eq!(s.current.retouch.patches[0].source, shown);
    assert_eq!(s.line.sources.len(), 2);
    let back = Sidecar::from_json(&s.to_json(), &Edit::default()).unwrap();
    assert_eq!(back.current().retouch.patches[0].source, shown);
}

/// A spot moved or resized after its source was chosen keeps that
/// source, and the state recorded writes it as placed by hand: what
/// the person saw stay with the spot (§724).
#[test]
fn a_moved_or_resized_spot_writes_the_source_it_shows() {
    let (placed, done) = a_placed_spot();
    let chosen = done.retouch.patches[0].source;
    let mut s = Sidecar::default();
    assert!(s.record(placed));
    assert!(s.take_sources(&done.retouch.patches));
    let mut e = s.current().clone();
    e.retouch.patches[0] = e.retouch.patches[0].moved_to([0.5, 0.5]);
    assert!(s.record(e));
    assert_eq!(s.current_written().retouch.patches[0].source, chosen);
    let mut e = s.current().clone();
    e.retouch.patches[0].resize(0.05);
    assert!(s.record(e));
    assert_eq!(s.current_written().retouch.patches[0].source, chosen);
}

/// A version made from a line takes the sources chosen for its
/// patches: read again, it shows them, and what an export of it
/// takes ([`Line::ready`]) has them.
#[test]
fn a_version_keeps_the_sources_chosen_for_its_patches() {
    let (placed, done) = a_placed_spot();
    let chosen = done.retouch.patches[0].source;
    let mut s = Sidecar::default();
    assert!(s.record(placed));
    assert!(s.take_sources(&done.retouch.patches));
    let id = s.new_version(None, None).unwrap();
    let back = Sidecar::from_json(&s.to_json(), &Edit::default()).unwrap();
    let line = back.line(Some(&id)).unwrap();
    assert_eq!(line.current().retouch.patches[0].source, chosen);
    assert_eq!(
        line.ready().map(|e| e.retouch.patches[0].source),
        Some(chosen)
    );
}

/// Two sources for one key, the same but for the sign of a zero, are
/// settled alike whichever copy is first.
#[test]
fn a_tie_between_two_sources_is_settled_alike_both_ways() {
    let (mut a, mut b) = (Line::default(), Line::default());
    a.sources.insert("k".into(), [0.0, 0.1]);
    b.sources.insert("k".into(), [-0.0, 0.1]);
    let (x, _) = Line::joined_sources(&a, &b);
    let (y, _) = Line::joined_sources(&b, &a);
    assert_eq!(x.sources["k"][0].to_bits(), y.sources["k"][0].to_bits());
}

/// A chosen source past an f32's range (found by the `sidecar_json`
/// fuzz target) is no source: kept, it reads as infinite and writes
/// as null, which the next read drops.
#[test]
fn a_source_past_f32_is_not_kept() {
    let json = r#"{"sources":{"a":[0,1e308],"b":[0.25,-0.5]}}"#;
    let s = Sidecar::from_json(json, &Edit::default()).unwrap();
    assert_eq!(s.line.sources.len(), 1);
    assert_eq!(s.line.sources["b"], [0.25, -0.5]);
    let written = s.to_json();
    let back = Sidecar::from_json(&written, &Edit::default()).unwrap();
    assert_eq!(back.to_json(), written, "the round trip is stable");
}

/// The key is the patch's placing alone: its id, seed, and fill
/// switches key nothing anew; its points, radius, and the turn it
/// was placed under do.
#[test]
fn a_source_key_is_the_patch_s_placing_and_turn() {
    let (placed, _) = a_placed_spot();
    let p = &placed.retouch.patches[0];
    let key = source_key(p, 0);
    let other = retouch::Patch {
        id: p.id + 7,
        seed: 3,
        fast: true,
        source: Some([0.1, 0.1]),
        ..p.clone()
    };
    assert_eq!(source_key(&other, 0), key);
    assert_ne!(source_key(p, 1), key);
    assert_ne!(source_key(&p.moved_to([0.1, 0.1]), 0), key);
    let mut bigger = p.clone();
    bigger.resize(0.05);
    assert_ne!(source_key(&bigger, 0), key);
}

/// A turn's way back gives back an offset turned by it.
#[test]
fn a_turn_and_its_way_back_give_back_an_offset() {
    let d = [0.05, -0.02];
    for q in 0..4 {
        let t = mask::Turned::new(q, 1.5);
        let back = t.back().offset(t.offset(d));
        assert!((back[0] - d[0]).abs() < 1e-6 && (back[1] - d[1]).abs() < 1e-6);
    }
}

/// Work done in an act's name stands where the act did: before an
/// act made after it, however late the work runs.
#[test]
fn work_in_an_act_s_name_takes_the_act_s_ticks() {
    let pressed = Order::act();
    let after = Order::next();
    let (first, second) = Order::during(pressed, || (Order::next(), Order::next()));
    assert!(pressed.tick() < first.tick());
    assert!(first.tick() < second.tick());
    assert!(second.tick() < after.tick());
    // Out of the act, the clock goes on past every tick before.
    assert!(Order::next().tick() > after.tick());
    // A request queued inside the act is the act's too.
    assert_eq!(Order::during(pressed, Order::act).tick(), pressed.tick());
}

/// A clone spot as placed, waiting on its source, and as the
/// engine completed it.
fn a_placed_spot() -> (Edit, Edit) {
    let mut placed = Edit::default();
    placed.retouch.patches.push(retouch::Patch {
        id: placed.retouch.next_id(),
        method: retouch::Method::Clone,
        points: vec![[0.4, 0.6]],
        radius: 0.03,
        ..Default::default()
    });
    let mut done = placed.clone();
    done.retouch.patches[0].source = Some([0.05, -0.02]);
    (placed, done)
}

/// Issue 7: when the develop is slow, the panel's save records
/// the spot before the engine has chosen its source. The source
/// is kept beside the state and shown with it (§724); it is not a
/// step, so one undo takes the spot away and a redo brings it back,
/// source and all.
#[test]
fn a_chosen_source_completes_the_state_rather_than_adding_one() {
    let mut sidecar = Sidecar::default();
    let (placed, done) = a_placed_spot();
    // The save timer fires first.
    assert!(sidecar.record(placed));
    // Then the develop lands with the source.
    assert!(sidecar.take_sources(&done.retouch.patches));
    assert_eq!(sidecar.states(), 2);
    assert_eq!(sidecar.current, done);
    // Two states that show the same once it is taken stay two,
    // under their ids.
    let mut stepped = Sidecar::default();
    stepped.record(a_placed_spot().0);
    stepped.record(done.clone());
    let later = stepped.current_id.clone();
    assert!(stepped.take_sources(&done.retouch.patches));
    assert_eq!(stepped.states(), 3);
    assert_eq!(stepped.current_id, later);
    // The save the develop's arrival would have made finds
    // nothing new.
    assert!(!sidecar.record(done.clone()));
    assert!(sidecar.undo());
    assert_eq!(sidecar.current, Edit::default());
    // The undone state re-develops; it has no spot, so nothing
    // is chosen, and the redo stays.
    assert!(!sidecar.take_sources(&sidecar.current.retouch.patches.clone()));
    assert!(sidecar.redo());
    assert_eq!(sidecar.current, done);
    // The redone state re-develops too, and has its source.
    assert!(!sidecar.take_sources(&done.retouch.patches));
    assert_eq!(sidecar.states(), 2);
    assert!(sidecar.undo());
    assert_eq!(sidecar.current, Edit::default());
}

/// A develop that lands before the save: the state is recorded
/// with its source as its own, and keeping the source beside it
/// changes nothing.
#[test]
fn a_source_chosen_before_the_save_is_recorded_with_the_spot() {
    let mut sidecar = Sidecar::default();
    let (_, done) = a_placed_spot();
    assert!(sidecar.record(done.clone()));
    let id = sidecar.current_id.clone();
    sidecar.take_sources(&done.retouch.patches);
    assert_eq!(sidecar.states(), 2);
    assert_eq!(sidecar.current_id, id);
    assert_eq!(*sidecar.current_written(), done);
    assert!(sidecar.undo());
    assert_eq!(sidecar.current, Edit::default());
}

/// Every state still waiting on the same patch's source takes it,
/// the undone ones too, so walking the line never re-develops a
/// state that would want one.
#[test]
fn every_state_waiting_on_the_patch_takes_its_source() {
    let mut sidecar = Sidecar::default();
    let (placed, done) = a_placed_spot();
    assert!(sidecar.record(placed.clone()));
    let mut brighter = placed.clone();
    brighter.light.exposure = 0.5;
    assert!(sidecar.record(brighter));
    assert!(sidecar.undo());
    // The develop of the spot alone lands after the undo.
    assert!(sidecar.take_sources(&done.retouch.patches));
    assert_eq!(sidecar.current, done);
    assert_eq!(sidecar.states(), 3);
    assert!(sidecar.redo());
    assert_eq!(sidecar.current.retouch, done.retouch);
    assert_eq!(sidecar.current.light.exposure, 0.5);
}

/// A spot that took a removed spot's id, somewhere else, is not
/// handed the removed one's source.
#[test]
fn a_reused_patch_id_elsewhere_takes_no_source() {
    let mut sidecar = Sidecar::default();
    let (placed, done) = a_placed_spot();
    let mut elsewhere = placed.clone();
    elsewhere.retouch.patches[0].points = vec![[0.1, 0.1]];
    assert!(sidecar.record(elsewhere.clone()));
    sidecar.take_sources(&done.retouch.patches);
    assert_eq!(sidecar.current, elsewhere);
}

/// A line a build before the fix left, the spot recorded without
/// its source and then with it: the sourceless state is shown with
/// the source once it is chosen, and both states stay as written,
/// under their ids (§724). The undo between them changes nothing
/// shown, which is the price of never rewriting a state.
#[test]
fn a_line_with_the_source_as_its_own_step_keeps_both_states() {
    let mut sidecar = Sidecar::default();
    let (placed, done) = a_placed_spot();
    assert!(sidecar.record_as(placed.clone(), Some("Clone".into())));
    assert!(sidecar.record(done.clone()));
    let ids: Vec<_> = sidecar.history.iter().map(|s| s.id.clone()).collect();
    let current = sidecar.current_id.clone();
    assert!(sidecar.undo());
    assert!(sidecar.take_sources(&done.retouch.patches));
    assert_eq!(sidecar.states(), 3);
    assert_eq!(sidecar.current, done);
    assert_eq!(sidecar.current_label.as_deref(), Some("Clone"));
    assert!(sidecar.redo());
    assert_eq!(sidecar.current, done);
    assert_eq!(sidecar.current_id, current);
    let after: Vec<_> = sidecar.history.iter().map(|s| s.id.clone()).collect();
    assert_eq!(ids, after);
    assert!(sidecar.undo());
    assert!(sidecar.undo());
    assert_eq!(sidecar.current, Edit::default());
}

/// A rename reaches every state that names the look, the undone
/// and the snapshots too; a state naming another look, one whose
/// name starts with this one's included, is left as it was. The
/// states before the first renamed one keep their ids, and from it
/// on every id is made again from the state's content, as a join
/// checks a chain.
#[test]
fn a_look_renamed_reaches_every_state_and_chains_new_ids() {
    use crate::look::{LookLut, LutChoice};
    let named = |n: &str| LookLut {
        enabled: true,
        lut: LutChoice::Named(n.into()),
        strength: 0.6,
    };
    let mut sidecar = Sidecar::default();
    let mut e = Edit {
        look_lut: named("Neon"),
        ..Edit::default()
    };
    sidecar.record(e.clone());
    sidecar.take_snapshot("Glow", 1_700_000_000);
    e.look_lut = named("Neon Film");
    sidecar.record(e.clone());
    e.look_lut = named("Neon.agx");
    sidecar.record(e.clone());
    e.look_lut = named("Neon");
    e.light.exposure = 0.5;
    sidecar.record(e.clone());
    e.light.exposure = 1.0;
    sidecar.record(e);
    assert!(sidecar.undo());
    sidecar.fill_ids();
    let ids = sync::state_ids(&sidecar);
    assert!(sidecar.names_look("Neon"));
    assert!(!sidecar.names_look("neon"));

    assert!(sidecar.rename_look("Neon", "Glow"));
    assert!(!sidecar.names_look("Neon"));
    let names: Vec<&str> = sidecar
        .history
        .iter()
        .map(|s| s.edit.look_lut.lut.name())
        .chain(std::iter::once(sidecar.current.look_lut.lut.name()))
        .collect();
    assert_eq!(names, ["none", "Glow", "Neon Film", "Neon.agx", "Glow"]);
    assert_eq!(sidecar.redo[0].edit.look_lut.lut.name(), "Glow");
    assert_eq!(sidecar.snapshots[0].edit.look_lut.lut.name(), "Glow");
    assert_eq!(sidecar.current.look_lut.strength, 0.6);
    let renamed = sync::state_ids(&sidecar);
    assert_eq!(renamed[0], ids[0]);
    assert!(renamed[1..].iter().all(|id| !ids.contains(id)));
    // Every id is what its content and its parent make, the redo
    // stack's chained on from the current state.
    let mut fresh = sidecar.clone();
    for s in &mut fresh.history {
        s.id = None;
    }
    fresh.current_id = None;
    assert_eq!(sync::state_ids(&fresh), renamed);
    let redo = &sidecar.redo[0];
    assert_eq!(
        redo.id.as_deref(),
        Some(sync::state_id(&renamed[4], &redo.edit, redo.label.as_deref()).as_str())
    );
    // Nothing to rename is said so, and changes nothing.
    let before = sidecar.clone();
    assert!(!sidecar.rename_look("Neon", "Other"));
    assert_eq!(sidecar, before);
}

/// The current edit of `s` with `change` made, as the panel hands
/// a step in.
fn changed(s: &Sidecar, change: impl FnOnce(&mut Edit)) -> Edit {
    let mut e = s.current().clone();
    change(&mut e);
    e
}

fn flip_lens(e: &mut Edit) {
    e.lens.enabled = !e.lens.enabled;
}

/// `change` recorded as the panel's pause records it, no job
/// holding any state.
fn rest(s: &mut Sidecar, change: impl FnOnce(&mut Edit)) -> bool {
    let e = changed(s, change);
    s.line_mut(None).unwrap().record_rested(e, &[])
}

/// A switch flipped and flipped back at rest is no step: the step
/// the flip made goes, the history is as it was before it, Redo
/// offers nothing, and the state left is kept among the undone, as
/// an Undo that a new step followed would keep it. So with a mask's
/// switch and its invert, two switches at once, and down to the
/// first state.
#[test]
fn a_switch_flipped_back_takes_its_step_back() {
    let mut s = Sidecar::default();
    s.record(exposed(0.5));
    let before = s.clone();
    assert!(rest(&mut s, flip_lens));
    assert_eq!(s.states(), 3);
    let flipped = s.current_id.clone().unwrap();
    assert!(rest(&mut s, flip_lens), "a change, to be saved");
    assert_eq!(s.states(), 2);
    assert_eq!(s.history, before.history);
    assert_eq!(s.current(), before.current());
    assert_eq!(s.current_id, before.current_id);
    assert_eq!(s.current_parent, before.current_parent);
    assert!(!s.can_redo(), "nothing to redo");
    assert_eq!(s.undone, vec![flipped]);
    assert!(s.undo(), "Undo goes on to the step before");
    assert_eq!(s.current().light.exposure, 0.0);
    assert!(s.redo());

    // A mask's switch, and its invert with the lens's at once.
    let mut masked = s.current().clone();
    masked.adjustments.push(crate::Adjustment {
        id: 1,
        ..Default::default()
    });
    assert!(s.record(masked));
    let n = s.states();
    assert!(rest(&mut s, |e| e.adjustments[0].enabled = false));
    assert!(rest(&mut s, |e| e.adjustments[0].enabled = true));
    assert_eq!(s.states(), n, "a mask's switch");
    let both = |e: &mut Edit| {
        e.adjustments[0].mask.invert = !e.adjustments[0].mask.invert;
        flip_lens(e);
    };
    assert!(rest(&mut s, both));
    assert!(rest(&mut s, both));
    assert_eq!(s.states(), n, "two switches together");

    // The first step of a line taken back leaves its first state.
    let mut first = Sidecar::default();
    assert!(rest(&mut first, flip_lens));
    assert!(rest(&mut first, flip_lens));
    assert_eq!(first.states(), 1);
    assert!(first.recorded());
    assert!(!first.can_undo() && !first.can_redo());
    assert_eq!(*first.current(), Edit::default());
}

/// At the cap the flip's step pushed the earliest state but one out
/// (§757's cap keeps the first): taking the flip back cannot bring
/// that state back, so the history is the one before less it, one
/// state shorter.
#[test]
fn a_flip_back_at_the_cap_leaves_the_history_less_what_the_flip_pushed_out() {
    let mut s = Sidecar::default();
    for n in 0..HISTORY + 5 {
        s.record(exposed(n as f32 / 10.0 + 0.1));
    }
    assert_eq!(s.history.len(), HISTORY);
    let before = s.clone();
    assert!(rest(&mut s, flip_lens));
    assert_eq!(s.history.len(), HISTORY, "the cap took one");
    assert!(rest(&mut s, flip_lens));
    let mut expected = before.history.clone();
    expected.remove(1);
    assert_eq!(s.history, expected);
    assert_eq!(s.current(), before.current());
    assert_eq!(s.current_id, before.current_id);
    assert!(!s.can_redo());
}

/// What does not flip back: a step that is not the panel's pause (a
/// record an Undo, a Redo, or a click makes first), a slider moved
/// and moved back, a choice among several, a flip back by other
/// words, after an Undo, after a Clear history, one back to a state
/// that is not the one before, one whose parent is not the step
/// before it though the state before it is the one asked for, a step
/// read from the file, and one whose state a snapshot, an export, or
/// a job still holds. Each is two steps, as before.
#[test]
fn only_a_switch_flipped_back_at_rest_takes_its_step_back() {
    let mut base = Sidecar::default();
    base.record(exposed(0.5));
    let n = base.states();
    let twice = |s: &mut Sidecar, a: &dyn Fn(&mut Edit), b: &dyn Fn(&mut Edit)| {
        assert!(rest(s, a));
        assert!(rest(s, b));
    };

    let mut s = base.clone();
    assert!(rest(&mut s, flip_lens));
    assert!(s.record(changed(&s, flip_lens)));
    assert_eq!(s.states(), n + 2, "not at rest");

    let mut s = base.clone();
    twice(&mut s, &|e| e.light.exposure = 1.5, &|e| {
        e.light.exposure = 0.5
    });
    assert_eq!(s.states(), n + 2, "a slider and back");

    let mut s = base.clone();
    let agx = |e: &mut Edit| e.display_curve = crate::DisplayCurve::Agx;
    let back = base.current().display_curve;
    twice(&mut s, &agx, &|e| e.display_curve = back);
    assert_eq!(s.states(), n + 2, "a choice and back");

    let mut s = base.clone();
    assert!(rest(&mut s, flip_lens));
    assert!(s.record_as(changed(&s, flip_lens), Some("Preset: Plain".into())));
    assert_eq!(s.states(), n + 2, "back by other words");

    // After an Undo the state is not the one a step just made.
    let mut s = base.clone();
    assert!(rest(&mut s, flip_lens));
    assert!(rest(&mut s, |e| e.light.exposure = 2.0));
    assert!(s.undo());
    assert!(rest(&mut s, flip_lens));
    assert!(!s.can_redo(), "a step leaves the redo");
    assert_eq!(s.states(), n + 2, "the flip after an Undo is a step");

    // A Clear history since the flip (it took only what was
    // undone, so the flip still hangs off the state before it).
    let mut s = Sidecar::default();
    assert!(rest(&mut s, flip_lens));
    assert!(rest(&mut s, |e| e.light.exposure = 2.0));
    assert!(s.undo());
    assert!(s.clear_history());
    assert!(s.redo.is_empty() && s.clear_undo.is_some());
    assert_eq!(s.current_parent, s.history[0].id);
    assert!(rest(&mut s, flip_lens));
    assert_eq!(s.states(), 3, "after a Clear history");
    // And after a Clear history's Undo, its Redo waiting.
    let mut s = Sidecar::default();
    assert!(rest(&mut s, |e| e.light.exposure = 2.0));
    assert!(rest(&mut s, flip_lens));
    assert!(s.clear_history());
    assert!(s.undo(), "the clear taken back");
    assert!(s.redo.is_empty() && s.clear_redo.is_some());
    assert_eq!(s.current_parent, s.history.last().unwrap().id);
    assert!(rest(&mut s, flip_lens));
    assert_eq!(s.states(), 4, "after a Clear history's Undo");

    // A flip, then a slider: flipping back is a step of its own.
    let mut s = base.clone();
    assert!(rest(&mut s, flip_lens));
    assert!(rest(&mut s, |e| e.light.exposure = 1.0));
    assert!(rest(&mut s, flip_lens));
    assert_eq!(s.states(), n + 3, "not the step before");

    // The state before is the one asked for, but the flip was not
    // made from it: a branch a join carried in, say.
    let mut s = base.clone();
    assert!(rest(&mut s, flip_lens));
    s.line.current_parent = Some("a state of another copy".into());
    assert!(rest(&mut s, flip_lens));
    assert_eq!(s.states(), n + 2, "another parent");

    // A step read from the file, not made this session.
    let mut s = base.clone();
    assert!(rest(&mut s, flip_lens));
    let mut s = Sidecar::from_json(&s.to_json(), &Edit::default()).unwrap();
    assert!(rest(&mut s, flip_lens));
    assert_eq!(s.states(), n + 2, "read from the file");

    let mut s = base.clone();
    assert!(rest(&mut s, flip_lens));
    s.take_snapshot("Kept", 1);
    assert!(rest(&mut s, flip_lens));
    assert_eq!(s.states(), n + 2, "kept by a snapshot");

    let mut s = base.clone();
    assert!(rest(&mut s, flip_lens));
    let edit = s.current().clone();
    let out = Exported {
        file: "out.jpg".into(),
        preset: None,
        at: 1,
        fingerprint: None,
        bytes: None,
        hash: None,
    };
    assert!(s.record_export(&edit, out));
    assert!(rest(&mut s, flip_lens));
    assert_eq!(s.states(), n + 2, "exported from");

    // An export still to finish holds the state: its record will
    // need it when it lands.
    let mut s = base.clone();
    assert!(rest(&mut s, flip_lens));
    let held = vec![s.current().clone()];
    let e = changed(&s, flip_lens);
    assert!(s.line_mut(None).unwrap().record_rested(e, &held));
    assert_eq!(s.states(), n + 2, "held by a job");
}

/// The file a flip back leaves is the one an Undo of the flip
/// leaves (once a step lets its redo go): the same states, ids and
/// undone, all but when the head moved. A copy that saw the flip
/// meets in a join what it meets after an Undo (§724).
#[test]
fn a_flip_back_writes_what_an_undo_writes() {
    let mut s = Sidecar::default();
    s.record(exposed(0.5));
    rest(&mut s, flip_lens);
    let mut undone = s.clone();
    assert!(rest(&mut s, flip_lens));
    assert!(undone.undo());
    let file = |s: &Sidecar| {
        let mut v: serde_json::Value = serde_json::from_str(&s.to_json()).unwrap();
        v.as_object_mut().unwrap().remove("head_at");
        v
    };
    assert_eq!(file(&s), file(&undone));
    let read = Sidecar::from_json(&s.to_json(), &Edit::default()).unwrap();
    assert_eq!(read.states(), 2);
    assert!(read.redo.is_empty());
}

/// `switches_only` reads the fields as written: a switch left out
/// at its default on one side counts, and nothing else does.
#[test]
fn switches_only_is_true_or_false_fields_and_nothing_else() {
    let a = Edit::default();
    let mut b = a.clone();
    assert!(!switches_only(&a, &b), "no difference is no flip");
    b.process = a.process + 1;
    assert!(!switches_only(&a, &b), "nor the process alone");
    b.curves.enabled = !b.curves.enabled;
    b.geometry.flip = !b.geometry.flip;
    assert!(switches_only(&a, &b));
    b.highlight_fill = Some("hl-1".into());
    assert!(!switches_only(&a, &b));
    let mut c = a.clone();
    c.adjustments.push(crate::Adjustment::default());
    assert!(!switches_only(&a, &c), "a mask added");
}
