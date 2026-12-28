use super::super::tests::{Scene, boxed, point};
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
    (scene.part, scene.on_the_part) = (doubt, 1.0);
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
    let area = mask.area();
    let filled = hole(&mask, &holed, adds(182.0, 128.0), area).expect("filled");
    let made = Made(vec![holed.clone(), filled]);
    for x in 140..220 {
        assert!(made.at(x as f32 + 0.5, 130.5) > 0.95, "a seam at {x}");
    }
    assert_eq!(made.at(20.5, 130.5), 0.0);
    let by_the_edge = adds(152.0, 128.0);
    assert!(hole(&mask, &holed, by_the_edge, area).is_none());
    assert!(
        hole(&mask, &whole, by_the_edge, area).is_some(),
        "SAM had it"
    );
    assert!(
        hole(&mask, &holed, adds(20.0, 20.0), area).is_none(),
        "outside"
    );

    let slit = |x: usize, y: usize| (210..240).contains(&x) && (125..135).contains(&y);
    let second = |x: usize, y: usize| (240..300).contains(&x) && (100..160).contains(&y);
    let two = solid(|x, y| body(x, y) && !hole_at(x, y) && !slit(x, y) && !second(x, y));
    let mask = Made(vec![two.clone()]);
    let filled = hole(&mask, &two, adds(180.0, 130.0), area).expect("filled");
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
