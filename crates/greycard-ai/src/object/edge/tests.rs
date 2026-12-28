use super::*;

const SKY: [u8; 3] = [150, 190, 235];
const BARK: [u8; 3] = [90, 62, 40];

/// A picture 600 across and 500 high, off the frame's own corner, of
/// `of` at each pixel with a little noise.
fn picture(of: impl Fn(usize, usize) -> [u8; 3]) -> Rgb8 {
    let mut data = Vec::new();
    for y in 0..H {
        for x in 0..W {
            let n = ((x * 7 + y * 13) % 11) as u8;
            data.extend(of(x, y).map(|v| v.saturating_add(n)));
        }
    }
    Rgb8::new(W, H, data)
}
const W: usize = 600;
const H: usize = 500;
const RECT: Rect = Rect {
    x0: 100,
    y0: 40,
    x1: 100 + W,
    y1: 40 + H,
};

fn mask(of: impl Fn(usize, usize) -> bool) -> Mask {
    let on = |i: usize| f32::from(of(i % W, i / W));
    Mask::new(W, H, (0..W * H).map(on).collect())
}

fn within(x: usize, y: usize, [x0, y0, x1, y1]: [usize; 4]) -> bool {
    (x0..x1).contains(&x) && (y0..y1).contains(&y)
}

/// A mask that is only this sure of what is not `of` in it.
fn doubted(mut mask: Mask, sure: f32, of: impl Fn(usize, usize) -> bool) -> Mask {
    for (i, v) in mask.data.iter_mut().enumerate() {
        if !of(i % W, i / W) {
            *v = v.min(sure);
        }
    }
    mask
}

/// The mask with its edge from `matte`.
fn edged(picture: &Rgb8, start: &Mask, matte: &Mask) -> Mask {
    let start = Piece {
        rect: RECT,
        mask: start.clone(),
    };
    let held = held(&start, RECT, picture, |_| Ok(Some(matte.clone())));
    held.expect("a run").expect("seen").mask
}

/// The share of `at` the mask holds.
fn share(m: &Mask, [x0, y0, x1, y1]: [usize; 4]) -> f32 {
    let mut sum = 0.0;
    for y in y0..y1 {
        for x in x0..x1 {
            sum += m.at(x, y);
        }
    }
    sum / ((x1 - x0) * (y1 - y0)) as f32
}

/// The box a crown fills, and the twigs in it, eight pixels in every
/// twenty, and one that runs out past the crown. One gap is wider than
/// the rest.
const CROWN: [usize; 4] = [150, 120, 450, 380];
const CLEARING: [usize; 4] = [280, 200, 320, 260];
fn twig(x: usize, y: usize) -> bool {
    within(x, y, CROWN) && x % 20 < 8 && !within(x, y, CLEARING)
        || within(x, y, [448, 240, 460, 246])
}

/// The whole of what this is for: a crown found as a filled blob comes
/// out its twigs, the sky between them gone, the wide gap's too, and one
/// that sticks out is taken in.
#[test]
fn the_sky_between_the_branches_goes_and_a_twig_past_the_mask_is_taken_in() {
    let tree = picture(|x, y| if twig(x, y) { BARK } else { SKY });
    let blob = doubted(mask(|x, y| within(x, y, CROWN)), 0.9, twig);
    let out = edged(&tree, &blob, &mask(twig));
    assert!(share(&out, [201, 140, 207, 190]) > 0.95, "a twig");
    assert!(share(&out, [210, 140, 218, 190]) < 0.05, "a gap");
    assert!(share(&out, [290, 210, 318, 250]) < 0.05, "the wide one");
    assert!(share(&out, [452, 241, 459, 245]) > 0.9, "the twig outside");
    assert!(share(&out, [470, 100, 560, 400]) == 0.0, "the sky");
}

/// What tells a pattern from a gap: the same picture and the same matte,
/// and SAM sure of all that was cut, as it is of a giraffe's patches, or
/// of half of it, as it can be of a palm; and a bare tree, which it can be
/// as sure of the whole of, by its twigs.
#[test]
fn what_sam_was_sure_of_is_a_pattern_where_it_was_sure_of_all_that_was_cut() {
    let hide = picture(|x, y| if twig(x, y) { BARK } else { SKY });
    let all = mask(|x, y| within(x, y, CROWN));
    let out = edged(&hide, &all, &mask(twig));
    assert!(share(&out, [210, 140, 218, 190]) > 0.95, "a patch");
    assert!(share(&out, [452, 241, 459, 245]) > 0.9, "the twig outside");
    assert!(share(&out, [470, 100, 560, 400]) == 0.0, "the sky");
    let half = doubted(all, 0.9, |x, y| twig(x, y) || y < 250);
    let out = edged(&hide, &half, &mask(twig));
    assert!(share(&out, [210, 140, 218, 190]) < 0.05, "a gap");
    let fine = |x, y| within(x, y, CROWN) && x % 8 < 3;
    let bare = picture(|x, y| if fine(x, y) { BARK } else { SKY });
    let out = edged(&bare, &mask(|x, y| within(x, y, CROWN)), &mask(fine));
    assert!(share(&out, [205, 140, 207, 190]) < 0.05, "the sky in it");
}

/// A door the matte cuts out of an oven, of the wall's own color, is not
/// a gap: the oven is solid and SAM was sure. Where SAM had its doubts it
/// goes.
#[test]
fn a_wide_place_in_a_solid_thing_is_what_sam_said_it_was() {
    let oven = |x, y| within(x, y, [150, 100, 450, 400]);
    let door = |x, y| within(x, y, [220, 160, 380, 320]);
    let wall = [180, 178, 172];
    let shown = picture(|x, y| {
        if oven(x, y) && !door(x, y) {
            BARK
        } else {
            wall
        }
    });
    let seen = mask(|x, y| oven(x, y) && !door(x, y));
    let out = edged(&shown, &mask(oven), &seen);
    assert!(share(&out, [225, 165, 375, 315]) > 0.95, "sure of it");
    let mut doubted = mask(oven);
    for (i, v) in doubted.data.iter_mut().enumerate() {
        if door(i % W, i / W) {
            *v = 0.6;
        }
    }
    let out = edged(&shown, &doubted, &seen);
    assert!(share(&out, [225, 165, 375, 315]) < 0.05, "in doubt");
}

/// A shirt of one stuff with the arm beside it: the matte holds both,
/// and the shirt keeps its own edge along the arm, and has the matte's
/// against the sky.
#[test]
fn a_part_picked_keeps_its_own_edge_where_the_subject_carries_on() {
    let person = |x, y| within(x, y, [150, 100, 340, 400]);
    let shown = picture(|x, y| match (person(x, y), x < 300) {
        (true, true) => [170, 40, 50],
        (true, false) => [200, 150, 120],
        _ => SKY,
    });
    // The shirt, drawn 5 pixels short of its outer edge.
    let shirt = mask(|x, y| within(x, y, [155, 105, 300, 395]));
    let out = edged(&shown, &shirt, &mask(person));
    assert!(share(&out, [150, 150, 156, 350]) > 0.95, "its outer edge");
    assert!(share(&out, [290, 150, 299, 350]) > 0.98, "to the arm");
    assert!(share(&out, [301, 150, 335, 350]) < 0.02, "not the arm");
}

/// A sled SAM has a ghost of its rider beside: with the matte holding
/// the rider and more, the ghost is the neighbor's and is not made
/// whole; with nothing but the sled and its seat, it is the seat.
#[test]
fn a_ghost_beside_the_mask_is_made_whole_only_where_there_is_nothing_else() {
    let sled = |x, y| within(x, y, [150, 250, 350, 400]);
    let ghost = |x, y| within(x, y, [250, 180, 350, 250]);
    let rider = |x, y| within(x, y, [250, 60, 350, 250]);
    let mut start = mask(sled);
    for (i, v) in start.data.iter_mut().enumerate() {
        if ghost(i % W, i / W) {
            *v = 0.25;
        }
    }
    let place = [270, 200, 330, 230];
    let alone = |x, y| sled(x, y) || ghost(x, y);
    let shown = picture(|x, y| if alone(x, y) { BARK } else { SKY });
    let out = edged(&shown, &start, &mask(alone));
    assert!(share(&out, place) > 0.95, "the seat");
    let both = |x, y| sled(x, y) || rider(x, y);
    let shown = picture(|x, y| if both(x, y) { BARK } else { SKY });
    let out = edged(&shown, &start, &mask(both));
    assert!(share(&out, place) < 0.3, "the rider");
}

/// A strip of a trunk the matte did not see is the color of the rest,
/// and stays; the strip of sky it left out beside it goes.
#[test]
fn what_the_matte_missed_stays_where_it_is_the_subjects_color() {
    let trunk = |x, y| within(x, y, [150, 100, 350, 400]);
    let shown = picture(|x, y| if trunk(x, y) { BARK } else { SKY });
    let start = mask(|x, y| within(x, y, [150, 100, 364, 400]));
    let start = doubted(start, 0.9, trunk);
    let seen = mask(|x, y| trunk(x, y) && !(250..262).contains(&y));
    let out = edged(&shown, &start, &seen);
    assert!(share(&out, [160, 110, 340, 240]) > 0.98, "what it saw");
    assert!(share(&out, [180, 252, 320, 260]) > 0.95, "what it missed");
    assert!(share(&out, [353, 130, 364, 370]) < 0.05, "the sky");
}

/// Where the first look sees little, a second is made with what is off
/// the mask plain grey; where neither sees it the mask is left as it
/// was, and where both see the same little, that is the object.
#[test]
fn a_look_that_misses_the_object_is_made_again_and_not_gone_by() {
    let thing = |x, y| within(x, y, [250, 200, 350, 300]);
    // A second one of its kind stands right beside it.
    let other = |x, y| within(x, y, [370, 200, 420, 300]);
    let shown = picture(|x, y| {
        if thing(x, y) || other(x, y) {
            BARK
        } else {
            SKY
        }
    });
    let start = Piece {
        rect: RECT,
        mask: mask(thing),
    };
    let (nothing, right) = (mask(|_, _| false), mask(thing));
    let part = |to: usize| mask(move |x, y| thing(x, y) && x < to);
    let half = part(290);
    let look = |first: &Mask, second: &Mask| {
        let mut shown_to = Vec::new();
        let held = held(&start, RECT, &shown, |p| {
            shown_to.push(p.clone());
            Ok(Some(
                if shown_to.len() == 1 { first } else { second }.clone(),
            ))
        });
        (held.expect("a run"), shown_to)
    };
    let (held, asked) = look(&right, &nothing);
    assert_eq!((held.is_some(), asked.len()), (true, 1));

    let (held, asked) = look(&nothing, &right);
    assert_eq!((held.is_some(), asked.len()), (true, 2));
    let at = |p: &Rgb8, x: usize, y: usize| -> [u8; 3] {
        let i = (y * W + x) * 3;
        [p.data[i], p.data[i + 1], p.data[i + 2]]
    };
    assert_eq!(asked[0], shown, "the picture as it is");
    for (x, y) in [(20, 20), (390, 250), (300, 320)] {
        let paint = at(&asked[1], x, y);
        let off = paint.iter().zip(SKY).map(|(p, s)| p.abs_diff(s)).max();
        assert!(off <= Some(12), "the sky's color off it, not {paint:?}");
        assert_eq!(paint, at(&asked[1], 20, 20), "one color all round");
    }
    for (x, y) in [(300, 250), (251, 250), (349, 299)] {
        assert_eq!(at(&asked[1], x, y), at(&shown, x, y), "itself on it");
    }

    let (held, asked) = look(&half, &right);
    let mask = held.expect("seen").mask;
    assert_eq!(asked.len(), 2, "half of it is not all over it");
    assert!(share(&mask, [300, 210, 340, 290]) > 0.95, "the second's");

    // Three quarters, near by counted: too little of a first look, and
    // enough of a second.
    let more = part(317);
    let (held, _) = look(&half, &more);
    let held = held.expect("seen").mask;
    assert!(share(&held, [295, 210, 312, 290]) > 0.95, "the second's");
    assert!(look(&nothing, &nothing).0.is_none(), "not seen");
    assert!(look(&half, &half).0.is_some(), "twice the same of it");
    assert!(look(&nothing, &half).0.is_none(), "seen once");
    let none = held_without(&start, &shown);
    assert!(none.is_none(), "no matte to be had");
}

#[test]
fn seen_is_all_over_the_mask_and_not_much_of_it() {
    let thing = |x, y| within(x, y, [250, 200, 350, 300]);
    let shown = picture(|x, y| if thing(x, y) { BARK } else { SKY });
    let start = Piece {
        rect: RECT,
        mask: mask(thing),
    };
    let looks = |matte: Mask| {
        let mut looks = 0;
        let matte = |_: &Rgb8| {
            looks += 1;
            Ok(Some(matte.clone()))
        };
        held(&start, RECT, &shown, matte).expect("a run");
        looks
    };
    assert_eq!(looks(mask(|x, y| thing(x, y) && x % 10 < 2)), 1, "twigs");
    assert_eq!(looks(mask(|x, y| thing(x, y) && x < 335)), 1, "most of it");
    assert_eq!(looks(mask(|x, y| thing(x, y) && x < 300)), 2, "half of it");
    // A dog all round it, and not a pixel of the thing.
    assert_eq!(looks(mask(|x, y| !thing(x, y))), 2, "what is beside it");
}

fn held_without(start: &Piece, shown: &Rgb8) -> Option<Piece> {
    held(start, RECT, shown, |_| Ok(None)).expect("a run")
}

#[test]
fn it_looks_at_the_box_round_the_mask_and_a_tenth_more() {
    let frame = (2000, 1500);
    let piece = |of: fn(usize, usize) -> bool| Piece {
        rect: RECT,
        mask: mask(of),
    };
    let some = piece(|x, y| within(x, y, [200, 100, 480, 200]));
    let r = about(&some, frame).expect("something");
    // 280 across: 28 and a seventieth of it, 4, more on each side.
    assert_eq!((r.x0, r.y0, r.x1, r.y1), (268, 108, 612, 272));
    let corner = piece(|x, y| within(x, y, [0, 0, 600, 500]));
    let r = about(&corner, (650, 520)).expect("something");
    assert_eq!((r.x0, r.y0, r.x1, r.y1), (31, 0, 650, 520));
    assert!(about(&piece(|_, _| false), frame).is_none());
}
