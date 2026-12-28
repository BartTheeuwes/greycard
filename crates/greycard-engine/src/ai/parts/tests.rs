use super::*;

/// The People model's view is the camera's own orientation: a crop
/// of the turned picture at `turn_rect`'s rectangle, turned back, is
/// that crop of the unturned picture; a point maps as its pixel
/// does; four quarter turns are none.
#[test]
fn the_unturned_view_maps_back_and_forth() {
    let (w, h) = (7usize, 4usize);
    let pic: Vec<u8> = (0..w * h * 3).map(|i| (i * 7 % 251) as u8).collect();
    let crop = |data: &[u8], w: usize, r: sam3::Rect| -> Vec<u8> {
        (r.y0..r.y1)
            .flat_map(|y| (r.x0..r.x1).flat_map(move |x| (0..3).map(move |c| (y, x, c))))
            .map(|(y, x, c)| data[(y * w + x) * 3 + c])
            .collect()
    };
    let r = sam3::Rect {
        x0: 1,
        y0: 1,
        x1: 4,
        y1: 3,
    };
    for turn in 0..4u8 {
        let (turned, tw, th) = rotate(&pic, w, h, 3, turn);
        let t = turn_rect(turn, (w, h), r);
        let (back, bw, bh) = rotate(
            &crop(&turned, tw, t),
            t.x1 - t.x0,
            t.y1 - t.y0,
            3,
            (4 - turn) % 4,
        );
        assert_eq!((bw, bh), (3, 2), "turn {turn}");
        assert_eq!(back, crop(&pic, w, r), "turn {turn}");
        // A pixel's center lands where its rotation puts it.
        let (x, y) = (5usize, 1usize);
        let f = turn_frac(
            turn,
            [(x as f32 + 0.5) / w as f32, (y as f32 + 0.5) / h as f32],
        );
        let (px, py) = ((f[0] * tw as f32) as usize, (f[1] * th as f32) as usize);
        assert_eq!(
            turned[(py * tw + px) * 3..][..3],
            pic[(y * w + x) * 3..][..3],
            "turn {turn}"
        );
        let (round, _, _) = rotate(&turned, tw, th, 3, (4 - turn) % 4);
        assert_eq!(round, pic);
    }
}

/// On the picture a person was picked on, the face at `at`: the
/// nearest within a face's width, and nobody farther.
#[test]
fn the_face_at_a_place_is_the_nearest_within_its_width() {
    let people = [
        candidate([0.2, 0.1, 0.3, 0.2], None),
        candidate([0.32, 0.1, 0.42, 0.2], None),
    ];
    assert_eq!(at_face(&people, [0.26, 0.16]), Some(0));
    assert_eq!(at_face(&people, [0.36, 0.14]), Some(1));
    assert_eq!(at_face(&people, [0.6, 0.6]), None);
}

/// A person found on a picture's unturned view, `aspect` its height
/// over its width: the face's box, and a colors signature from each
/// band's lightness, head, upper and lower (none: not shown, as for
/// a face no body went with).
fn found_person(face: [f32; 4], bands: [Option<f32>; 3], aspect: f32) -> sam3::Person {
    let band = |l: Option<f32>| {
        l.map_or(sam3::Band::default(), |l| sam3::Band {
            mean: [l, 5.0, -5.0],
            std: [8.0, 3.0, 3.0],
            fill: 0.5,
        })
    };
    sam3::Person {
        face,
        score: 0.9,
        body: None,
        signature: sam3::Signature::colors(bands.map(band), 0.12).unwrap(),
        at: [
            (face[0] + face[2]) / 2.0,
            (face[1] + face[3]) / 2.0 * aspect,
        ],
    }
}

/// The one person of a portrait, kept by the part made there as the
/// panel keeps her (`Candidate::person`), is settled as a person
/// picked on a group is: on her own picture she is the face where
/// hers was, however many faces are found there now and whichever
/// way it is turned; on her other frame, found by her colors; on a
/// stranger's portrait, nobody; on a group with her, asked, with her
/// as the guess only when she is clearly the nearest. A face no body
/// went with is settled on her own picture alone and asked about
/// everywhere else.
#[test]
fn a_portraits_one_person_is_settled_as_a_pick_is() {
    let a = 0.75;
    let hash = Some("portrait".to_string());
    let on = |found: &[sam3::Person], turn: u8, aspect: f32| -> Vec<Candidate> {
        found
            .iter()
            .map(|q| Candidate::of(q, turn, aspect, &hash))
            .collect()
    };
    let face = [0.4, 0.2, 0.52, 0.36];
    let her = found_person(face, [Some(60.0), Some(40.0), Some(30.0)], a);
    let kept = Candidate::of(&her, 0, a, &hash).person();
    assert_eq!(kept.picture, hash);
    let settled = |kept: &greycard_edit::mask::Person, found: &[sam3::Person], own: bool| {
        settle(kept, found, &on(found, 0, a), own, 0, (a, a))
    };
    // Someone found beside her later, as alike as a stranger in a
    // group can be: the colors alone would ask.
    let twin = found_person(
        [0.1, 0.2, 0.22, 0.36],
        [Some(60.0), Some(41.0), Some(30.0)],
        a,
    );

    // Her own picture: her, alone or with the face found beside her,
    // and with no hash to know it by, by her same render.
    assert!(matches!(
        settled(&kept, std::slice::from_ref(&her), true),
        Choice::Person(0, _)
    ));
    let two = [twin.clone(), her.clone()];
    assert!(matches!(settled(&kept, &two, true), Choice::Person(1, _)));
    assert!(matches!(settled(&kept, &two, false), Choice::Person(1, _)));
    // Turned a quarter, the shape turned with it: still her.
    let t = greycard_edit::mask::Turned::new(1, 1.0 / a);
    let mut turned = kept.clone();
    turned.at = t.pos(kept.at);
    assert!(matches!(
        settle(&turned, &two, &on(&two, 1, 1.0 / a), true, 1, (1.0 / a, a)),
        Choice::Person(1, _)
    ));

    // Her other frame: found by her colors.
    let later = found_person(
        [0.3, 0.1, 0.4, 0.24],
        [Some(61.0), Some(42.0), Some(31.0)],
        a,
    );
    assert!(matches!(
        settled(&kept, std::slice::from_ref(&later), false),
        Choice::Person(0, _)
    ));
    // A stranger's portrait: nobody, never the stranger.
    let stranger = found_person(face, [Some(70.0), Some(80.0), Some(75.0)], a);
    assert_eq!(
        settled(&kept, std::slice::from_ref(&stranger), false),
        Choice::Nobody
    );
    // Her own picture after its base changed (a white balance or a
    // profile moves the render her signature is read from past
    // BOUND): the face where hers was is asked about, the guess,
    // never nobody.
    assert_eq!(
        settled(&kept, std::slice::from_ref(&stranger), true),
        Choice::Ask { guess: Some(0) }
    );
    assert_eq!(
        settled(&kept, &[twin.clone(), stranger.clone()], true),
        Choice::Ask { guess: Some(1) }
    );
    // The stranger picked there, the part made for her once asked
    // about (`decided`): hers on that picture from then on.
    let picked = Candidate::of(&stranger, 0, a, &hash).person();
    assert!(matches!(
        settled(&picked, std::slice::from_ref(&stranger), true),
        Choice::Person(0, _)
    ));
    // A group with her: asked, her the guess when clearly nearest.
    let other = found_person(
        [0.7, 0.2, 0.8, 0.34],
        [Some(50.0), Some(10.0), Some(90.0)],
        a,
    );
    let group = [stranger.clone(), later.clone(), other];
    assert_eq!(
        settled(&kept, &group, false),
        Choice::Ask { guess: Some(1) }
    );
    let alike = found_person(
        [0.7, 0.2, 0.8, 0.34],
        [Some(60.0), Some(43.0), Some(32.0)],
        a,
    );
    assert_eq!(
        settled(&kept, &[later.clone(), alike], false),
        Choice::Ask { guess: None }
    );

    // A face no body went with: hers on her own picture, by her
    // same render, beside another face too; asked about elsewhere,
    // where her head alone tells no one apart.
    let head = found_person(face, [Some(60.0), None, None], a);
    let kept = Candidate::of(&head, 0, a, &hash).person();
    assert!(matches!(
        settled(&kept, std::slice::from_ref(&head), true),
        Choice::Person(0, _)
    ));
    assert!(matches!(
        settled(&kept, &[twin, head.clone()], true),
        Choice::Person(1, _)
    ));
    assert_eq!(
        settled(&kept, std::slice::from_ref(&later), false),
        Choice::Ask { guess: None }
    );
    assert_eq!(
        settled(&kept, std::slice::from_ref(&stranger), false),
        Choice::Ask { guess: None }
    );
}

/// A person found on the unturned view, shown on the picture turned
/// a quarter clockwise: the face box and the place where the turn
/// puts them, the body turned with them.
#[test]
fn a_person_on_the_view_is_shown_where_the_turn_puts_them() {
    let body = greycard_ai::Mask::new(
        2,
        2,
        vec![1.0, 0.0, 0.0, 0.0], // the top left cell
    );
    let found = sam3::Person {
        face: [0.1, 0.2, 0.3, 0.4],
        score: 0.9,
        body: Some(body),
        signature: sam3::Signature::new(sam3::SignatureKind::Colors1, vec![0.0; 22]).unwrap(),
        at: [0.2, 0.3],
    };
    let aspect = 0.5;
    let c = Candidate::of(&found, 1, aspect, &Some("ab".into()));
    // (x, y) -> (1 - y, x): the box from (0.6, 0.1) to (0.8, 0.3).
    for (got, want) in c.face.iter().zip([0.6, 0.1 * aspect, 0.8, 0.3 * aspect]) {
        assert!((got - want).abs() < 1e-6, "{:?}", c.face);
    }
    assert!((c.at[0] - 0.7).abs() < 1e-6 && (c.at[1] - 0.2 * aspect).abs() < 1e-6);
    assert_eq!(c.body.as_ref().unwrap().data, [0.0, 1.0, 0.0, 0.0]);
    assert_eq!(c.person().picture.as_deref(), Some("ab"));
}

fn candidate(face: [f32; 4], body: Option<[f32; 4]>) -> Candidate {
    let body = body.map(|b| {
        let n = 32;
        Arc::new(greycard_ai::Mask::new(
            n,
            n,
            (0..n * n)
                .map(|i| {
                    let (u, v) = (
                        (i % n) as f32 / n as f32 + 0.5 / n as f32,
                        (i / n) as f32 / n as f32 + 0.5 / n as f32,
                    );
                    let inside = u >= b[0] && u < b[2] && v >= b[1] && v < b[3];
                    if inside { 0.95 } else { 0.0 }
                })
                .collect(),
        ))
    });
    Candidate {
        face,
        at: [(face[0] + face[2]) / 2.0, (face[1] + face[3]) / 2.0],
        signature: greycard_edit::mask::Signature {
            kind: "colors-1".into(),
            values: vec![0.0; 22],
        },
        body,
        picture: None,
    }
}

/// A click picks the face under it, else the body (the smaller of
/// two that hold it, so a child held up is the child), else no one.
/// The bodies are in the picture's fractions, the click in the
/// masks' units.
#[test]
fn a_click_picks_the_face_then_the_body_under_it() {
    let aspect = 0.5;
    let people = [
        // An adult, tall, holding the child's body in theirs.
        candidate([0.2, 0.05, 0.3, 0.1], Some([0.1, 0.0, 0.5, 1.0])),
        candidate([0.3, 0.2, 0.36, 0.24], Some([0.25, 0.4, 0.45, 0.7])),
        // A face no body went with.
        candidate([0.8, 0.1, 0.9, 0.2], None),
    ];
    assert_eq!(picked(&people, (0.25, 0.07), aspect), Some(0));
    assert_eq!(picked(&people, (0.33, 0.22), aspect), Some(1));
    assert_eq!(picked(&people, (0.85, 0.15), aspect), Some(2));
    // On the child's body, inside the adult's: the child.
    assert_eq!(picked(&people, (0.35, 0.55 * aspect), aspect), Some(1));
    // On the adult's alone.
    assert_eq!(picked(&people, (0.15, 0.9 * aspect), aspect), Some(0));
    // Under the bodiless face, and off the picture: no one.
    assert_eq!(picked(&people, (0.85, 0.4), aspect), None);
    assert_eq!(picked(&people, (1.5, 0.1), aspect), None);
}

/// A raster made on the base unturned is not served for the base
/// turned, from memory or from disk, though the shape's JSON is the
/// same and a half turn keeps the raster's height; the unturned
/// slot is the one it always had.
#[test]
fn a_turned_base_is_not_served_the_unturned_raster() {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(format!(
        "../../target/test-scratch/greycard-ai-turn-cache-{}-{:?}",
        std::process::id(),
        std::thread::current().id()
    ));
    crate::testing::remove_dir_retry(&dir);
    let mut ai = Ai::new();
    ai.set_store_by_test(Store::at(dir.join("models")));
    ai.file = Some(PathBuf::from("square.CR3"));
    ai.print = Print::test(1);
    let shape = Shape::Subject { fine: false };
    let model = Some(&greycard_ai::SUBJECT);
    let flat = ai.cached_path(&shape, model, 0).expect("a path");
    assert_eq!(ai.cached_path(&shape, model, 4), Some(flat.clone()));
    for turn in 1..4 {
        assert_ne!(ai.cached_path(&shape, model, turn), Some(flat.clone()));
    }
    write_raster(&flat, RASTER_WIDTH, &vec![9u8; RASTER_WIDTH * RASTER_WIDTH]);
    let ask = |ai: &mut Ai, turn: u8| {
        ai.raster(
            Base::stamped(1),
            &WorkingImage::new(4, 4),
            &Edit::default(),
            greycard_render::finish::Source::SCENE,
            turn,
            (3, 0),
            &shape,
            model,
        )
    };
    assert!(ask(&mut ai, 0).is_ok(), "unturned: the disk's");
    // Now in memory too, for the unturned base only: turned, the
    // model is wanted, and there is none in this store.
    assert!(ask(&mut ai, 2).is_err(), "a half turn is not served it");
    assert!(ask(&mut ai, 0).is_ok());
    crate::testing::remove_dir_retry(&dir);
}

/// A Part's raster on disk is keyed by its person as well as its
/// phrase: one person's mask is never served for another's.
#[test]
fn a_parts_cache_slot_is_its_persons() {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(format!(
        "../../target/test-scratch/greycard-ai-part-cache-{}-{:?}",
        std::process::id(),
        std::thread::current().id()
    ));
    let mut ai = Ai::new();
    ai.set_store_by_test(Store::at(dir.join("models")));
    ai.file = Some(PathBuf::from("DSCF0835.RAF"));
    ai.print = Print::test(1);
    let person = |x: f32| {
        Some(greycard_edit::mask::Person {
            signature: greycard_edit::mask::Signature {
                kind: "colors-1".into(),
                values: vec![1.0; 22],
            },
            at: [x, 0.3],
            picture: None,
        })
    };
    let part = |person| Shape::Part {
        phrase: "lips".into(),
        route: greycard_edit::mask::Route::Mouth,
        person,
    };
    let everyone = ai.cached_path(&part(None), None, 0).expect("a path");
    let her = ai.cached_path(&part(person(0.3)), None, 0).expect("a path");
    let him = ai.cached_path(&part(person(0.7)), None, 0).expect("a path");
    assert_ne!(everyone, her);
    assert_ne!(her, him);
    assert_eq!(
        ai.cached_path(&part(person(0.3)), None, 0),
        Some(her.clone())
    );
    // The whole person: a slot of its own for each person too.
    let whole = |person| Shape::Part {
        phrase: "person".into(),
        route: greycard_edit::mask::Route::Whole,
        person,
    };
    let whole_her = ai
        .cached_path(&whole(person(0.3)), None, 0)
        .expect("a path");
    let whole_him = ai
        .cached_path(&whole(person(0.7)), None, 0)
        .expect("a path");
    assert!(whole_her != whole_him && whole_her != her);
    assert_eq!(
        model_for(&whole(None), None, &[]).map(|m| m.id),
        Some(SAM3.id)
    );
    assert_eq!(
        model_for(&part(None), None, &[]).map(|m| m.id),
        Some(SAM3.id)
    );
    assert!(prompted(&part(None)));
}

/// A choice as `Ai::part` takes it: the person not found asks, with
/// no guess and its own words, on a portrait and on a group alike;
/// on a picture of no one it is nobody, as before.
#[test]
fn a_person_not_found_asks_unless_no_one_is_there() {
    let one = |n: usize| -> Vec<Candidate> {
        (0..n)
            .map(|i| {
                let x = 0.2 + 0.4 * i as f32;
                Candidate::of(
                    &found_person(
                        [x, 0.1, x + 0.1, 0.25],
                        [Some(50.0), Some(20.0), Some(40.0)],
                        1.0,
                    ),
                    0,
                    1.0,
                    &None,
                )
            })
            .collect()
    };
    for n in [1, 3] {
        match decided(Choice::Nobody, one(n)) {
            Err(Unresolved::Ask(ask)) => {
                assert_eq!(ask.people.len(), n);
                assert_eq!(ask.guess, None);
                assert_eq!(ask.why, Asking::SomeoneElse);
                assert!(
                    ask.words()
                        .starts_with("this mask was made for someone else")
                );
                let words = ask.words();
                assert_eq!(part_note(&Unresolved::Ask(ask), None), words);
            }
            other => panic!("{n} people: {other:?}"),
        }
    }
    assert!(matches!(
        decided(Choice::Nobody, Vec::new()),
        Err(Unresolved::Nobody)
    ));
    match decided(Choice::Ask { guess: Some(1) }, one(3)) {
        Err(Unresolved::Ask(ask)) => {
            assert_eq!((ask.guess, ask.why), (Some(1), Asking::Unsure));
            assert_eq!(ask.words(), "which person? click one, or All people");
        }
        other => panic!("{other:?}"),
    }
    assert!(matches!(decided(Choice::Person(2, 0.1), one(3)), Ok(2)));
}

/// A person picked on one frame of a group, looked for on another
/// frame of it: found where the match's guess and the place she was
/// picked at agree; not where they part, nor where her colors leave
/// no guess; on a portrait of her, found where she stood, and never
/// by her colors alone, since she was picked out of a group; on a
/// stranger's, not. A frame turned or shaped otherwise has no place
/// to compare. Picked on a portrait of her, her colors decide alone
/// wherever she stands.
#[test]
fn a_person_picked_on_one_frame_is_found_on_another_by_colors_and_place() {
    let a = 0.75;
    let on = |found: &[sam3::Person]| -> Vec<Candidate> {
        found
            .iter()
            .map(|q| Candidate::of(q, 0, a, &Some("another".into())))
            .collect()
    };
    let left = [0.1, 0.2, 0.22, 0.36];
    let right = [0.6, 0.2, 0.72, 0.36];
    let hers = [Some(60.0), Some(40.0), Some(30.0)];
    let picked = Picked {
        person: Candidate::of(
            &found_person(left, hers, a),
            0,
            a,
            &Some("picked on".into()),
        )
        .person(),
        group: true,
        turn: 0,
        aspect: a,
    };
    let find = |found: &[sam3::Person]| same_person(&picked, found, &on(found), 0, (a, a));
    let her_later = |face| found_person(face, [Some(61.0), Some(41.0), Some(31.0)], a);
    let stranger = |face| found_person(face, [Some(50.0), Some(10.0), Some(90.0)], a);
    let twin = |face| found_person(face, [Some(59.0), Some(39.0), Some(29.0)], a);
    // Where she was, and the nearest by far: her.
    assert_eq!(find(&[her_later(left), stranger(right)]), Some(0));
    assert_eq!(find(&[stranger(right), her_later(left)]), Some(1));
    // The two moved places: the guess is her, the place someone
    // else's, so no one.
    assert_eq!(find(&[stranger(left), her_later(right)]), None);
    // Someone as alike as a stranger in a group can be beside her:
    // no guess, so no one, whatever stands at her place.
    assert_eq!(find(&[her_later(left), twin(right)]), None);
    // Alone on a frame: her where she stood, not elsewhere, since a
    // groupmate alone is as near in colors as she is.
    assert_eq!(find(&[her_later(left)]), Some(0));
    assert_eq!(find(&[her_later(right)]), None);
    // A stranger's portrait, at her very place: no one.
    assert_eq!(find(&[stranger(left)]), None);
    assert_eq!(find(&[]), None);
    // Turned another way, or of another shape: no place to compare.
    let turned = |found: &[sam3::Person]| same_person(&picked, found, &on(found), 2, (a, a));
    assert_eq!(turned(&[her_later(left), stranger(right)]), None);
    let wider = |found: &[sam3::Person]| same_person(&picked, found, &on(found), 0, (0.5, a));
    assert_eq!(wider(&[her_later(left), stranger(right)]), None);
    // Picked on a portrait of her: her colors decide alone, wherever
    // she stands and however the frame is turned.
    let portrait = Picked {
        group: false,
        ..picked.clone()
    };
    let alone =
        |found: &[sam3::Person], turn: u8| same_person(&portrait, found, &on(found), turn, (a, a));
    assert_eq!(alone(&[her_later(right)], 0), Some(0));
    assert_eq!(alone(&[her_later(right)], 2), Some(0));
    assert_eq!(alone(&[stranger(left)], 0), None);
    // The rule itself: a decision stands, from a group only at the
    // place; a guess only at the place.
    assert_eq!(taken(Choice::Person(2, 0.1), None, false), Some(2));
    assert_eq!(taken(Choice::Person(2, 0.1), None, true), None);
    assert_eq!(taken(Choice::Person(2, 0.1), Some(2), true), Some(2));
    assert_eq!(
        taken(Choice::Ask { guess: Some(1) }, Some(1), true),
        Some(1)
    );
    assert_eq!(taken(Choice::Ask { guess: Some(1) }, Some(0), true), None);
    assert_eq!(taken(Choice::Ask { guess: None }, Some(0), true), None);
    assert_eq!(taken(Choice::Nobody, Some(0), false), None);
}

/// An export of a part not settled writes it empty and says why:
/// one asked about needs a person picked; one whose person is not
/// found, whoever else is there, has its person not in the picture.
#[test]
fn an_export_says_a_part_made_for_someone_else_has_no_one_there() {
    let ask = |why| {
        Unresolved::Ask(Ask {
            why,
            ..Default::default()
        })
    };
    assert_eq!(ask(Asking::Unsure).left_out(), PART_ASKS);
    assert_eq!(ask(Asking::SomeoneElse).left_out(), PART_NOBODY);
    assert_eq!(Unresolved::Nobody.left_out(), PART_NOBODY);
    let items: Vec<String> = [ask(Asking::SomeoneElse), Unresolved::Nobody]
        .iter()
        .map(|u| {
            format!(
                "Lips 1's Lips shape: {}; its mask written empty",
                u.left_out()
            )
        })
        .collect();
    assert_eq!(parts_left_out(&items), (0, 2));
}

#[test]
fn an_export_says_which_frames_went_with_a_parts_mask_empty() {
    let items = vec![
        format!("Lips 1's Lips shape: {PART_ASKS}; its mask written empty"),
        "the look Kodak: not in the look directory; written without it".to_string(),
        format!("Top 2's Top shape: {PART_NOBODY}; its mask written empty"),
    ];
    assert_eq!(parts_left_out(&items), (1, 1));
    assert_eq!(parts_words(false, (0, 0)), "");
    assert_eq!(
        parts_words(false, (1, 0)),
        ", a People mask needs a person picked"
    );
    assert_eq!(
        parts_words(true, (1, 2)),
        ", 1 frame: a People mask needs a person picked, \
         2 frames: a People mask's person isn't in this picture"
    );
}
