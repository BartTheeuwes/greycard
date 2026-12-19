//! Sidecars greycard 0.12.0 wrote (schema 9), read here: the files in
//! `fixtures/v0.12.0` were saved by that build's own code, and
//! `expected.json` is what it read back from each
//! (`fixtures/v0.12.0/generate.rs` says how). Every other test of the
//! step to schema 10 reads a file this build made up; these read the
//! real thing.

use super::*;
use crate::sync::{self, Stamp, ZERO_ID};
use crate::testing::scratch;
use serde_json::Value;

macro_rules! fixtures {
    ($($name:literal),* $(,)?) => {
        &[$(($name, include_str!(concat!("../../fixtures/v0.12.0/", $name, ".gcd")))),*]
    };
}

const FILES: &[(&str, &str)] = fixtures![
    "plain",
    "long",
    "versions",
    "masks",
    "turned",
    "meta",
    "xmp",
    "joined",
    "untouched",
    "rated",
];

const EXPECTED: &str = include_str!("../../fixtures/v0.12.0/expected.json");

fn expected() -> Value {
    serde_json::from_str(EXPECTED).unwrap()
}

/// `patch` laid over `a`, objects key by key.
fn merge(a: &mut Value, patch: &Value) {
    match (a, patch) {
        (Value::Object(a), Value::Object(p)) => {
            for (k, v) in p {
                merge(a.entry(k.clone()).or_insert(Value::Null), v);
            }
        }
        (a, p) => *a = p.clone(),
    }
}

/// Where `part` and `whole` differ, every key `part` has: none when
/// `whole` says all `part` says.
fn differs(part: &Value, whole: &Value, at: &str) -> Option<String> {
    match (part, whole) {
        (Value::Object(p), Value::Object(w)) => p.iter().find_map(|(k, v)| match w.get(k) {
            Some(wv) => differs(v, wv, &format!("{at}.{k}")),
            None => Some(format!("{at}.{k}: gone")),
        }),
        (Value::Array(p), Value::Array(w)) if p.len() == w.len() => p
            .iter()
            .zip(w)
            .enumerate()
            .find_map(|(i, (a, b))| differs(a, b, &format!("{at}[{i}]"))),
        (Value::Number(a), Value::Number(b)) if a.as_f64() == b.as_f64() => None,
        (a, b) if a == b => None,
        (a, b) => Some(format!("{at}: {a} then, {b} now")),
    }
}

/// 0.12.0's whole edit, from the one `before` it and the difference
/// recorded.
fn edit_then(before: &Value, recorded: &Value) -> Value {
    let mut then = before.clone();
    if !recorded.is_null() {
        merge(&mut then, recorded);
    }
    then
}

/// An edit as 0.12.0 had it, to compare with one read here: but for
/// its schema, the one thing the step to 10 changes in an edit.
fn but_schema(edit: &Value) -> Value {
    let mut edit = edit.clone();
    edit.as_object_mut().unwrap().remove("version");
    edit
}

/// The file `name`'s text, as 0.12.0 left it.
fn file(name: &str) -> &'static str {
    FILES.iter().find(|(n, _)| *n == name).unwrap().1
}

/// The frame a fixture is named for.
fn frame(dir: &Path, name: &str) -> PathBuf {
    dir.join(format!("{name}.RAW"))
}

/// The fixture read as a machine reads it on opening the frame: from
/// its own file, by the real read.
fn opened(dir: &Path, name: &str) -> Sidecar {
    let raw = frame(dir, name);
    std::fs::write(Sidecar::path_for(&raw), file(name)).unwrap();
    Sidecar::load_as_file(&raw).unwrap().unwrap()
}

/// A state as read: its id, its parent, its label, its export count,
/// and its edit as shown.
type State<'a> = (
    Option<&'a str>,
    Option<&'a str>,
    Option<&'a str>,
    usize,
    &'a Edit,
);

/// Each state of `line` in order, the current last.
fn states(line: &Line) -> Vec<State<'_>> {
    line.history
        .iter()
        .map(|s| (s.id(), s.parent(), s.label(), s.exports.len(), s.edit()))
        .chain(std::iter::once((
            line.current_id.as_deref(),
            line.current_parent.as_deref(),
            line.current_label.as_deref(),
            line.current_exports.len(),
            &line.current,
        )))
        .collect()
}

/// `line` holds what 0.12.0 read of it: every state, under its id and
/// label, each made from the state before it hung off it, and each
/// developing as it did then.
fn holds_as_then(what: &str, line: &Line, then: &Value, default: &Value) {
    let want = then["states"].as_array().unwrap();
    if !line.recorded {
        // A line 0.12.0 wrote as its start alone holds no state now
        // (§724), only where that start is this reader's: so at its
        // sharpen's ten, as a frame nobody developed starts.
        assert_eq!(want.len(), 1, "{what}: a state lost");
        assert!(want[0]["label"].is_null(), "{what}");
        let now = serde_json::to_value(&line.current).unwrap();
        let mut then = but_schema(&edit_then(default, &want[0]["edit"]));
        assert_eq!(then["sharpen"]["iterations"], 20, "{what}: its start then");
        then["sharpen"]["iterations"] = 10.into();
        assert_eq!(then["noise"]["strength"], 1.5, "{what}: its Strength then");
        then["noise"]["strength"] = 1.0.into();
        assert_eq!(differs(&then, &now, what), None);
        return;
    }
    let have = states(line);
    assert_eq!(have.len(), want.len(), "{what}: states");
    let mut prev = ZERO_ID.to_string();
    let mut before = default.clone();
    for (i, ((id, parent, label, exports, edit), w)) in have.into_iter().zip(want).enumerate() {
        let what = format!("{what}, state {i}");
        let wid = w["id"].as_str().unwrap();
        assert_eq!(id, Some(wid), "{what}: id");
        assert_eq!(label, w["label"].as_str(), "{what}: label");
        assert_eq!(exports as u64, w["exports"].as_u64().unwrap(), "{what}");
        let chained = w["chained"].as_bool().unwrap();
        // Made from the state before it, by 0.12.0's own hash: so it
        // verifies here, and hangs off that state.
        if chained {
            let written = if i + 1 == want.len() {
                line.current_written.edit(&line.current).into_owned()
            } else {
                line.history[i].written().into_owned()
            };
            assert!(
                sync::verifies(&prev, &written, label, wid),
                "{what}: its id does not verify"
            );
        }
        let want_parent = (chained && i > 0).then_some(prev.as_str());
        assert_eq!(parent, want_parent, "{what}: parent");
        let now = serde_json::to_value(edit).unwrap();
        let then = edit_then(&before, &w["edit"]);
        assert_eq!(differs(&but_schema(&then), &now, &what), None);
        prev = wid.to_string();
        before = then;
    }
    let snaps = then["snapshots"].as_array().unwrap();
    assert_eq!(line.snapshots.len(), snaps.len(), "{what}: snapshots");
    for (s, w) in line.snapshots.iter().zip(snaps) {
        assert_eq!(s.name, w["name"].as_str().unwrap(), "{what}");
        assert_eq!(s.taken, w["taken"].as_u64().unwrap(), "{what}");
        let now = serde_json::to_value(&s.edit).unwrap();
        let then = edit_then(default, &w["edit"]);
        let what = format!("{what}: {}", s.name);
        assert_eq!(differs(&but_schema(&then), &now, &what), None);
    }
}

/// Every file 0.12.0 wrote reads whole: every line, every state under
/// its id and label, every parent where 0.12.0's ids say one, every
/// snapshot, the meta and the turn, each edit developing as it did.
#[test]
fn every_file_0_12_0_wrote_reads_as_it_read_then() {
    let all = expected();
    assert_eq!(all["tag"], "v0.12.0");
    assert_eq!(all["schema"], 9);
    let default = &all["default"];
    let files = all["files"].as_object().unwrap();
    assert_eq!(files.len(), FILES.len());
    let dir = scratch("v012-reads");
    let mut nobody_developed = Vec::new();
    for (name, _) in FILES {
        let then = &files[*name];
        let s = opened(&dir, name);
        assert!(!s.read_only(), "{name}");
        assert!(!s.needs_frame(), "{name}: waits on its frame");
        assert_eq!(s.unread(), 0, "{name}: states left unread");
        assert_eq!(u64::from(s.turn), then["turn"].as_u64().unwrap(), "{name}");
        assert_eq!(s.saved, then["saved"].as_u64().unwrap(), "{name}");
        let meta = serde_json::to_value(&s.meta).unwrap();
        assert_eq!(differs(&then["meta"], &meta, name), None);
        holds_as_then(name, &s.line, &then["line"], default);
        if !s.line.recorded {
            nobody_developed.push(*name);
        }
        let versions = then["versions"].as_array().unwrap();
        assert_eq!(s.versions.len(), versions.len(), "{name}: versions");
        for (v, w) in s.versions.iter().zip(versions) {
            assert_eq!(v.id, w["id"].as_str().unwrap(), "{name}");
            assert_eq!(v.name, w["name"].as_str().unwrap(), "{name}");
            assert_eq!(v.made, w["made"].as_u64().unwrap(), "{name}");
            holds_as_then(&format!("{name}: {}", v.name), &v.line, &w["line"], default);
        }
    }
    // Only the frames 0.12.0 wrote at their start, nothing recorded:
    // every other keeps its states, at the count they had.
    assert_eq!(nobody_developed, ["untouched", "rated"]);
    greycard_core::testing::remove_dir_retry(&dir);
}

/// The states after the first that 0.12.0's own ids do not chain to
/// the state before them, and so hang off none here: the one after the
/// root when the cap took what was between (`long`); the branch a join
/// carried over (`joined`); and the states a turn turned in place, whose
/// ids 0.12.0 kept from before the turn (`turned`: content no reader can
/// get back without the frame's turns and shape, so the link is as
/// unknown here as it was to 0.12.0's own join). Every other state of
/// every line hangs off the one before it.
#[test]
fn only_what_0_12_0_could_not_chain_hangs_off_nothing() {
    let all = expected();
    let unchained = |line: &Value| -> Vec<usize> {
        let states = line["states"].as_array().unwrap();
        (1..states.len())
            .filter(|&i| !states[i]["chained"].as_bool().unwrap())
            .collect()
    };
    for (name, _) in FILES {
        let file = &all["files"][*name];
        let want: &[usize] = match *name {
            "long" => &[1],
            "joined" => &[6],
            "turned" => &[1, 2, 3],
            _ => &[],
        };
        assert_eq!(unchained(&file["line"]), want, "{name}");
        for v in file["versions"].as_array().unwrap() {
            assert_eq!(unchained(&v["line"]), [0usize; 0], "{name}");
        }
    }
}

/// No 0.12.0 file needs anything made up on its read: every state has
/// its id already, and no line id is made twice.
#[test]
fn no_file_0_12_0_wrote_needs_an_id_filled() {
    for (name, json) in FILES {
        let start = Sidecar::start_of(Path::new("x.RAW"));
        let mut s = Sidecar::from_json(json, &start).unwrap();
        assert!(!s.fill_ids(), "{name}: a state given an id");
        let lines: Vec<&str> = s.lines().map(|l| l.line_id.as_str()).collect();
        let mut unique = lines.clone();
        unique.sort();
        unique.dedup();
        assert_eq!(unique.len(), lines.len(), "{name}: a line id twice");
        // The line ids are made from the file alone.
        assert_eq!(s.line.recorded, !s.line.line_id.is_empty(), "{name}");
        for v in &s.versions {
            if v.line.recorded {
                assert_eq!(v.line.line_id, v.id, "{name}");
            }
        }
    }
}

/// Two machines that open the same 0.12.0 file write the same file of
/// it, but for their own save's revision, and joined, the two are one:
/// no state added, none lost, none moved.
#[test]
fn two_machines_converting_one_file_agree_and_join_to_it() {
    let dirs = [scratch("v012-a"), scratch("v012-b")];
    for (name, _) in FILES {
        let [mut a, mut b] = [opened(&dirs[0], name), opened(&dirs[1], name)];
        assert_eq!(a.to_json(), b.to_json(), "{name}: read differently");
        a.save_unchecked_stamped(&frame(&dirs[0], name), Placement::Beside, &stamp("one", 10))
            .unwrap();
        b.save_unchecked_stamped(&frame(&dirs[1], name), Placement::Beside, &stamp("two", 20))
            .unwrap();
        let [a, b] = [opened(&dirs[0], name), opened(&dirs[1], name)];
        let but_revisions = |s: &Sidecar| {
            let mut v: Value = serde_json::from_str(&s.to_json()).unwrap();
            v.as_object_mut().unwrap().remove("revisions");
            v
        };
        assert_eq!(but_revisions(&a), but_revisions(&b), "{name}");
        for j in [sync::join(&a, &b), sync::join(&b, &a)] {
            let lines = |s: &Sidecar| -> Vec<String> {
                s.lines()
                    .map(|l| serde_json::to_string(l).unwrap())
                    .collect()
            };
            assert_eq!(lines(&j), lines(&a), "{name}: the join moved a line");
            assert_eq!(j.meta, a.meta, "{name}");
            assert_eq!(j.turn, a.turn, "{name}");
        }
        sync::join_check::check(&a, &b);
    }
    for d in dirs {
        greycard_core::testing::remove_dir_retry(&d);
    }
}

/// Converted once, a 0.12.0 file reads back as it was written: the
/// step to 10 is made once and holds.
#[test]
fn a_converted_file_reads_back_as_written() {
    let dir = scratch("v012-again");
    for (name, _) in FILES {
        let mut s = opened(&dir, name);
        let raw = frame(&dir, name);
        s.save_unchecked_stamped(&raw, Placement::Beside, &stamp("one", 10))
            .unwrap();
        let written = std::fs::read_to_string(Sidecar::path_for(&raw)).unwrap();
        assert_eq!(s.to_json(), written, "{name}");
        // A line written as its start alone holds its seed in memory,
        // which its reader gives it again; the rest is the file.
        let back = Sidecar::load_as_file(&raw).unwrap().unwrap();
        assert_eq!(back.to_json(), written, "{name}");
        if s.lines().all(|l| l.recorded) {
            assert_eq!(back, s, "{name}");
        }
    }
    greycard_core::testing::remove_dir_retry(&dir);
}

fn stamp(host: &str, at: u64) -> Stamp {
    Stamp {
        at,
        host: host.into(),
    }
}
