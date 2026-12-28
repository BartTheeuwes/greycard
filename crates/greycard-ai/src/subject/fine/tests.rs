use super::*;
use crate::sam::{Answer, Prompt};

const FRAME: (usize, usize) = (1500, 1000);

fn within(r: Rect, x: f32, y: f32) -> bool {
    x >= r.x0 as f32 && x < r.x1 as f32 && y >= r.y0 as f32 && y < r.y1 as f32
}

fn rect([x0, y0, x1, y1]: [usize; 4]) -> Rect {
    Rect { x0, y0, x1, y1 }
}

/// A frame of white things on black, and a model that finds them, or
/// what it is told to say of its second look.
struct Scene {
    things: Vec<Rect>,
    shown: Vec<Option<Rect>>,
    looks: usize,
    blind: bool,
}

impl Scene {
    fn of(things: &[[usize; 4]]) -> Self {
        Self {
            things: things.iter().map(|r| rect(*r)).collect(),
            shown: Vec::new(),
            looks: 0,
            blind: false,
        }
    }

    /// The things over `r` of the frame, `w` by `h`.
    fn over(&self, r: Rect, w: usize, h: usize) -> Vec<f32> {
        (0..w * h)
            .map(|k| {
                let x = r.x0 as f32 + ((k % w) as f32 + 0.5) / w as f32 * r.width() as f32;
                let y = r.y0 as f32 + ((k / w) as f32 + 0.5) / h as f32 * r.height() as f32;
                f32::from(self.things.iter().any(|t| within(*t, x, y)))
            })
            .collect()
    }

    /// The model's first look: what is there, on coarse cells.
    fn first(&self) -> Mask {
        Mask::new(64, 64, self.over(whole_of(FRAME), 64, 64))
    }
}

impl Sight for Scene {
    type Embedding = ();
    fn picture(&mut self, crop: Option<Rect>) -> Rgb8 {
        self.shown.push(crop);
        let r = crop.unwrap_or(whole_of(FRAME));
        let w = r.width().min(750);
        let h = w * r.height() / r.width();
        let on = self.over(r, w, h);
        Rgb8::new(
            w,
            h,
            on.iter().flat_map(|v| [(v * 255.0) as u8; 3]).collect(),
        )
    }
    fn embed(&mut self, _: &Rgb8) -> Result<()> {
        unreachable!("SAM is not asked for a subject")
    }
    fn answers(&mut self, _: &(), _: &[Prompt]) -> Result<Vec<Answer>> {
        unreachable!("SAM is not asked for a subject")
    }
    fn has_matte(&self) -> bool {
        true
    }
    /// White is the subject.
    fn matte(&mut self, p: &Rgb8) -> Result<Option<Mask>> {
        self.looks += 1;
        let white = p
            .data
            .as_chunks::<3>()
            .0
            .iter()
            .map(|c| c[0] as f32 / 255.0);
        Ok((!self.blind).then(|| Mask::new(p.width, p.height, white.collect())))
    }
}

/// How much of the mask is off what is there.
fn off(mask: &Mask, scene: &Scene) -> f32 {
    let there = scene.over(whole_of(FRAME), mask.width, mask.height);
    let off = mask.data.iter().zip(&there).map(|(a, b)| (a - b).abs());
    off.sum::<f32>() / there.iter().sum::<f32>()
}

/// A subject small in the frame is looked at again, close to, once, and its
/// mask is the second look's.
#[test]
fn a_small_subject_is_looked_at_again() {
    let mut scene = Scene::of(&[[600, 400, 807, 611]]);
    let first = scene.first();
    let mask = drawn(&mut scene, &first, FRAME, FRAME).unwrap();
    assert_eq!(scene.looks, 1);
    let whole = scene.over(whole_of(FRAME), 64, 64);
    let coarse = Mask::new(64, 64, whole).resampled(FRAME.0, FRAME.1);
    let (was, now) = (off(&coarse, &scene), off(&mask, &scene));
    assert!(now < 0.3 * was, "{was} {now}");
}

/// Of a subject across most of the frame the first look is enough, and an
/// empty one is not looked for again.
#[test]
fn a_large_subject_and_none_are_not_looked_at_again() {
    for things in [&[[100, 50, 1400, 950]][..], &[]] {
        let mut scene = Scene::of(things);
        let first = scene.first();
        let mask = drawn(&mut scene, &first, FRAME, (300, 200)).unwrap();
        assert_eq!((scene.looks, mask.width, mask.height), (0, 300, 200));
        assert_eq!(scene.shown, [None], "the preview alone");
        assert_eq!(mask.data.iter().any(|v| *v > 0.5), !things.is_empty());
    }
}

/// A second look that cannot be had leaves the first one's mask.
#[test]
fn without_a_second_look_the_first_makes_the_mask() {
    let mut scene = Scene::of(&[[600, 400, 807, 611]]);
    scene.blind = true;
    let first = scene.first();
    let mask = drawn(&mut scene, &first, FRAME, (750, 500)).unwrap();
    assert!(mask.at(350, 250) > 0.99 && mask.at(100, 100) < 0.01);
}

/// A stray far from the rest does not put off the second look, and is in
/// the mask as it was.
#[test]
fn a_stray_is_kept_and_does_not_put_off_the_second_look() {
    let mut scene = Scene::of(&[[600, 400, 807, 611], [40, 40, 80, 80]]);
    let first = scene.first();
    let mask = drawn(&mut scene, &first, FRAME, (750, 500)).unwrap();
    assert_eq!(scene.looks, 1);
    let crop = scene.shown[0].expect("a part of the frame");
    assert!(crop.x0 > 400, "{crop:?}");
    assert!(mask.at(30, 30) > 0.8, "{}", mask.at(30, 30));
}

/// The part looked at again goes over into the rest without a step, and at
/// the frame's own edge goes right up to it.
#[test]
fn the_part_looked_at_again_has_no_seam() {
    let first = Mask::new(8, 8, vec![0.0; 64]);
    let piece = |r| Piece {
        rect: rect(r),
        mask: Mask::new(10, 10, vec![1.0; 100]),
    };
    let mask = laid_in(&first, piece([300, 0, 900, 1000]), FRAME, FRAME);
    let row: Vec<f32> = (0..FRAME.0).map(|x| mask.at(x, 500)).collect();
    let step = row.windows(2).map(|v| (v[1] - v[0]).abs());
    let most = step.fold(0.0f32, f32::max);
    assert!(most < 0.2, "{most}");
    assert!(row[600] > 0.99 && row[295] < 0.01 && row[905] < 0.01);
    assert!(mask.at(600, 0) > 0.99 && mask.at(600, 999) > 0.99);
}

/// What the first look is sure of stands where the second is in two minds
/// all over; a gap the second draws stays open, and what it says no to is
/// let go.
#[test]
fn a_part_half_let_go_of_stands_and_a_gap_stays_open() {
    let (w, h) = (1024, 600);
    let first = vec![1.0f32; w * h];
    let within = |i: usize, x: [usize; 2], y: [usize; 2]| {
        (x[0]..x[1]).contains(&(i % w)) && (y[0]..y[1]).contains(&(i / w))
    };
    let second = (0..w * h).map(|i| {
        if within(i, [100, 160], [100, 160]) {
            0.3
        } else if within(i, [400, 403], [100, 400]) || within(i, [600, 700], [100, 200]) {
            0.0
        } else if within(i, [399, 404], [100, 400]) {
            0.5
        } else {
            1.0
        }
    });
    let second = Mask::new(w, h, second.collect());
    let made = standing(&first, second.clone());
    for (x, y) in [(130, 130), (101, 130), (158, 158)] {
        assert!(made.at(x, y) > 0.95, "{x} {y}: {}", made.at(x, y));
    }
    assert!(made.at(401, 250) < 0.01, "the gap: {}", made.at(401, 250));
    assert!(made.at(650, 150) < 0.01, "{}", made.at(650, 150));
    let unsure = standing(&vec![0.6; w * h], second.clone());
    assert_eq!(unsure.data, second.data, "a first look that is not sure");
}
