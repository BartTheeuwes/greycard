//! The baseline: the stops a raw is brightened by before its own
//! exposure, per body.
//!
//! The Exposure slider's zero is the default develop, and the default
//! develop of a raw is the scene brightened by its body's baseline
//! (the finish adds it where the exposure turns into a gain). One
//! number served every body until the default develop was measured
//! against each camera's own JPEG over a library (`greycard-ui
//! --measure-baseline`): the bodies differ, and a body whose median
//! sits apart from the bodies the Lightroom comparisons found right at
//! [`DEFAULT`] by more than a body's own spread gets its own number
//! here. This is the structure of Adobe's `BaselineExposure`, one
//! number a body.
//!
//! An edit written before the bodies had numbers of their own was made
//! against [`BEFORE_BODIES`] whatever its body, and keeps it
//! ([`crate::Light::baseline`], set by [`crate::migrate`]), so a
//! picture someone finished does not move under them.
//!
//! A DNG that carries its maker's `BaselineExposure` ([`makers`]) opens
//! at [`NEUTRAL`] plus that tag ([`of_tag`]), as Lightroom opens it
//! at the tag. The tag is additive on Adobe's
//! scale, and the numbers here were fitted against Lightroom renders
//! that already carried Adobe's own baseline for the reference bodies,
//! so the tag does not go in [`DEFAULT`]'s place: the neutral is our
//! number less Adobe's for those bodies. It reaches a frame through
//! its start, not its body: the stops the tag puts a new edit's zero
//! over its body's number are part of the lift a frame gives its new
//! edit ([`file_lift`], [`FrameStart`], `Edit::lift`), so an edit
//! made before the rule, which holds no such lift, keeps the body's
//! number it was made against, as an edit made before a Fujifilm
//! frame's lift keeps its brightness. A file of ours (a merge, a
//! linear DNG of a develop) carries our headroom in the tag, not the
//! maker's word, and opens by its body as before. A camera profile's
//! `BaselineExposureOffset`, which the specification adds on top of
//! the file's tag, is applied only where the profile's own tone curve
//! and look table read the picture (`adobe_lift`, the look's
//! baseline): it belongs to Adobe's curve, and under ours the neutral
//! stands in for it.

/// The stops our default develop sits over a file's `BaselineExposure`
/// for the same brightness: [`DEFAULT`] less Adobe's tag for the
/// reference bodies. It rests on one figure: Lightroom's own panorama
/// DNGs of an R6 Mark II, one of the two bodies [`DEFAULT`] was fitted
/// on against Lightroom's exports (§141, §348), carry 0.36, so 0.8
/// less 0.36. The only Adobe DNG Converter files on hand, a Nikon
/// D800's, carry 0.35: another body's Adobe baseline that happens to
/// match, not a second measurement (they are focus stacks whose
/// samples sit 0.2 to 0.5 stops under their raws', so their brightness
/// measures nothing). The GFX 100S II's panoramas carry -0.01, which
/// puts an Adobe DNG of it at 0.43, under its raw's 0.52, the way
/// Lightroom's own renders put that body under the Canons (§342). The
/// R5 Mark II's tag, the other reference body's, is not measured: if it
/// differs, the neutral is 0.8 less the two bodies' mean.
pub const NEUTRAL: f32 = 0.44;

/// The baseline of a body not in [`BODIES`], in stops: where the
/// first reference frames put a Canon's default against Lightroom's
/// and the camera's JPEG.
pub const DEFAULT: f32 = 0.8;

/// The baseline every edit was made against before [`BODIES`]: what a
/// sidecar written then keeps.
pub const BEFORE_BODIES: f32 = 0.8;

/// The bodies whose default develop sits apart from the rest against
/// their camera's own JPEG, and their baseline in stops: [`DEFAULT`]
/// plus the median over the body's sessions (a folder each, the median
/// of its frames without an adaptive setting) of the stops the
/// Exposure slider moves to land the default develop on the camera's
/// JPEG, less the same median over the R5 Mark II's and R6 Mark II's
/// sessions, the bodies Lightroom's own exports put at [`DEFAULT`].
/// A body is here only when that difference, and the same over frames
/// rather than sessions, are both past 0.15 stops on one side, from
/// five sessions or more. The GFX 100S II: 32 frames in 6 sessions,
/// -0.28 by session and -0.18 by frame. The names are as the library
/// names a camera (`camera_name`), compared with case, spaces and
/// punctuation dropped.
pub const BODIES: &[(&str, f32)] = &[("Fujifilm GFX 100S II", 0.52)];

/// A body's name as the tables compare it: case, spaces and
/// punctuation dropped.
pub fn key(s: &str) -> String {
    s.chars()
        .filter(char::is_ascii_alphanumeric)
        .map(|c| c.to_ascii_lowercase())
        .collect()
}

/// The baseline for a raw of `camera` (as the library names a body);
/// [`DEFAULT`] for none or one not in [`BODIES`].
pub fn for_body(camera: Option<&str>) -> f32 {
    let Some(camera) = camera else {
        return DEFAULT;
    };
    let want = key(camera);
    BODIES
        .iter()
        .find(|(name, _)| key(name) == want)
        .map_or(DEFAULT, |(_, b)| *b)
}

/// [`for_body`] from a raw's make and model as the decoder gives them.
pub fn for_make_model(make: &str, model: &str) -> f32 {
    for_body(Some(&greycard_core::raw::camera_name(make, model)))
}

/// The baseline a maker's `BaselineExposure` of `tag` stops asks for,
/// on our scale.
pub fn of_tag(tag: f32) -> f32 {
    NEUTRAL + tag
}

/// The stops a file's own `BaselineExposure` ([`makers`], or
/// `Probe::makers_baseline` read from a header) puts a new edit's zero
/// over the body's number for `make` and `model`: [`of_tag`] less
/// [`for_make_model`], in hundredths of a stop as the finish keeps a
/// baseline; none for a file without the tag, and none where the two
/// agree within [`FILE_LIFT_FLOOR`], as an Adobe DNG of an R6 Mark II
/// (0.36) or of a body tagged 0.35 does, so a difference nobody sees
/// does not hold a file at level 27 against older builds.
pub fn file_lift(makers: Option<f32>, make: &str, model: &str) -> Option<f32> {
    let stops = of_tag(makers?) - for_make_model(make, model);
    let stops = (stops * 100.0).round() / 100.0;
    (stops.abs() >= FILE_LIFT_FLOOR).then_some(stops)
}

/// The least file lift ([`file_lift`]) a start carries, in stops.
pub const FILE_LIFT_FLOOR: f32 = 0.03;

/// [`file_lift`] of a decoded raw.
pub fn file_lift_of(frame: &greycard_core::RawFrame) -> Option<f32> {
    file_lift(makers(frame), &frame.make, &frame.model)
}

/// What a new edit of a frame carries in [`crate::Edit::lift`]: its
/// capture's lift (a Fujifilm DR setting's, `Shot::exposure_lift`) and
/// its file's ([`file_lift`]) together, held by [`lift`].
pub fn start_lift(capture: Option<f32>, file: Option<f32>) -> Option<f32> {
    match (capture.filter(|s| s.is_finite()), file) {
        (None, None) => None,
        (c, f) => lift(Some(c.unwrap_or(0.0) + f.unwrap_or(0.0))),
    }
}

/// The stops a frame puts its meant brightness over its samples, as
/// its file states: a dynamic-range setting's (`Shot::exposure_lift`,
/// `decode::exposure_lift_path`: a Fujifilm frame's DR200 one stop,
/// DR400 two), and a DNG's own `BaselineExposure` against its body's
/// number ([`file_lift`]), which can be under zero. What a new edit of
/// the frame carries in [`crate::Edit::lift`], added to the zero its
/// Exposure rests at. None for zero and a frame that says nothing; held
/// to four stops either way, past any setting a camera has. The one
/// rule every maker of a frame's first state goes by.
pub fn lift(stops: Option<f32>) -> Option<f32> {
    stops
        .filter(|s| s.is_finite() && *s != 0.0)
        .map(|s| s.clamp(-4.0, 4.0))
}

/// What a frame gives a new edit of it: its lift ([`start_lift`]: its
/// capture's and its file's `BaselineExposure`'s) and whether its file
/// carries its own render (a phone's DNG, `RawFrame::own_render`). Read
/// from the index row, the file's head, or a probe, and laid on a start
/// by [`FrameStart::start`], the one way every maker of a frame's first
/// state takes it.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct FrameStart {
    pub lift: Option<f32>,
    pub own_render: bool,
}

impl FrameStart {
    /// A frame's start with a lift alone, as every frame but a phone's
    /// DNG has.
    pub fn lifted(stops: Option<f32>) -> Self {
        FrameStart {
            lift: stops,
            own_render: false,
        }
    }

    /// A decoded raw's start: its capture's lift and its file's
    /// ([`start_lift`]), and whether it carries its own render.
    pub fn of_frame(frame: &greycard_core::RawFrame) -> Self {
        FrameStart {
            lift: start_lift(frame.shot.exposure_lift, file_lift_of(frame)),
            own_render: frame.own_render(),
        }
    }

    /// `edit` as the frame starts it: its lift as [`lift`] holds it,
    /// and the file's own render on where the file carries one
    /// ([`crate::Edit::own_render`]), none otherwise.
    pub fn start(self, mut edit: crate::Edit) -> crate::Edit {
        edit.lift = lift(self.lift);
        edit.own_render = self.own_render.then_some(true);
        edit
    }

    /// The fact a start holds (a line nobody developed): its lift, and
    /// whether it carries the file's own render, on or off.
    pub fn of(edit: &crate::Edit) -> Self {
        FrameStart {
            lift: edit.lift,
            own_render: edit.own_render.is_some(),
        }
    }
}

/// The stops below our baseline that a raw carrying no
/// `BaselineExposure` of its maker's (every format but DNG) is read at
/// under a camera profile's own tone curve, since Adobe's own numbers
/// for those bodies are inside its converter. Measured, not derived:
/// matching mid grey through Adobe Standard's curve gives 0.53, but
/// against the cameras' own JPEGs that left three Olympus frames 1.9
/// to 3.0 L* dark, and 0.37 centers them. The one number: the curve
/// and the profile's look table both read it ([`adobe_lift`]).
pub const ADOBE_GREY_LIFT: f32 = 0.37;

/// A DNG's own `BaselineExposure`, the maker's word for the camera, in
/// stops: none for a file without the tag, and none for one of ours (a
/// merge, a linear DNG of a develop), whose tag is our headroom.
/// Held to ten stops either way.
pub fn makers(frame: &greycard_core::RawFrame) -> Option<f32> {
    greycard_core::raw::makers_baseline(
        frame.dng.baseline_exposure,
        frame.dng.ours,
        frame.dng.merged.is_some(),
    )
}

/// The stops a camera profile's own tone curve, and the profile's look
/// table before it, read the picture at over our baseline `ours`:
/// Adobe's `BaselineExposure` less ours. A DNG's own tag ([`makers`])
/// is Adobe's; a raw without one stands in with ours less
/// [`ADOBE_GREY_LIFT`].
pub fn adobe_lift(ours: f32, makers: Option<f32>) -> f32 {
    makers.map_or(-ADOBE_GREY_LIFT, |adobe| adobe - ours)
}

/// The stops a merge of ours stored its samples under the reference
/// frame's scale, as its own tag says; nothing for any other file. An
/// exposure on top of the baseline, so the merge opens at the
/// reference's brightness, and not part of the baseline: the display
/// white follows the body's alone, and the merge renders as its
/// reference did with the range over it left for the Highlights.
pub fn headroom(frame: &greycard_core::RawFrame) -> f32 {
    frame.dng.merged.as_ref().map_or(0.0, |m| m.headroom_stops)
}

/// A merge's `headroom` as the render shows the merge brighter by it:
/// in hundredths of a stop, as the finish's baseline keeps it. What
/// the capture sharpen, the export's sharpen, and Dehaze read a merge's
/// levels at, so they read one scale, the one the picture is shown at.
pub fn shown(headroom: f32) -> f32 {
    f32::from((headroom * 100.0).round() as i16) / 100.0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_body_in_the_table_takes_its_own() {
        let gfx = BODIES[0].1;
        assert_eq!(for_body(Some("Fujifilm GFX 100S II")), gfx);
        assert_eq!(for_body(Some("fujifilm gfx100s ii")), gfx);
        assert_eq!(for_make_model("FUJIFILM", "GFX100S II"), gfx);
    }

    #[test]
    fn a_body_not_in_the_table_keeps_the_default() {
        assert_eq!(for_body(Some("Canon EOS R5 Mark II")), DEFAULT);
        assert_eq!(for_body(Some("Canon EOS R6 Mark II")), DEFAULT);
        assert_eq!(for_body(Some("Some Other Body")), DEFAULT);
        assert_eq!(for_body(None), DEFAULT);
        assert_eq!(DEFAULT, BEFORE_BODIES);
    }

    /// A frame its dynamic range exposed under lifts by that many
    /// stops, DR400 two, DR200 one; DR100 and a frame that says
    /// nothing, none; a file's tag can take it under zero; past four
    /// stops either way is no setting, and is held.
    #[test]
    fn a_dr_frame_lifts_by_its_stops() {
        assert_eq!(lift(Some(2.0)), Some(2.0));
        assert_eq!(lift(Some(1.0)), Some(1.0));
        assert_eq!(lift(Some(0.0)), None);
        assert_eq!(lift(None), None);
        assert_eq!(lift(Some(f32::NAN)), None);
        assert_eq!(lift(Some(-1.0)), Some(-1.0));
        assert_eq!(lift(Some(9.0)), Some(4.0));
        assert_eq!(lift(Some(-9.0)), Some(-4.0));
    }

    /// The lift is the frame's: a Light preset laid on a DR400 frame's
    /// edit keeps the frame's two stops, and a paste or sync of the
    /// Light, or of its exposure alone, from a DR100 frame onto a DR400
    /// frame and back keeps each frame's own, the exposure going across.
    /// Nor is it a develop: an edit with only its lift is a default.
    #[test]
    fn no_preset_paste_or_sync_carries_a_frames_lift() {
        use crate::preset::{Choice, Part};
        use crate::{Edit, Preset, Section};
        let dr400 = Edit {
            lift: lift(Some(2.0)),
            ..Edit::default()
        };
        let mut dr100 = Edit::default();
        dr100.light.exposure = 0.7;
        let preset = Preset::from_edit("Bright", &dr100, &[Section::Light]);
        let laid = preset.applied(&dr400);
        assert_eq!(laid.lift, Some(2.0));
        assert_eq!(laid.light.exposure, 0.7);
        for choice in [
            Choice::whole(&[Section::Light]),
            Choice {
                parts: vec![Part::LightExposure],
                ..Choice::default()
            },
        ] {
            let onto_dr400 = Preset::between_frames(&dr100, &choice).applied(&dr400);
            assert_eq!(onto_dr400.lift, Some(2.0), "{choice:?}");
            assert_eq!(onto_dr400.light.exposure, 0.7);
            let mut source = dr400.clone();
            source.light.exposure = -0.4;
            let onto_dr100 = Preset::between_frames(&source, &choice).applied(&dr100);
            assert_eq!(onto_dr100.lift, None, "{choice:?}");
            assert_eq!(onto_dr100.light.exposure, -0.4);
        }
        assert!(Edit::raw_defaults().iter().any(|d| dr400.develops_as(d)));
        let mut off = Edit::raw_without_lens();
        off.lift = dr400.lift;
        assert!(Edit::raw_defaults().iter().any(|d| off.develops_as(d)));
    }

    /// The file's own render is the frame's as the lift is: a preset, a
    /// paste, or a sync of the whole edit's sections, or of the camera
    /// alone, from an ordinary raw onto a phone's frame keeps the
    /// phone's own render, on or off, and one from the phone's frame onto
    /// an ordinary raw gives it none and so no level of it. On is a
    /// frame's start and no develop; off is a develop.
    #[test]
    fn no_preset_paste_or_sync_carries_a_frames_own_render() {
        use crate::preset::Choice;
        use crate::{Edit, Preset, Section};
        let ordinary = Edit::default();
        for own in [Some(true), Some(false)] {
            let phone = Edit {
                own_render: own,
                ..Edit::default()
            };
            for sections in [Section::ALL, &[Section::Camera][..]] {
                let preset = Preset::from_edit("Look", &ordinary, sections);
                assert_eq!(preset.applied(&phone).own_render, own, "{sections:?}");
                let choice = Choice::whole(sections);
                let across = Preset::between_frames(&ordinary, &choice).applied(&phone);
                assert_eq!(across.own_render, own, "{sections:?}");
                let back = Preset::between_frames(&phone, &choice).applied(&ordinary);
                assert_eq!(back.own_render, None, "{sections:?}");
                assert!(crate::levels::write_floor([&back]) < 17, "{sections:?}");
                let made = Preset::from_edit("Phone", &phone, sections);
                let laid = made.applied(&ordinary);
                assert_eq!(laid.own_render, None, "{sections:?}");
                assert!(crate::levels::write_floor([&laid]) < 17, "{sections:?}");
            }
        }
        let start = FrameStart {
            lift: None,
            own_render: true,
        }
        .start(Edit::default());
        assert!(start.wants_own_render());
        assert!(Edit::raw_defaults().iter().any(|d| start.develops_as(d)));
        let mut off = start.clone();
        off.own_render = Some(false);
        assert!(!Edit::raw_defaults().iter().any(|d| off.develops_as(d)));
        assert!(!off.develops_as(&start) && !start.develops_as(&off));
        assert_eq!(FrameStart::of(&start), FrameStart::of(&off));
    }

    /// A lift a file holds is read by the same rule: none for zero,
    /// under, or not a number (so the file is not held at its level),
    /// held to the bound past it.
    #[test]
    fn a_lift_is_normalized_on_read() {
        let read = |lift: &str| {
            serde_json::from_str::<crate::Edit>(&format!(r#"{{"version": 10, "lift": {lift}}}"#))
                .unwrap()
                .lift
        };
        assert_eq!(read("2.0"), Some(2.0));
        assert_eq!(read("0"), None);
        assert_eq!(read("-1.5"), Some(-1.5));
        assert_eq!(read("null"), None);
        assert_eq!(read(r#""x""#), None);
        assert_eq!(read("9.5"), Some(4.0));
        let e = crate::Edit {
            lift: read("0"),
            ..crate::Edit::default()
        };
        assert_eq!(crate::levels::write_floor([&e]), crate::VERSION);
    }

    /// An edit a build before the bodies' baselines migrated (its zero
    /// kept at [`BEFORE_BODIES`]) with lens corrections off is not a
    /// default: the zero it was made against is a develop, as on master.
    #[test]
    fn a_pre_v6_lens_off_edit_is_not_a_default() {
        let mut old = crate::Edit::raw_without_lens();
        old.light.baseline = Some(BEFORE_BODIES);
        assert!(
            !crate::Edit::raw_defaults()
                .iter()
                .any(|d| old.develops_as(d))
        );
    }

    /// A frame with no `BaselineExposure` of its maker's in `make` and
    /// `model`'s body, decoded.
    fn frame(make: &str, model: &str) -> greycard_core::RawFrame {
        use greycard_core::raw::{LevelPattern, Levels, Orientation, Samples, SensorLayout};
        greycard_core::RawFrame {
            make: make.into(),
            model: model.into(),
            other_names: Vec::new(),
            width: 1,
            height: 1,
            channels: 1,
            layout: SensorLayout::Monochrome,
            samples: Samples::U16(vec![0]),
            levels: Levels {
                black: LevelPattern::uniform(0.0, 1),
                white: LevelPattern::uniform(1.0, 1),
                black_deltas: None,
                saturation: None,
            },
            as_shot_coefficients: None,
            calibrations: Vec::new(),
            crop: None,
            orientation: Orientation::Normal,
            shot: Default::default(),
            dng: Default::default(),
        }
    }

    /// A DNG that carries its maker's tag `t` opens at the neutral plus
    /// `t`, whatever its body; the difference from its body's number
    /// is its file's lift, which a new edit carries. A native raw, or
    /// a DNG with no tag, opens at its body's, with no file lift.
    #[test]
    fn a_dngs_own_tag_gives_the_neutral_plus_it() {
        let gfx = BODIES[0].1;
        let mut f = frame("FUJIFILM", "GFX100S II");
        assert_eq!(file_lift_of(&f), None, "a native raw keeps its body's");
        for t in [-0.5_f32, 0.0, 0.35, 0.9, 3.34] {
            f.dng.baseline_exposure = Some(t);
            let lift = file_lift_of(&f).unwrap();
            assert!((gfx + lift - (NEUTRAL + t)).abs() < 0.006, "{t}: {lift}");
        }
        // Another body's: the default under it.
        let mut canon = frame("Canon", "EOS R6 Mark II");
        assert_eq!(file_lift_of(&canon), None);
        canon.dng.baseline_exposure = Some(1.0);
        assert!((file_lift_of(&canon).unwrap() - (NEUTRAL + 1.0 - DEFAULT)).abs() < 1e-6);
        // Adobe's tag for the reference body puts it where its raw
        // opens: no lift at all.
        canon.dng.baseline_exposure = Some(DEFAULT - NEUTRAL);
        assert_eq!(file_lift_of(&canon), None);
        // Under the floor is none, so no file is held at level 27 for a
        // hundredth of a stop: a D800's Adobe tag, 0.35, gives none.
        canon.dng.baseline_exposure = Some(0.35);
        assert_eq!(file_lift_of(&canon), None);
        canon.dng.baseline_exposure = Some(0.32);
        assert_eq!(file_lift_of(&canon), Some(-0.04));
        // A start takes the capture's and the file's together.
        assert_eq!(start_lift(None, None), None);
        assert_eq!(start_lift(Some(0.0), None), None);
        assert_eq!(start_lift(Some(2.0), None), Some(2.0));
        assert_eq!(start_lift(None, Some(-0.36)), Some(-0.36));
        assert_eq!(start_lift(Some(1.0), Some(-0.25)), Some(0.75));
        assert_eq!(start_lift(Some(1.0), Some(-1.0)), None);
    }

    /// Our own DNGs open by their body as before: one we wrote and a
    /// merge carry our headroom in the tag, not the maker's word, and
    /// the merge's headroom stays an exposure apart from the baseline.
    #[test]
    fn our_own_dngs_keep_their_bodys_baseline() {
        let mut f = frame("FUJIFILM", "GFX100S II");
        f.dng.baseline_exposure = Some(0.9);
        f.dng.ours = true;
        assert_eq!(makers(&f), None);
        assert_eq!(file_lift_of(&f), None);
        assert_eq!(FrameStart::of_frame(&f).lift, None);
        f.dng.ours = false;
        assert_eq!(headroom(&f), 0.0);
        f.dng.merged = Some(greycard_core::merge::Tag {
            kind: "hdr".into(),
            headroom_stops: 2.5,
            ..Default::default()
        });
        assert_eq!(makers(&f), None);
        assert_eq!(file_lift_of(&f), None);
        assert_eq!(headroom(&f), 2.5);
    }

    /// An edit made before the rule holds no file lift, so it is drawn
    /// at its body's number whatever its DNG carries; a new start of
    /// the same frame carries the lift, and is still no develop.
    /// Nothing between frames carries it: it is the frame's.
    #[test]
    fn an_edit_made_before_keeps_its_bodys_zero() {
        use crate::preset::Choice;
        use crate::{Edit, Preset, Section};
        let mut f = frame("Leica Camera AG", "LEICA M11");
        f.dng.baseline_exposure = Some(0.0);
        let mut old = Edit::default();
        old.light.exposure = 0.3;
        assert_eq!(old.look_baseline(&f.make, &f.model, 0.0), DEFAULT);
        let start = FrameStart::of_frame(&f).start(Edit::default());
        assert!((start.lift.unwrap() - (NEUTRAL - DEFAULT)).abs() < 1e-6);
        assert!((start.look_baseline(&f.make, &f.model, 0.0) - NEUTRAL).abs() < 1e-6);
        assert!(Edit::raw_defaults().iter().any(|d| start.develops_as(d)));
        let across = Preset::between_frames(&start, &Choice::whole(Section::ALL)).applied(&old);
        assert_eq!(across.lift, None);
    }
}
