//! The profiled denoise's Strength: a new edit starts at 1 and writes
//! it, a state that leaves it out means 1.5, the Strength every edit
//! started at before. So the Strength is on the frame, as the sharpen's
//! iterations are (§784), and no state an earlier build wrote reads,
//! shows, or is written back any other way than it was.

use crate::{Edit, Preset, Section, Sidecar};

const NEW: f32 = 1.0;
// Said, not taken from `Noise::STRENGTH_LEFT_OUT`: the Strength earlier
// builds wrote, which no change here may move.
const THEN: f32 = 1.5;

/// A sidecar as a build at schema 10 wrote it for a frame whose
/// profiled denoise was turned on at that build's start: the state
/// leaves the Strength out.
const OLD: &str = r#"{"floors": {"read": 10, "write": 10}, "current": {"version": 10, "process": 4, "noise": {"profiled": true}}, "id": "c0ffee"}"#;

fn old() -> Sidecar {
    Sidecar::from_json(OLD, &Edit::default()).unwrap()
}

/// The current state of `s`'s file as written.
fn written_current(s: &Sidecar) -> serde_json::Value {
    let v: serde_json::Value = serde_json::from_str(&s.to_json()).unwrap();
    v["current"].clone()
}

/// A new frame starts at 1 and its state says so, so every build,
/// whatever Strength it starts a frame at, reads 1.
#[test]
fn a_new_frame_starts_at_one_and_writes_it() {
    let mut s = Sidecar::default();
    assert_eq!(s.current().noise.strength, NEW);
    let mut e = s.current().clone();
    e.noise.profiled = true;
    s.record(e);
    let current = written_current(&s);
    assert_eq!(current["noise"]["strength"], NEW as f64);
    assert_eq!(current["version"], 10, "no schema of its own");
    let back = Sidecar::from_json(&s.to_json(), &Edit::default()).unwrap();
    assert_eq!(back.current().noise.strength, NEW);
}

/// A state an earlier build wrote, leaving the Strength out, reads at
/// 1.5 here and keeps its bytes and its id; edited further, it still
/// leaves the Strength out.
#[test]
fn an_old_state_keeps_its_strength_its_bytes_and_its_id() {
    let s = old();
    assert_eq!(s.current().noise.strength, THEN);
    let id = s.line.current_id.clone();
    assert!(written_current(&s)["noise"].get("strength").is_none());
    let back = Sidecar::from_json(&s.to_json(), &Edit::default()).unwrap();
    assert_eq!(back.current().noise.strength, THEN);
    assert_eq!(back.line.current_id, id);
    assert_eq!(back.to_json(), s.to_json());
    let mut s = back;
    let mut e = s.current().clone();
    e.light.exposure = 1.0;
    s.record(e);
    assert_eq!(s.current().noise.strength, THEN);
    assert!(written_current(&s)["noise"].get("strength").is_none());
}

/// A frame recorded at its start by a build that started a new edit at
/// ten iterations and 1.5 (its ten written, its Strength left out), or
/// by one before that at twenty and 1.5, is still a default for the
/// edited mark and the history's Original.
#[test]
fn an_older_build_s_start_is_no_develop() {
    for file in [
        r#"{"floors": {"read": 10, "write": 10}, "current": {"version": 10, "process": 4, "sharpen": {"iterations": 10}}, "id": "a"}"#,
        r#"{"floors": {"read": 10, "write": 10}, "current": {"version": 10, "process": 4}, "id": "b"}"#,
    ] {
        let s = Sidecar::from_json(file, &Edit::default()).unwrap();
        assert_eq!(s.current().noise.strength, THEN, "{file}");
        assert!(
            Edit::raw_defaults()
                .iter()
                .any(|d| s.current().develops_as(d)),
            "{file}"
        );
    }
    let mut set = Edit::default();
    set.noise.strength = 2.0;
    assert!(!Edit::raw_defaults().iter().any(|d| set.develops_as(d)));
}

/// A frame a build before 10 wrote at its own start, its 1.5 and
/// nothing else, is one nobody developed (§724): it starts at 1. One at
/// any other Strength was set, a develop it keeps.
#[test]
fn a_frame_before_10_nobody_developed_starts_at_one() {
    for file in [r#"{"current": {"version": 9}}"#, r#"{"current": {}}"#] {
        let s = Sidecar::from_json(file, &Edit::default()).unwrap();
        assert!(!s.line.recorded(), "{file}");
        assert_eq!(s.current().noise.strength, NEW, "{file}");
    }
    let s = Sidecar::from_json(
        r#"{"current": {"version": 9, "noise": {"strength": 1.0}}}"#,
        &Edit::default(),
    )
    .unwrap();
    assert!(s.line.recorded());
    assert_eq!(s.current().noise.strength, NEW);
}

/// A preset or a copy carries the Strength only with the noise section,
/// and a preset an earlier build wrote with the section and no Strength
/// carries that build's 1.5.
#[test]
fn a_preset_carries_the_strength_with_its_section() {
    let old_edit = old().current().clone();
    let new_edit = Edit::default();
    let light = Preset::from_edit("Light", &new_edit, &[Section::Light]);
    assert_eq!(light.applied(&old_edit).noise.strength, THEN);
    let noise = Preset::from_edit("Noise", &new_edit, &[Section::Noise]);
    assert_eq!(noise.applied(&old_edit).noise.strength, NEW);
    let back = Preset::from_json(&noise.to_json()).unwrap();
    assert_eq!(back.applied(&old_edit).noise.strength, NEW);
    let p = Preset::from_json(
        r#"{"version": 10, "name": "Clean", "sections": ["noise"], "edit": {"noise": {"profiled": true}}}"#,
    )
    .unwrap();
    assert_eq!(p.applied(&Edit::default()).noise.strength, THEN);
}
