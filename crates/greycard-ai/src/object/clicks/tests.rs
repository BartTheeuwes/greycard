use super::super::tests::{Said, Scene, boxed, point};
use super::*;

const OBJECT: [f32; 4] = [3000.0, 2000.0, 3300.0, 2200.0];

/// The mask of `prompts` at each of `places`, in the frame's pixels.
fn asked<const N: usize>(
    scene: &mut Scene,
    views: &mut Views<Option<Rect>>,
    prompts: &[Prompt],
    places: [[f32; 2]; N],
) -> [f32; N] {
    let made = Made(scene.find(views, prompts).pieces);
    places.map(|[x, y]| made.at(x, y))
}

/// A click in the box and beside the mask adds the part it is on, where
/// the model asked of the box and the click together leaves it out; and
/// nothing else changes.
#[test]
fn a_click_that_adds_adds_what_it_is_on() {
    let mut scene = Scene::of(OBJECT);
    let round = boxed([2990.0, 1990.0, 3350.0, 2210.0]);
    scene.part = [3310.0, 2040.0, 3340.0, 2100.0];
    let places = [[3325.0, 2070.0], [3150.0, 2100.0], [3325.0, 2150.0]];
    let views = &mut Views::default();
    let before = asked(&mut scene, views, &[round], places);
    assert!(before[0] < 0.05 && before[1] > 0.95, "{before:?}");
    let add = point(3325.0, 2070.0, true);
    let [part, object, beside] = asked(&mut scene, views, &[round, add], places);
    assert!(part > 0.9, "{part}");
    assert!(object > 0.95 && beside < 0.05, "{object} {beside}");
}

/// Clicks alone on two things are both of them, though the model has one
/// answer to the two.
#[test]
fn clicks_on_two_things_are_the_two() {
    let mut scene = Scene::of(OBJECT);
    scene.part = [1000.0, 1000.0, 1200.0, 1100.0];
    let clicks = [point(3100.0, 2100.0, true), point(1100.0, 1050.0, true)];
    let places = [[3150.0, 2100.0], [1050.0, 1050.0], [2000.0, 1500.0]];
    let [one, other, between] = asked(&mut scene, &mut Views::default(), &clicks, places);
    assert!(one > 0.95 && other > 0.5, "{one} {other}");
    assert!(between < 0.05, "{between}");
}

/// Clicks alone on two things are both of them where the second is as large
/// as the first or larger: it is begun as a first click begins one, all of
/// it, and the first is as it was. A mask saved with the two clicks, made
/// with nothing kept, is the same one. In a box round both, which says how
/// much is meant, a larger thing is no change to it.
#[test]
fn a_click_on_a_larger_thing_begins_its_own() {
    for (what, part) in [
        ("0.9 times", [1000.0, 1000.0, 1300.0, 1180.0]),
        ("eight times", [1000.0, 1000.0, 1800.0, 1600.0]),
        ("fifty times", [500.0, 500.0, 2500.0, 2000.0]),
    ] {
        let mut scene = Scene::of(OBJECT);
        scene.part = part;
        let (wide, tall) = (part[2] - part[0], part[3] - part[1]);
        let middle = [part[0] + 0.5 * wide, part[1] + 0.5 * tall];
        let clicks = [
            point(3100.0, 2100.0, true),
            point(middle[0], middle[1], true),
        ];
        let places = [
            [3150.0, 2100.0],
            middle,
            [part[0] + 0.2 * wide, part[1] + 0.2 * tall],
            [part[2] - 0.2 * wide, part[3] - 0.2 * tall],
            [part[2] + 100.0, middle[1]],
        ];
        let views = &mut Views::default();
        let one = asked(&mut scene, views, &clicks[..1], places);
        assert!(one[0] > 0.95 && one[1] < 0.05, "{what}: {one:?}");
        let two = scene.find(views, &clicks);
        assert_eq!(two.report.unheeded, 0, "{what}");
        assert_eq!(two.report.crops.len(), 2, "{what}");
        let made = Made(two.pieces.clone());
        let [first, rest @ .., beside] = places.map(|[x, y]| made.at(x, y));
        assert!(first > 0.95 && beside < 0.05, "{what}: {first} {beside}");
        assert!(rest.iter().all(|v| *v > 0.95), "{what}: {rest:?}");
        let saved = scene.find(&mut Views::default(), &clicks);
        let drawn = |f: &Found| sam3::draw(&f.pieces, (6000, 4000), (1500, 1000));
        assert_eq!(drawn(&two), drawn(&saved), "{what}");
        assert_eq!(two.report.crops, saved.report.crops, "{what}");

        let round = boxed([400.0, 400.0, 5900.0, 3000.0]);
        let in_box = [round, clicks[1]];
        let found = scene.find(&mut Views::default(), &in_box);
        assert_eq!(found.report.unheeded, 1, "{what}");
        assert!(Made(found.pieces).at(middle[0], middle[1]) < 0.05, "{what}");
    }
}

/// The same beside a large thing, where the view about the click is less of
/// that than a mend may be: what the view cuts off is not taken for the
/// thing, nor a fold of it the model hardly rates. With nothing beside the
/// mask the fold goes.
#[test]
fn a_view_about_the_click_is_not_the_larger_thing() {
    let (raw, large) = ((6000, 4000), (8192, 5464));
    for (frame, first, second, click) in [
        (
            raw,
            [300.0, 300.0, 2300.0, 1800.0],
            [3000.0, 1000.0, 5500.0, 3500.0],
            [4250.0, 2250.0],
        ),
        (
            large,
            [2000.0, 500.0, 4000.0, 2000.0],
            [2000.0, 2100.0, 4200.0, 5000.0],
            [3100.0, 3500.0],
        ),
        // Found in a crop, and the second thing cut off there too.
        (
            large,
            [3000.0, 2000.0, 3800.0, 2800.0],
            [2800.0, 3100.0, 4200.0, 5000.0],
            [3400.0, 3200.0],
        ),
    ] {
        let middle = [0.5 * (first[0] + first[2]), 0.5 * (first[1] + first[3])];
        let clicks = [
            point(middle[0], middle[1], true),
            point(click[0], click[1], true),
        ];
        let corners = [
            [second[0] + 250.0, second[1] + 250.0],
            [second[2] - 250.0, second[3] - 250.0],
            [second[2] + 250.0, click[1]],
        ];
        let [x, y] = click;
        for fold in [[0.0; 4], [x - 80.0, y - 60.0, x + 80.0, y + 60.0]] {
            let mut scene = Scene::of(first);
            (scene.frame, scene.part, scene.fold) = (frame, second, fold);
            let views = &mut Views::default();
            let [on, to, beside] = asked(&mut scene, views, &clicks, corners);
            assert!(
                on.min(to) > 0.95 && beside < 0.05,
                "{second:?} {fold:?}: {on} {to} {beside}"
            );
        }
    }

    // Beside a smaller one, where it is more than a mend, and the coat is
    // rated well only where it fills the view.
    let mut scene = Scene::of([300.0, 300.0, 1300.0, 1300.0]);
    scene.said = |view, [x, _], prompts| match (view, prompts) {
        _ if x < 1300.0 && prompts == 1 => Vec::new(),
        (_, 2) => vec![([300.0, 300.0, 1300.0, 1300.0], 0.9)],
        (Some(_), _) => vec![([3000.0, 1000.0, 5500.0, 3500.0], 0.8)],
        _ => vec![([3000.0, 1000.0, 5500.0, 3500.0], 0.5)],
    };
    let clicks = [point(800.0, 800.0, true), point(4250.0, 2250.0, true)];
    let places = [[3250.0, 1250.0], [5250.0, 3250.0], [5750.0, 2250.0]];
    let [on, to, beside] = asked(&mut scene, &mut Views::default(), &clicks, places);
    assert!(on.min(to) > 0.95 && beside < 0.05, "{on} {to} {beside}");

    let mut scene = Scene::of([300.0, 300.0, 2300.0, 1800.0]);
    scene.fold = [4170.0, 2190.0, 4330.0, 2310.0];
    let clicks = [point(1300.0, 1050.0, true), point(4250.0, 2250.0, true)];
    let places = [[4250.0, 2250.0], [4000.0, 2250.0]];
    let [on, beside] = asked(&mut scene, &mut Views::default(), &clicks, places);
    assert!(on > 0.95 && beside < 0.05, "{on} {beside}");
}

/// A click on a missing piece SAM knows for one brings in nothing of what is
/// about it: a wire longer than the view, before the sky; a strap, before
/// the coat; the other shoe, rated low with the first one asked for too; and
/// a string it is not sure of, before a ceiling it is surer is nothing.
#[test]
fn a_missing_piece_is_not_what_is_behind_it() {
    const WIRE: [f32; 4] = [2400.0, 1493.0, 6000.0, 1521.0];
    const STRAP: [f32; 4] = [1900.0, 300.0, 1990.0, 3300.0];
    const SHOE: [f32; 4] = [1600.0, 3000.0, 2000.0, 3200.0];
    const STRING: [f32; 4] = [2880.0, 0.0, 2910.0, 990.0];
    let pylon: Said = |view, [x, _], prompts| match (view, prompts) {
        _ if x < 2400.0 => Vec::new(),
        (Some(_), 1) => vec![(WIRE, 0.85)],
        _ => vec![([2450.0, 0.0, 6000.0, 3000.0], 0.95)],
    };
    let bag: Said = |view, [x, _], prompts| match (view, prompts) {
        _ if x < 1850.0 => Vec::new(),
        (Some(_), 1) => vec![(STRAP, 0.9)],
        _ => vec![(STRAP, 0.8), ([1850.0, 200.0, 3800.0, 3400.0], 0.9)],
    };
    let shoes: Said = |view, [x, _], prompts| match (view, prompts) {
        (_, 2) => vec![([1000.0, 3000.0, 2000.0, 3200.0], 0.55)],
        _ if x < 1500.0 => Vec::new(),
        (Some(_), _) => vec![(SHOE, 0.95)],
        _ => vec![(SHOE, 0.95), ([1600.0, 1800.0, 2000.0, 3200.0], 0.6)],
    };
    let lantern: Said = |view, [_, y], prompts| match (view, prompts) {
        (_, 2) => vec![(STRING, 0.35)],
        _ if y > 1000.0 => Vec::new(),
        (Some(_), _) => vec![(STRING, 0.2)],
        _ => vec![([0.0, 0.0, 6000.0, 990.0], 0.01)],
    };
    // The same of a small thing, where the piece is more than a mend.
    let mast: Said = |view, [x, _], prompts| match (view, prompts) {
        _ if x < 2400.0 => Vec::new(),
        (Some(_), 1) => vec![([2400.0, 1470.0, 6000.0, 1530.0], 0.85)],
        _ => vec![([2450.0, 0.0, 6000.0, 3000.0], 0.95)],
    };
    for (what, first, said, click, behind) in [
        (
            "a cable of a small mast",
            [2000.0, 1300.0, 2390.0, 1700.0],
            mast,
            [4000.0, 1500.0],
            [4000.0, 1000.0],
        ),
        (
            "a strap of a small bag",
            [1400.0, 2800.0, 1800.0, 3100.0],
            bag,
            [1945.0, 1500.0],
            [2800.0, 1500.0],
        ),
        (
            "a string",
            [2000.0, 1000.0, 3800.0, 2800.0],
            lantern,
            [2895.0, 400.0],
            [4000.0, 400.0],
        ),
        (
            "a wire",
            [2000.0, 1000.0, 2400.0, 3500.0],
            pylon,
            [4000.0, 1507.0],
            [4000.0, 1000.0],
        ),
        (
            "a strap",
            [1000.0, 2500.0, 1800.0, 3300.0],
            bag,
            [1945.0, 1500.0],
            [2800.0, 1500.0],
        ),
        (
            "a shoe",
            [1000.0, 3000.0, 1400.0, 3200.0],
            shoes,
            [1800.0, 3100.0],
            [1800.0, 2300.0],
        ),
    ] {
        let mut scene = Scene::of(first);
        scene.said = said;
        let middle = [0.5 * (first[0] + first[2]), 0.5 * (first[1] + first[3])];
        let clicks = [
            point(middle[0], middle[1], true),
            point(click[0], click[1], true),
        ];
        let views = &mut Views::default();
        let [first, piece, behind] = asked(&mut scene, views, &clicks, [middle, click, behind]);
        assert!(first > 0.95 && behind < 0.05, "{what}: {first} {behind}");
        assert!(piece > 0.5, "{what}: {piece}");
    }
}

/// The trousers after the shirt are the trousers, though the model rates
/// the person as high; a shirt after its button is the shirt, though the
/// button is in it. And nothing is begun over what was taken away.
#[test]
fn the_larger_thing_is_the_one_beside_the_mask() {
    let (shirt, trousers) = (OBJECT, [2990.0, 2210.0, 3310.0, 2600.0]);
    let mut scene = Scene::of(shirt);
    scene.part = trousers;
    scene.all = Some(([2900.0, 1700.0, 3400.0, 2700.0], 0.9));
    let clicks = [point(3150.0, 2100.0, true), point(3150.0, 2400.0, true)];
    let (legs, face) = ([3150.0, 2500.0], [3150.0, 1800.0]);
    // The first click alone would have the person: it is the shirt here.
    let all = scene.all.take();
    let views = &mut Views::default();
    scene.find(views, &clicks[..1]);
    scene.all = all;
    let [on, off] = asked(&mut scene, views, &clicks, [legs, face]);
    assert!(on > 0.95 && off < 0.05, "{on} {off}");

    let button = [3140.0, 2090.0, 3160.0, 2110.0];
    let mut scene = Scene::of(button);
    scene.part = shirt;
    // On the button the model finds it, and beside it the shirt, whole.
    let clicks = [point(3150.0, 2100.0, true), point(3250.0, 2150.0, true)];
    let views = &mut Views::default();
    scene.part = [0.0; 4];
    scene.find(views, &clicks[..1]);
    scene.part = shirt;
    // And something of no worth, in the frame's last corner as well.
    scene.all = Some(([1000.0, 1000.0, 6000.0, 4000.0], 0.1));
    let places = [[3150.0, 2100.0], [3030.0, 2030.0], [3350.0, 2100.0]];
    let [on, corner, beside] = asked(&mut scene, views, &clicks, places);
    assert!(
        on.min(corner) > 0.95 && beside < 0.05,
        "{on} {corner} {beside}"
    );

    let mut scene = Scene::of(shirt);
    scene.part = [1000.0, 1000.0, 1800.0, 1600.0];
    let clicks = [
        point(3100.0, 2100.0, true),
        point(1200.0, 1200.0, false),
        point(1400.0, 1300.0, true),
    ];
    let places = [[3150.0, 2100.0], [1200.0, 1200.0]];
    let [on, away] = asked(&mut scene, &mut Views::default(), &clicks, places);
    assert!(on > 0.95 && away < 0.05, "{on} {away}");
}

/// A click whose smallest answer is a patch too large to be a mend is on
/// the thing beside the mask, where the model has that too; where all it
/// has is the mask and the click in one, the patch goes.
#[test]
fn a_thing_beside_the_mask_goes_before_a_patch_of_it() {
    let clicks = [point(3150.0, 2100.0, true), point(3150.0, 2400.0, true)];
    let (hem, face) = ([3010.0, 2580.0], [3150.0, 1800.0]);
    for (all, whole) in [
        ([2990.0, 2210.0, 3310.0, 2600.0], true),
        ([2900.0, 1700.0, 3400.0, 2700.0], false),
    ] {
        let mut scene = Scene::of(OBJECT);
        scene.part = [3080.0, 2340.0, 3220.0, 2460.0];
        let views = &mut Views::default();
        scene.find(views, &clicks[..1]);
        scene.all = Some((all, 0.9));
        let places = [[3150.0, 2100.0], [3150.0, 2400.0], hem, face];
        let [shirt, patch, hem, face] = asked(&mut scene, views, &clicks, places);
        assert!(
            shirt.min(patch) > 0.95 && face < 0.05,
            "{shirt} {patch} {face}"
        );
        assert_eq!(hem > 0.95, whole, "{hem}");
    }
}

/// A click after a larger thing was begun is on either of the two: what
/// Subject's edge cut out of the second comes back as it does in the first,
/// and what it put on goes. While the second's edge is drawn, the first is
/// shown with it; and what is shown before the last click is not the whole.
#[test]
fn a_thing_begun_second_is_put_right_like_the_first() {
    let mut scene = Scene::of(OBJECT);
    let second = [1000.0, 1000.0, 1500.0, 1400.0];
    scene.part = second;
    let cut = [1200.0, 1150.0, 1220.0, 1300.0];
    let on_it = [1400.0, 990.0, 1408.0, 1000.0];
    let first_cut = [3060.0, 2060.0, 3072.0, 2140.0];
    // And a place in each SAM doubts: sure of all that was cut, it would
    // keep it.
    let doubted = [
        [1300.0, 1150.0, 1320.0, 1300.0],
        [3140.0, 2060.0, 3152.0, 2140.0],
    ];
    scene.doubted = doubted.to_vec();
    let seen = [cut, on_it, first_cut, doubted[0], doubted[1]];
    scene.turned = [&[second], &seen[..]].concat();
    scene.matte = Some([&[OBJECT, second], &seen[..]].concat());
    let middle = |r: [f32; 4]| [(r[0] + r[2]) / 2.0, (r[1] + r[3]) / 2.0];
    let places = [cut, on_it, first_cut].map(middle);
    let add = |r| {
        let [x, y] = middle(r);
        point(x, y, true)
    };
    let mut prompts = vec![point(3100.0, 2100.0, true), point(1400.0, 1200.0, true)];
    let views = &mut Views::default();
    let two = asked(&mut scene, views, &prompts, places);
    assert!(two[0].max(two[2]) < 0.1 && two[1] > 0.8, "{two:?}");
    let shown: Vec<_> = scene.so_far.iter().map(|s| (s.0.len(), s.1)).collect();
    assert_eq!(shown, [(1, false), (2, true)]);
    prompts.push(add(cut));
    let back = asked(&mut scene, views, &prompts, places);
    assert!(back[0] > 0.9 && back[2] < 0.1, "{back:?}");
    let [x, y] = middle(on_it);
    prompts.push(point(x, y, false));
    prompts.push(add(first_cut));
    let all = asked(&mut scene, views, &prompts, places);
    assert!(all[0].min(all[2]) > 0.9 && all[1] < 0.5, "{all:?}");
}

/// What a click finds missing, a smaller thing or a piece, has the finer
/// edge the first has, and SAM's is shown with the first while it is drawn.
/// A click has back the one notch of it that is under it. Where it left out
/// the very place that was clicked, the piece keeps SAM's.
#[test]
fn what_a_click_finds_missing_has_the_finer_edge() {
    let mut scene = Scene::of(OBJECT);
    let second = [1000.0, 1000.0, 1200.0, 1100.0];
    scene.part = second;
    let (cut, other) = (
        [1060.0, 1000.0, 1068.0, 1050.0],
        [1120.0, 1000.0, 1128.0, 1050.0],
    );
    // SAM would keep all that was cut were it sure of all of it.
    let doubt = [1090.0, 1050.0, 1098.0, 1100.0];
    scene.doubted = vec![doubt];
    scene.turned = vec![second, cut, other, doubt];
    let middle = |r: [f32; 4]| [(r[0] + r[2]) / 2.0, (r[1] + r[3]) / 2.0];
    let places = [[1160.0, 1050.0], middle(cut), middle(other)];
    let on = |[x, y]: [f32; 2]| point(x, y, true);
    let mut prompts = vec![point(3100.0, 2100.0, true), on(places[0])];
    let sams = asked(&mut scene, &mut Views::default(), &prompts, places);
    assert!(sams.iter().all(|v| *v > 0.9), "{sams:?}");

    scene.matte = Some(vec![OBJECT, second, cut, other, doubt]);
    let views = &mut Views::default();
    let fine = asked(&mut scene, views, &prompts, places);
    assert!(fine[0] > 0.9 && fine[1].max(fine[2]) < 0.1, "{fine:?}");
    let shown: Vec<_> = scene.so_far.iter().map(|s| (s.0.len(), s.1)).collect();
    assert_eq!(shown, [(1, false), (2, true)]);
    prompts.push(on(places[1]));
    let back = asked(&mut scene, views, &prompts, places);
    assert!(back[0].min(back[1]) > 0.9 && back[2] < 0.1, "{back:?}");

    let prompts = [prompts[0], on(places[1])];
    let kept = asked(&mut scene, &mut Views::default(), &prompts, places);
    assert!(kept.iter().all(|v| *v > 0.9), "{kept:?}");
}

/// A click that takes away takes all of what a later click put in, a piece
/// or a thing of its own, with finer edges as without: the petal its edge
/// cut off and what it put about it too, and nothing of the thing beside
/// it. Clicked again, it is back.
#[test]
fn what_a_click_put_in_another_takes_off() {
    let said: Said = |_, [x, y], _| {
        let on = within([3420.0, 2000.0, 3570.0, 2100.0], x, y);
        let sure = ([3420.0, 2000.0, 3570.0, 2100.0], 0.9);
        if on { vec![sure] } else { Vec::new() }
    };
    let second = [3420.0, 2000.0, 3570.0, 2100.0];
    let gap = [3530.0, 2000.0, 3538.0, 2100.0];
    let rim = [3570.0, 2040.0, 3576.0, 2060.0];
    let middle = |r: [f32; 4]| [(r[0] + r[2]) / 2.0, (r[1] + r[3]) / 2.0];
    let petal = [3555.0, 2050.0];
    let places = [[3480.0, 2050.0], petal, middle(rim), [3290.0, 2050.0]];
    let prompts = [
        point(3100.0, 2100.0, true),
        point(3475.0, 2050.0, true),
        point(3480.0, 2055.0, false),
        point(3475.0, 2050.0, true),
    ];
    for (fine, its_own) in [(false, false), (false, true), (true, false), (true, true)] {
        let what = format!("fine {fine}, its own {its_own}");
        let mut scene = Scene::of(OBJECT);
        scene.part = second;
        if !its_own {
            scene.said = said;
        }
        // SAM would keep all that was cut were it sure of all of it.
        let doubt = [3440.0, 2010.0, 3448.0, 2090.0];
        scene.doubted = vec![doubt];
        scene.turned = vec![second, gap, rim, doubt];
        scene.matte = fine.then(|| vec![OBJECT, second, gap, rim, doubt]);
        let views = &mut Views::default();
        let mut at = |n| asked(&mut scene, views, &prompts[..n], places);
        let two = at(2);
        assert!(two[0].min(two[1]).min(two[3]) > 0.9, "{what}: {two:?}");
        let off = at(3);
        assert!(off[..3].iter().all(|v| *v < 0.1), "{what}: {off:?}");
        assert!(off[3] > 0.9, "{what}: {off:?}");
        let again = at(4);
        assert!(again[0].min(again[1]) > 0.9, "{what}: {again:?}");
    }
}

/// Of two things later clicks put in that overlap, a bag and the leg it is
/// on, a click that takes away takes the bag, as SAM has it, and nothing of
/// the leg about it. Where the bag goes on past the leg, no outline of it
/// stays, nor what its finer edge put about it there.
#[test]
fn of_two_that_overlap_the_smaller_goes_by_its_own_outline() {
    const BAG: [f32; 4] = [3500.0, 2060.0, 3640.0, 2140.0];
    const RIM: [f32; 4] = [3640.0, 2090.0, 3646.0, 2110.0];
    const LEG: [f32; 4] = [3420.0, 2000.0, 3580.0, 2200.0];
    let said: Said = |_, [x, y], _| match (within(BAG, x, y), within(LEG, x, y)) {
        (true, _) => vec![(BAG, 0.9)],
        (_, true) => vec![(LEG, 0.9)],
        _ => Vec::new(),
    };
    let places = [
        [3540.0, 2120.0],
        [3620.0, 2120.0],
        [3638.0, 2070.0],
        [3643.0, 2100.0],
        [3492.0, 2100.0],
        [3540.0, 2052.0],
    ];
    let prompts = [
        point(3100.0, 2100.0, true),
        point(3550.0, 2100.0, true),
        point(3500.0, 2020.0, true),
        point(3555.0, 2105.0, false),
    ];
    for fine in [false, true] {
        let mut scene = Scene::of(OBJECT);
        scene.said = said;
        scene.turned = vec![BAG, RIM];
        scene.matte = fine.then(|| vec![OBJECT, BAG, RIM]);
        let views = &mut Views::default();
        let on = asked(&mut scene, views, &prompts[..3], places);
        let there = [0, 1, 4, 5].iter().all(|&i| on[i] > 0.6);
        assert!(there, "fine {fine}: {on:?}");
        let off = asked(&mut scene, views, &prompts, places);
        assert!(off[..4].iter().all(|v| *v < 0.2), "fine {fine}: {off:?}");
        assert!(off[4].min(off[5]) > 0.6, "fine {fine}: {off:?}");
    }
}

/// What a click put in and another took off comes back for a click there at
/// any size it could be taken off at.
#[test]
fn what_could_be_taken_off_can_be_put_back() {
    for wide in [60.0, 100.0, 120.0] {
        let mut scene = Scene::of(OBJECT);
        scene.part = [3420.0, 2000.0, 3420.0 + wide, 2200.0];
        let places = [[3440.0, 2100.0], [3425.0 + wide / 2.0, 2180.0]];
        let prompts = [
            point(3100.0, 2100.0, true),
            point(3440.0, 2100.0, true),
            point(3445.0, 2105.0, false),
            point(3440.0, 2100.0, true),
        ];
        let views = &mut Views::default();
        let mut at = |n| asked(&mut scene, views, &prompts[..n], places);
        let (two, off, again) = (at(2), at(3), at(4));
        assert!(two[0].min(two[1]) > 0.9, "{wide}: {two:?}");
        assert!(off[0].max(off[1]) < 0.1, "{wide}: {off:?}");
        assert!(again[0].min(again[1]) > 0.9, "{wide}: {again:?}");
    }
}

/// Where Subject's model fails on the way, the mask that has a finer edge
/// on the first thing and not on the second is kept neither for the plain
/// one nor for the finer one.
#[test]
fn a_mask_half_with_finer_edges_is_not_kept() {
    let mut scene = Scene::of(OBJECT);
    let second = [1000.0, 1000.0, 1200.0, 1100.0];
    scene.part = second;
    let cuts = [
        [3060.0, 2060.0, 3072.0, 2140.0],
        [1060.0, 1000.0, 1068.0, 1050.0],
    ];
    // SAM would keep all that was cut were it sure of all of it.
    let doubted = [
        [3140.0, 2060.0, 3152.0, 2140.0],
        [1090.0, 1050.0, 1098.0, 1100.0],
    ];
    scene.doubted = doubted.to_vec();
    scene.turned = [&[second], &cuts[..], &doubted].concat();
    scene.matte = Some([&[OBJECT, second], &cuts[..], &doubted].concat());
    let clicks = [point(3100.0, 2100.0, true), point(1160.0, 1050.0, true)];
    let places = cuts.map(|r| [(r[0] + r[2]) / 2.0, (r[1] + r[3]) / 2.0]);
    let views = &mut Views::default();
    asked(&mut scene, views, &clicks[..1], places);
    scene.mattes_left = 1;
    let half = asked(&mut scene, views, &clicks, places);
    assert!(half[0] < 0.1 && half[1] > 0.9, "{half:?}");
    assert_eq!(scene.mattes_left, 0);
    let plain = asked(&mut scene, views, &clicks, places);
    assert!(plain[0].min(plain[1]) > 0.9, "{plain:?}");
    scene.mattes_left = usize::MAX;
    let fine = asked(&mut scene, views, &clicks, places);
    assert!(fine[0].max(fine[1]) < 0.1, "{fine:?}");
}

/// Where a box found nothing, a click in it finds its thing as a first
/// click does: there is no mask to change, nor a size to hold a change to.
#[test]
fn a_click_after_a_box_that_found_nothing_begins_the_object() {
    let round = boxed([2900.0, 1900.0, 3400.0, 2300.0]);
    let click = point(3150.0, 2100.0, true);
    let places = [[3150.0, 2100.0], [3020.0, 2020.0], [2950.0, 1950.0]];
    let mut scene = Scene::of(OBJECT);
    let views = &mut Views::default();
    scene.object = [0.0; 4];
    let before = asked(&mut scene, views, &[round], places);
    assert!(before.iter().all(|v| *v < 0.05), "{before:?}");
    scene.object = OBJECT;
    let [on, corner, beside] = asked(&mut scene, views, &[round, click], places);
    assert!(on > 0.95 && corner > 0.95, "{on} {corner}");
    assert!(beside < 0.05, "{beside}");
}

/// Where the model leaves a click that takes away in the mask, the small
/// part under it is found and taken off, in the box and for clicks alone;
/// one with nothing under it but the object itself takes nothing.
#[test]
fn a_click_that_takes_away_takes_the_part_under_it() {
    let mut scene = Scene::of(OBJECT);
    scene.part = [3250.0, 2070.0, 3300.0, 2120.0];
    let (add, cut) = (point(3060.0, 2100.0, true), point(3275.0, 2095.0, false));
    let places = [[3225.0, 2095.0], [3268.0, 2090.0], [3275.0, 2095.0]];
    for first in [boxed(OBJECT), add] {
        let made = asked(&mut scene, &mut Views::default(), &[first, cut], places);
        assert!(made[0] > 0.95 && made[1].max(made[2]) < 0.05, "{made:?}");
    }
    // By itself it was asked for with the clicks that add turned about,
    // so it is no part of what they are on.
    let alone = |a: &(Option<Rect>, Vec<Prompt>)| {
        let [
            Prompt::Point { positive, .. },
            Prompt::Point {
                positive: other, ..
            },
        ] = a.1[..]
        else {
            return false;
        };
        positive && !other
    };
    assert!(scene.asked.iter().any(alone));

    // Nor is a ghost of it left, where the model has it by half.
    scene.on_the_part = -0.5;
    let views = &mut Views::default();
    let ghost = asked(&mut scene, views, &[boxed(OBJECT)], places)[2];
    assert!((0.1..0.5).contains(&ghost), "{ghost}");
    let left = asked(&mut scene, views, &[boxed(OBJECT), cut], places)[2];
    assert!(left < 0.15, "{left} of the mask at the click");
    scene.on_the_part = 6.0;

    let whole = point(3100.0, 2100.0, false);
    let made = asked(
        &mut scene,
        &mut Views::default(),
        &[boxed(OBJECT), whole],
        places,
    );
    assert!(made.iter().all(|v| *v > 0.95), "{made:?}");
}

/// A large part goes where the model takes it out of the object when told
/// of the click, and not on its word for the click alone.
#[test]
fn a_large_part_is_taken_away_on_the_answer_to_all() {
    let mut scene = Scene::of(OBJECT);
    scene.part = [3200.0, 2000.0, 3300.0, 2200.0];
    let cut = point(3250.0, 2100.0, false);
    let places = [[3150.0, 2100.0], [3250.0, 2100.0]];
    let views = &mut Views::default();
    let stays = asked(&mut scene, views, &[boxed(OBJECT), cut], places);
    assert!(stays[0].min(stays[1]) > 0.95, "{stays:?}");
    let views = &mut Views::default();
    asked(&mut scene, views, &[boxed(OBJECT)], places);
    scene.on_the_part = -6.0;
    let goes = asked(&mut scene, views, &[boxed(OBJECT), cut], places);
    assert!(goes[0] > 0.95 && goes[1] < 0.05, "{goes:?}");
}

/// What Subject's edge cut out of SAM's mask a click gives back, wherever
/// in it the click is, and what it put on a click takes off; what else
/// the edge did stays. The cuts are narrow, since a wide one is SAM's to
/// say, and so is what is put on, or it would be a neighbor. One more is
/// a place SAM doubts: sure of all that was cut, it would keep it.
#[test]
fn a_click_has_the_last_word_on_the_edge() {
    let mut scene = Scene::of(OBJECT);
    let doubt = [3140.0, 2060.0, 3152.0, 2140.0];
    scene.doubted = vec![doubt];
    let (one, other) = (
        [3060.0, 2060.0, 3072.0, 2140.0],
        [3220.0, 2060.0, 3232.0, 2140.0],
    );
    let (ear, tail) = (
        [3100.0, 1992.0, 3105.0, 2000.0],
        [3300.0, 2150.0, 3308.0, 2155.0],
    );
    scene.turned = vec![one, other, doubt, ear, tail];
    let views = &mut Views::default();
    let middle = |r: [f32; 4]| [(r[0] + r[2]) / 2.0, (r[1] + r[3]) / 2.0];
    let places = [one, other, ear, tail].map(middle);
    let sams = asked(&mut scene, views, &[boxed(OBJECT)], places);
    assert!(
        sams[0].min(sams[1]) > 0.9 && sams[2].max(sams[3]) < 0.5,
        "{sams:?}"
    );
    scene.matte = Some(vec![OBJECT, one, other, doubt, ear, tail]);
    let mut prompts = vec![boxed(OBJECT)];
    let edged = asked(&mut scene, views, &prompts, places);
    assert!(
        edged[0].max(edged[1]) < 0.1 && edged[2].min(edged[3]) > 0.8,
        "{edged:?}"
    );
    prompts.push(point(3064.0, 2066.0, true));
    let back = asked(&mut scene, views, &prompts, places);
    assert!(back[0] > 0.9 && back[1] < 0.1, "{back:?}");
    prompts.push(point(3102.0, 1996.0, false));
    let off = asked(&mut scene, views, &prompts, places);
    // Back to what SAM had there.
    assert!(off[2] <= sams[2] && off[3] > 0.8, "{off:?}");
    assert!(off[0] > 0.9 && off[1] < 0.1, "{off:?}");
}

/// A click more has its own runs of the model and not those before it,
/// and makes what it makes all at once.
#[test]
fn a_click_more_starts_from_what_was_made() {
    let mut scene = Scene::of(OBJECT);
    scene.part = [3310.0, 2040.0, 3340.0, 2100.0];
    let all = [
        boxed([2990.0, 1990.0, 3350.0, 2210.0]),
        point(3325.0, 2070.0, true),
        point(3150.0, 2100.0, true),
    ];
    let views = &mut Views::default();
    scene.find(views, &all[..1]);
    scene.asked.clear();
    let two = scene.find(views, &all[..2]);
    let first = |a: &(Option<Rect>, Vec<Prompt>)| a.1.len() == 1 && point_of(&a.1[0]).is_none();
    assert!(!scene.asked.iter().any(first), "the box is not asked again");
    assert!(two.report.decodes > 0);
    let three = scene.find(views, &all);
    assert_eq!(three.report.decodes, 0, "a click on the mask asks nothing");
    let at_once = scene.find(&mut Views::default(), &all);
    let drawn = |f: &Found| sam3::draw(&f.pieces, (6000, 4000), (1500, 1000));
    assert_eq!(drawn(&three), drawn(&at_once));
    assert_eq!(three.report.crops, at_once.report.crops);
}

fn point_of(p: &Prompt) -> Option<([f32; 2], bool)> {
    super::point(p)
}

fn solid(on: impl Fn(usize, usize) -> bool) -> Piece {
    let (w, h) = (400, 300);
    let data = (0..w * h).map(|i| f32::from(on(i % w, i / w)));
    Piece {
        rect: Rect {
            x0: 0,
            y0: 0,
            x1: w,
            y1: h,
        },
        mask: Mask::new(w, h, data.collect()),
    }
}

fn adds(x: f32, y: f32) -> Click {
    Click {
        at: [x, y],
        adds: true,
        firm: 0.5,
    }
}

/// A hole a click is in the middle of is filled, to the mask with no seam;
/// one clicked by its edge is not, unless SAM had it, and nor is one that
/// is open to the outside. Of two that touch, the one clicked.
#[test]
fn a_click_in_a_hole_fills_it() {
    let body = |x: usize, y: usize| (50..350).contains(&x) && (50..250).contains(&y);
    let hole_at = |x: usize, y: usize| (150..210).contains(&x) && (100..160).contains(&y);
    let (whole, holed) = (solid(body), solid(|x, y| body(x, y) && !hole_at(x, y)));
    let mask = Made(vec![holed.clone()]);
    let sams = mask.clone();
    let area = mask.area();
    let filled = hole(&mask, &sams, adds(182.0, 128.0), area).expect("filled");
    let made = Made(vec![holed.clone(), filled]);
    for x in 140..220 {
        assert!(made.at(x as f32 + 0.5, 130.5) > 0.95, "a seam at {x}");
    }
    assert_eq!(made.at(20.5, 130.5), 0.0);
    let by_the_edge = adds(152.0, 128.0);
    assert!(hole(&mask, &sams, by_the_edge, area).is_none());
    assert!(
        hole(&mask, &Made(vec![whole]), by_the_edge, area).is_some(),
        "SAM had it"
    );
    assert!(
        hole(&mask, &sams, adds(20.0, 20.0), area).is_none(),
        "outside"
    );

    let slit = |x: usize, y: usize| (210..240).contains(&x) && (125..135).contains(&y);
    let second = |x: usize, y: usize| (240..300).contains(&x) && (100..160).contains(&y);
    let two = solid(|x, y| body(x, y) && !hole_at(x, y) && !slit(x, y) && !second(x, y));
    let mask = Made(vec![two]);
    let filled = hole(&mask, &mask, adds(180.0, 130.0), area).expect("filled");
    assert!(value(&filled, 155.0, 105.0) > 0.5 && value(&filled, 270.0, 130.0) < 0.05);
}

/// Where the model has nothing, what is of the click's color goes with
/// it, if that ends near it.
#[test]
fn a_spot_of_the_clicks_color_is_taken_and_the_open_sky_is_not() {
    let (w, h) = (400usize, 300usize);
    let spot = |x: usize, y: usize| (300..310).contains(&x) && (100..110).contains(&y);
    let data = (0..w * h).flat_map(|i| [if spot(i % w, i / w) { 200 } else { 60 }; 3]);
    let shown = Rgb8::new(w, h, data.collect());
    let body = solid(|x, y| (50..250).contains(&x) && (50..250).contains(&y));
    let (rect, mask) = (body.rect, Made(vec![body]));
    let area = mask.area();
    let part = alike(&shown, rect, &mask, adds(304.0, 105.0), area).expect("the spot");
    assert!(value(&part, 308.0, 102.0) > 0.9 && value(&part, 320.0, 105.0) < 0.05);
    assert!(alike(&shown, rect, &mask, adds(330.0, 105.0), area).is_none());
}
