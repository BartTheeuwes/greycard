use super::*;

/// A GPU's memory is its own only where its adapter is known not to
/// share the machine's, and never on a Mac; Core ML's, the NPU's, and
/// the processor's are the machine's whatever the adapter is.
#[test]
fn memory_is_a_cards_own_only_where_that_is_known() {
    assert!(apart(Some(false), false));
    assert!(!apart(None, false), "not known is shared");
    assert!(!apart(Some(true), false));
    assert!(!apart(Some(false), true), "a Mac's is shared");
    set_test_unified(Some(false));
    for gpu in [Provider::WebGpu, Provider::Cuda] {
        assert_eq!(has_its_own_memory(gpu), !cfg!(target_os = "macos"));
    }
    for other in [Provider::CoreMl, Provider::Npu, Provider::Cpu] {
        assert!(!has_its_own_memory(other), "{other:?}");
    }
    set_test_unified(None);
}

/// A Subject on a WebGPU machine with neither model: the GPU file
/// is offered; its fetch fails (faked here), and the original is
/// offered next; declining the original leaves the shape waiting;
/// the original arriving is asked for. Declining the GPU file also
/// turns to the original rather than blocking it.
#[test]
fn a_subject_turns_to_the_original_when_the_gpu_model_cannot_be_had() {
    use greycard_ai::{Provider, SUBJECT, SUBJECT_WEBGPU};
    let gpu = [Provider::WebGpu, Provider::Cpu];
    let shape = Shape::Subject { fine: false };
    let nothing = |_: &greycard_ai::Model| false;
    // Nothing in the store yet: the record cannot say the original
    // failed on WebGPU, since it has never been tried.
    let no_record = nothing;
    let (mut declined, mut failed) = (Vec::new(), Vec::new());

    assert_eq!(
        step(&shape, nothing, &gpu, &declined, &failed, true, no_record),
        Some(Step::Offer(&SUBJECT_WEBGPU, false))
    );
    // The sheet is up or a fetch is on its way: wait.
    assert_eq!(
        step(&shape, nothing, &gpu, &declined, &failed, false, no_record),
        Some(Step::Wait)
    );
    // Its fetch fails.
    failed.push(SUBJECT_WEBGPU.id);
    assert_eq!(
        step(&shape, nothing, &gpu, &declined, &failed, true, no_record),
        Some(Step::Offer(&SUBJECT, false))
    );
    // Offline, the original fails too: no third offer.
    {
        let mut failed = failed.clone();
        failed.push(SUBJECT.id);
        assert_eq!(
            step(&shape, nothing, &gpu, &declined, &failed, true, no_record),
            Some(Step::Wait)
        );
        // Once it is in the store after all, it is asked for.
        let original = |m: &greycard_ai::Model| m.id == SUBJECT.id;
        assert_eq!(
            step(&shape, original, &gpu, &declined, &failed, true, no_record),
            Some(Step::Ask(&SUBJECT))
        );
    }
    declined.push(SUBJECT.id);
    assert_eq!(
        step(&shape, nothing, &gpu, &declined, &failed, true, no_record),
        Some(Step::Wait)
    );
    let original = |m: &greycard_ai::Model| m.id == SUBJECT.id;
    assert_eq!(
        step(&shape, original, &gpu, &declined, &failed, true, no_record),
        Some(Step::Ask(&SUBJECT))
    );

    // Declined, not failed: the same turn to the original.
    let (declined, failed) = (vec![SUBJECT_WEBGPU.id], Vec::new());
    assert_eq!(
        step(&shape, nothing, &gpu, &declined, &failed, true, no_record),
        Some(Step::Offer(&SUBJECT, false))
    );
    // And on a CPU-only machine the original from the start.
    assert_eq!(
        step(&shape, nothing, &[Provider::Cpu], &[], &[], true, no_record),
        Some(Step::Offer(&SUBJECT, false))
    );
}

/// The original already in the store, and on record as failing on
/// WebGPU for this adapter: the rewrite is offered, and the offer
/// says why. Declining it leaves the original in use, not waiting.
#[test]
fn a_subject_already_in_the_store_offers_the_rewrite_when_it_falls_back() {
    use greycard_ai::{Provider, SUBJECT, SUBJECT_WEBGPU};
    let gpu = [Provider::WebGpu, Provider::Cpu];
    let shape = Shape::Subject { fine: false };
    let original = |m: &greycard_ai::Model| m.id == SUBJECT.id;
    let failed_on_webgpu = |_: &greycard_ai::Model| true;

    assert_eq!(
        step(&shape, original, &gpu, &[], &[], true, failed_on_webgpu),
        Some(Step::Offer(&SUBJECT_WEBGPU, true)),
        "the store's original falls back to the CPU here: the rewrite is offered"
    );
    // Declined: the original stands, asked for rather than waited on.
    assert_eq!(
        step(
            &shape,
            original,
            &gpu,
            &[SUBJECT_WEBGPU.id],
            &[],
            true,
            failed_on_webgpu
        ),
        Some(Step::Ask(&SUBJECT))
    );
    // Nothing on record: the original stands from the start.
    let no_record = |_: &greycard_ai::Model| false;
    assert_eq!(
        step(&shape, original, &gpu, &[], &[], true, no_record),
        Some(Step::Ask(&SUBJECT))
    );
    // Another sheet up, or a fetch already running: nothing can be
    // offered this round, but the original already runs, so it is
    // asked for rather than left waiting on an offer that is not
    // coming.
    assert_eq!(
        step(&shape, original, &gpu, &[], &[], false, failed_on_webgpu),
        Some(Step::Ask(&SUBJECT))
    );
}

/// A Background wants exactly what a Subject want does: the same
/// model, the same fallback to the store's own original when
/// nothing can be offered this round. Before this was fixed,
/// `step` only recognized `Shape::Subject` for that fallback,
/// so a Background waited on an offer that was not coming while a
/// Subject in the same mask already ran.
#[test]
fn a_background_falls_back_to_the_original_exactly_as_a_subject_does() {
    use greycard_ai::{Provider, SUBJECT, SUBJECT_WEBGPU};
    let gpu = [Provider::WebGpu, Provider::Cpu];
    let shape = Shape::Background { fine: false };
    let original = |m: &greycard_ai::Model| m.id == SUBJECT.id;
    let failed_on_webgpu = |_: &greycard_ai::Model| true;

    assert_eq!(
        step(&shape, original, &gpu, &[], &[], true, failed_on_webgpu),
        Some(Step::Offer(&SUBJECT_WEBGPU, true))
    );
    assert_eq!(
        step(
            &shape,
            original,
            &gpu,
            &[SUBJECT_WEBGPU.id],
            &[],
            true,
            failed_on_webgpu
        ),
        Some(Step::Ask(&SUBJECT))
    );
    let no_record = |_: &greycard_ai::Model| false;
    assert_eq!(
        step(&shape, original, &gpu, &[], &[], true, no_record),
        Some(Step::Ask(&SUBJECT))
    );
    // The sheet busy, the WebGPU rewrite on record as failing: the
    // store's own original already runs, so a Background is asked
    // for it rather than left waiting, exactly as a Subject is.
    assert_eq!(
        step(&shape, original, &gpu, &[], &[], false, failed_on_webgpu),
        Some(Step::Ask(&SUBJECT))
    );
}

/// A Sky wants the prior, then SAM: each offered in turn, and asked
/// for once both are in. SAM declined or failing leaves the prior
/// alone asked for, its own labels the outline.
#[test]
fn a_sky_is_offered_the_prior_then_sam_and_runs_without_sam_if_it_must() {
    use greycard_ai::{Provider, SAM, SKY, SUBJECT};
    let gpu = [Provider::WebGpu, Provider::Cpu];
    let shape = Shape::Sky { picks: Vec::new() };
    let no_record = |_: &greycard_ai::Model| false;
    let nothing = |_: &greycard_ai::Model| false;
    assert_eq!(
        step(&shape, nothing, &gpu, &[], &[], true, no_record),
        Some(Step::Offer(&SKY, false))
    );
    let prior = |m: &greycard_ai::Model| m.id == SKY.id;
    assert_eq!(
        step(&shape, prior, &gpu, &[], &[], true, no_record),
        Some(Step::Offer(&SAM, false))
    );
    let both = |m: &greycard_ai::Model| m.id == SKY.id || m.id == SAM.id;
    assert_eq!(
        step(&shape, both, &gpu, &[], &[], true, no_record),
        Some(Step::Ask(&SKY))
    );
    assert_eq!(
        step(&shape, prior, &gpu, &[SAM.id], &[], true, no_record),
        Some(Step::Ask(&SKY))
    );
    assert_eq!(
        step(&shape, prior, &gpu, &[], &[SAM.id], true, no_record),
        Some(Step::Ask(&SKY))
    );
    // The prior declined: the shape waits, whatever else the store
    // has; the Subject original is never asked for in its place.
    let subject_too = |m: &greycard_ai::Model| m.id == SUBJECT.id || m.id == SAM.id;
    assert_eq!(
        step(&shape, subject_too, &gpu, &[SKY.id], &[], true, no_record),
        Some(Step::Wait)
    );
    assert_eq!(
        step(&shape, subject_too, &gpu, &[], &[], false, no_record),
        Some(Step::Wait)
    );
}

/// A Whole person with the People model in the store is asked for
/// at once, and the Subject model its edge runs is offered beside
/// it, as a Subject would be offered; not with either Subject file
/// in, the sheet busy, or that file declined; never for another
/// part.
#[test]
fn a_whole_person_runs_at_once_and_offers_subject_beside_it() {
    use greycard_ai::{Provider, SAM3, SUBJECT, SUBJECT_WEBGPU};
    use greycard_edit::mask::Route;
    let gpu = [Provider::WebGpu, Provider::Cpu];
    let no_record = |_: &greycard_ai::Model| false;
    let whole = Shape::Part {
        phrase: "person".into(),
        route: Route::Whole,
        person: None,
    };
    let hair = Shape::Part {
        phrase: "hair".into(),
        route: Route::Whole,
        person: None,
    };
    let people: fn(&greycard_ai::Model) -> bool = |m| m.id == SAM3.id;
    assert_eq!(
        step(&whole, people, &gpu, &[], &[], true, no_record),
        Some(Step::Ask(&SAM3))
    );
    let offer = |shape, have, declined: &[&'static str], free| {
        edge_offer(shape, have, &gpu, declined, &[], free, no_record).map(|m| m.id)
    };
    assert_eq!(offer(&whole, people, &[], true), Some(SUBJECT_WEBGPU.id));
    assert_eq!(offer(&hair, people, &[], true), None);
    assert_eq!(offer(&whole, people, &[], false), None);
    // The GPU file declined: the original, as for a Subject.
    assert_eq!(
        offer(&whole, people, &[SUBJECT_WEBGPU.id], true),
        Some(SUBJECT.id)
    );
    assert_eq!(
        offer(&whole, people, &[SUBJECT_WEBGPU.id, SUBJECT.id], true),
        None
    );
    let with_subject: fn(&greycard_ai::Model) -> bool = |m| m.id == SAM3.id || m.id == SUBJECT.id;
    assert_eq!(offer(&whole, with_subject, &[], true), None);
}

/// An Object waiting on SAM with the sheet busy waits: the Subject
/// original in the store is not asked for in SAM's place.
#[test]
fn an_object_waiting_on_sam_is_not_given_the_subject_model() {
    use greycard_ai::{Provider, SUBJECT};
    let shape = Shape::Object {
        picks: vec![greycard_edit::mask::Pick {
            pos: [0.5, 0.5],
            positive: true,
        }],
        boxes: Vec::new(),
        fine: false,
    };
    let subject = |m: &greycard_ai::Model| m.id == SUBJECT.id;
    assert_eq!(
        step(
            &shape,
            subject,
            &[Provider::Cpu],
            &[],
            &[],
            false,
            |_: &greycard_ai::Model| false
        ),
        Some(Step::Wait)
    );
}

/// With nobody to offer a fetch to, the window's chooser with no
/// declines: the store's original, on record as failing on WebGPU
/// and with no rewrite beside it, is run (the window runs it once
/// the rewrite's offer is declined), where `model_with` alone named
/// the rewrite the store has not got; an empty store names what
/// `model_with` names, which the export then reports missing.
#[test]
fn an_unattended_subject_runs_the_original_the_store_has() {
    use greycard_ai::{Provider, SUBJECT, SUBJECT_WEBGPU};
    let gpu = [Provider::WebGpu, Provider::Cpu];
    let shape = Shape::Subject { fine: false };
    let original = |m: &Model| m.id == SUBJECT.id;
    let failed_on_webgpu = |_: &Model| true;
    assert_eq!(
        unattended_with(&shape, original, &gpu, &[], failed_on_webgpu).map(|m| m.id),
        Some(SUBJECT.id)
    );
    assert_eq!(
        model_with(&shape, original, &gpu, &[], failed_on_webgpu).map(|m| m.id),
        Some(SUBJECT_WEBGPU.id),
        "the guess without the chooser"
    );
    let nothing = |_: &Model| false;
    let no_record = |_: &Model| false;
    for providers in [&gpu[..], &[Provider::Cpu]] {
        let chosen = unattended_with(&shape, nothing, providers, &[], no_record);
        assert_eq!(
            chosen.map(|m| m.id),
            model_with(&shape, nothing, providers, &[], no_record).map(|m| m.id)
        );
        assert!(chosen.is_some_and(|m| !nothing(m)), "reported missing");
    }
    assert_eq!(
        unattended_with(&shape, nothing, &[Provider::Cpu], &[], no_record).map(|m| m.id),
        Some(SUBJECT.id)
    );
}

#[test]
fn a_sky_waits_on_the_prior_then_sam() {
    let have = |ids: &'static [&'static str]| move |m: &Model| ids.contains(&m.id);
    let sky = Shape::Sky { picks: Vec::new() };
    let cpu = [Provider::Cpu];
    let no = |_: &Model| false;
    let pick = |h: &dyn Fn(&Model) -> bool, unavailable: &[&str]| {
        model_with(&sky, h, &cpu, unavailable, no).map(|m| m.id)
    };
    assert_eq!(pick(&have(&[]), &[]), Some(SKY.id));
    assert_eq!(pick(&have(&[SAM.id]), &[]), Some(SKY.id));
    assert_eq!(pick(&have(&[SKY.id]), &[]), Some(SAM.id));
    assert_eq!(pick(&have(&[SKY.id]), &[SAM.id]), Some(SKY.id));
    assert_eq!(pick(&have(&[SKY.id, SAM.id]), &[]), Some(SKY.id));
    assert!(prompted(&sky));
}

/// A Landscape shape wants the sky's prior alone, whatever SAM's
/// state; a group this build does not know wants nothing and is
/// never asked for.
#[test]
fn a_landscape_shape_waits_on_the_prior_alone() {
    let cpu = [Provider::Cpu];
    let no = |_: &Model| false;
    for kind in ["Water", "Foliage", "Mountain", "Building"] {
        let shape = Shape::of_kind(kind);
        for have in [&[][..], &[SKY.id][..], &[SKY.id, SAM.id][..]] {
            let model = model_with(&shape, |m: &Model| have.contains(&m.id), &cpu, &[], no);
            assert_eq!(model.map(|m| m.id), Some(SKY.id), "{kind} with {have:?}");
        }
        assert!(prompted(&shape));
    }
    let later = Shape::Landscape {
        group: greycard_edit::mask::LandscapeGroup::Other("grass".into()),
    };
    assert_eq!(model_with(&later, |_: &Model| true, &cpu, &[], no), None);
    assert!(!prompted(&later));
}

/// An Object is asked for with a box or a click that adds. Clicks that
/// take away have nothing to take from alone.
#[test]
fn an_object_of_right_clicks_alone_asks_for_nothing() {
    use greycard_edit::mask::Pick;
    let object = |adds: &[bool], boxed: bool| {
        let mut shape = Shape::of_kind("Object");
        if let Shape::Object { picks, boxes, .. } = &mut shape {
            picks.extend(adds.iter().map(|&positive| Pick {
                pos: [0.5, 0.5],
                positive,
            }));
            boxes.extend(boxed.then_some([[0.2, 0.2], [0.6, 0.6]]));
        }
        shape
    };
    for (adds, boxed, asks) in [
        (&[][..], false, false),
        (&[false], false, false),
        (&[false, false], false, false),
        (&[false, true], false, true),
        (&[true], false, true),
        (&[false], true, true),
        (&[], true, true),
    ] {
        assert_eq!(prompted(&object(adds, boxed)), asks, "{adds:?} {boxed}");
    }
}

/// A Depth shape waits on, and is offered, the depth model as a
/// learned mask is its own: offered while the store lacks it (none
/// while the sheet is busy, or once declined or failed), asked for
/// once it is there.
#[test]
fn a_depth_shape_waits_on_the_depth_model() {
    use greycard_ai::{DEPTH, Provider};
    let cpu = [Provider::Cpu];
    let shape = Shape::Depth {
        near: 0.2,
        far: 0.9,
        near_feather: 0.1,
        far_feather: 0.0,
    };
    let nothing = |_: &greycard_ai::Model| false;
    let depth = |m: &greycard_ai::Model| m.id == DEPTH.id;
    assert_eq!(
        model_with(&shape, nothing, &cpu, &[], nothing),
        Some(&DEPTH)
    );
    assert_eq!(
        step(&shape, nothing, &cpu, &[], &[], true, nothing),
        Some(Step::Offer(&DEPTH, false))
    );
    assert_eq!(
        step(&shape, nothing, &cpu, &[], &[], false, nothing),
        Some(Step::Wait)
    );
    assert_eq!(
        step(&shape, nothing, &cpu, &[DEPTH.id], &[], true, nothing),
        Some(Step::Wait)
    );
    assert_eq!(
        step(&shape, nothing, &cpu, &[], &[DEPTH.id], true, nothing),
        Some(Step::Wait)
    );
    assert_eq!(
        step(&shape, depth, &cpu, &[], &[], true, nothing),
        Some(Step::Ask(&DEPTH))
    );
}
