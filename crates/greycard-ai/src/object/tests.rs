use super::*;

/// A frame of 6000 by 4000 with one object on it, and a model that finds
/// what of it is in the picture it is shown: an answer a cell coarse,
/// as SAM's is. It heeds no click that takes away, as SAM may not.
pub(super) struct Scene {
    pub(super) frame: (usize, usize),
    /// The object, in the frame's pixels.
    pub(super) object: [f32; 4],
    /// A part of it, which a click there alone finds.
    pub(super) part: [f32; 4],
    /// The views asked for, and what the decoder was asked on each.
    shown: Vec<Option<Rect>>,
    pub(super) asked: Vec<(Option<Rect>, Vec<Prompt>)>,
    /// What a crop's answer holds instead of the object.
    in_crops: Option<[f32; 4]>,
    /// The answer on the part, where the object is asked for: a click
    /// there that takes away brings it down to this.
    pub(super) on_the_part: f32,
    /// What Subject's model sees, where there is one; and what of the
    /// picture is the other color than SAM's object says.
    pub(super) matte: Option<Vec<[f32; 4]>>,
    pub(super) turned: Vec<[f32; 4]>,
    /// The pieces shown before Subject was asked, and how many it had
    /// been asked for by then.
    so_far: Vec<(Piece, usize)>,
    mattes: usize,
}

impl Scene {
    pub(super) fn of(object: [f32; 4]) -> Self {
        Self {
            frame: (6000, 4000),
            object,
            part: [0.0; 4],
            shown: Vec::new(),
            asked: Vec::new(),
            in_crops: None,
            on_the_part: 6.0,
            matte: None,
            turned: Vec::new(),
            so_far: Vec::new(),
            mattes: 0,
        }
    }

    pub(super) fn find(&mut self, views: &mut Views<Option<Rect>>, prompts: &[Prompt]) -> Found {
        let frame = self.frame;
        find(self, views, 1, prompts, frame, &Tuning::default()).expect("found")
    }
}

impl Sight for Scene {
    type Embedding = Option<Rect>;

    fn picture(&mut self, crop: Option<Rect>) -> Rgb8 {
        self.shown.push(crop);
        // Small, so the tests are quick: the object white on black.
        let r = crop.unwrap_or(whole_of(self.frame));
        let (w, h) = (300, 300 * r.height() / r.width());
        let mut data = Vec::new();
        for y in 0..h {
            for x in 0..w {
                let px = r.x0 as f32 + (x as f32 + 0.5) / w as f32 * r.width() as f32;
                let py = r.y0 as f32 + (y as f32 + 0.5) / h as f32 * r.height() as f32;
                let turned = self.turned.iter().any(|r| within(*r, px, py));
                let white = within(self.object, px, py) != turned;
                data.extend([if white { 255 } else { 0 }; 3]);
            }
        }
        Rgb8::new(w, h, data)
    }

    fn embed(&mut self, _: &Rgb8) -> Result<Self::Embedding> {
        Ok(*self.shown.last().expect("a picture first"))
    }

    fn answers(&mut self, on: &Self::Embedding, prompts: &[Prompt]) -> Result<Vec<Answer>> {
        self.asked.push((*on, prompts.to_vec()));
        let r = on.unwrap_or(whole_of(self.frame));
        let on_part = matches!(prompts[0], Prompt::Point { x, y, positive: true } if {
            let (w, h) = (r.width() as f32, r.height() as f32);
            within(self.part, r.x0 as f32 + x * w, r.y0 as f32 + y * h)
        });
        let object = match (on, self.in_crops) {
            _ if on_part => self.part,
            (Some(_), Some(other)) => other,
            _ => self.object,
        };
        let cell = |k: usize| {
            let x = r.x0 as f32 + ((k % MASK) as f32 + 0.5) / MASK as f32 * r.width() as f32;
            let y = r.y0 as f32 + ((k / MASK) as f32 + 0.5) / MASK as f32 * r.height() as f32;
            match (within(object, x, y), within(self.part, x, y)) {
                (true, true) if !on_part => self.on_the_part,
                (true, _) => 6.0,
                (false, _) => -6.0,
            }
        };
        let logits: Vec<f32> = (0..MASK * MASK).map(cell).collect();
        Ok(vec![Answer { logits, score: 0.9 }])
    }

    fn has_matte(&self) -> bool {
        self.matte.is_some()
    }

    fn so_far(&mut self, piece: &Piece) {
        self.so_far.push((piece.clone(), self.mattes));
    }

    fn matte(&mut self, p: &Rgb8) -> Result<Option<Mask>> {
        self.mattes += 1;
        let r = self.shown.last().expect("a picture first");
        let r = r.unwrap_or(whole_of(self.frame));
        let seen = self.matte.as_ref().expect("asked for one");
        let at = |k: usize| {
            let x = ((k % p.width) as f32 + 0.5) / p.width as f32 * r.width() as f32;
            let y = ((k / p.width) as f32 + 0.5) / p.height as f32 * r.height() as f32;
            let (x, y) = (r.x0 as f32 + x, r.y0 as f32 + y);
            // The first is what it sees, the rest what it misses of it,
            // or sees beside it.
            let on = seen.iter().filter(|r| within(**r, x, y)).count() % 2;
            on as f32
        };
        let data = (0..p.width * p.height).map(at).collect();
        Ok(Some(Mask::new(p.width, p.height, data)))
    }
}

pub(super) fn point(x: f32, y: f32, positive: bool) -> Prompt {
    Prompt::Point { x, y, positive }
}

pub(super) fn boxed([x0, y0, x1, y1]: [f32; 4]) -> Prompt {
    Prompt::Box { x0, y0, x1, y1 }
}

/// The pieces on the raster the editor keeps.
fn raster(found: &Found, frame: (usize, usize)) -> (usize, Vec<f32>) {
    let size = (2048, (2048 * frame.1).div_ceil(frame.0));
    (size.0, sam3::draw(&found.pieces, frame, size))
}

/// The rows the mask covers over half, and how many texels its edge
/// takes to rise, along the row through (`x`, `y`) of the frame.
fn edge(raster: &(usize, Vec<f32>), frame: (usize, usize), y: f32) -> (f32, f32, usize) {
    let (w, data) = raster;
    let texel = frame.0 as f32 / *w as f32;
    let row = &data[(y / texel) as usize * w..][..*w];
    let on: Vec<usize> = (0..*w).filter(|&x| row[x] > 0.5).collect();
    let soft = row.iter().filter(|v| (0.05..0.95).contains(*v)).count();
    let (a, b) = (on[0] as f32, (on[on.len() - 1] + 1) as f32);
    (a * texel, b * texel, soft)
}

#[test]
fn a_crop_is_square_about_its_object_and_inside_the_frame() {
    let t = Tuning::default();
    let frame = (6000, 4000);
    for about in [
        [3000.0, 2000.0, 3400.0, 2300.0],
        [0.0, 0.0, 300.0, 500.0],
        [5900.0, 3900.0, 6000.0, 4000.0],
        // Against the right and the bottom, at sides that are no whole
        // number of pixels before they are rounded.
        [5780.0, 1000.0, 6000.0, 1200.0],
        [5560.0, 1000.0, 6000.0, 1200.0],
        [1000.0, 3780.0, 1200.0, 4000.0],
        [1000.0, 3560.0, 1200.0, 4000.0],
        [100.0, 3000.0, 110.0, 3900.0],
        [2000.0, 1000.0, 2000.0, 1000.0],
    ] {
        let r = crop(about, frame, &t).expect("small enough");
        assert_eq!(r.width(), r.height(), "{about:?}: {r:?}");
        assert!(r.x1 <= frame.0 && r.y1 <= frame.1, "{about:?}: {r:?}");
        let long = (about[2] - about[0]).max(about[3] - about[1]);
        let side = r.width() as f32;
        assert!(side >= t.min_crop.floor(), "{about:?}: {side}");
        assert!(side + 1.0 >= t.crop_scale * long, "{about:?}: {side}");
        assert!(
            side <= (1.2 * t.crop_scale * long).max(t.min_crop) + 1.0,
            "{about:?}: {side}"
        );
        let b = bounds(r);
        assert!(b[0] <= about[0] && b[2] >= about[2], "{about:?}: {r:?}");
        assert!(b[1] <= about[1] && b[3] >= about[3], "{about:?}: {r:?}");
        // Room round it, but where the frame ends.
        let room = 0.1 * side;
        assert!(b[0] == 0.0 || about[0] - b[0] > room, "{about:?}: {r:?}");
        assert!(b[2] == 6000.0 || b[2] - about[2] > room, "{about:?}: {r:?}");
    }
}

#[test]
fn a_crop_of_most_of_the_frame_is_the_frame() {
    let t = Tuning::default();
    // A quarter of the frame across, and most of it.
    assert_eq!(
        crop([1000.0, 1000.0, 2600.0, 2000.0], (6000, 4000), &t),
        None
    );
    assert_eq!(crop([0.0, 0.0, 6000.0, 4000.0], (6000, 4000), &t), None);
    // A frame no larger than the least crop, and an empty one.
    assert_eq!(crop([10.0, 10.0, 40.0, 40.0], (600, 400), &t), None);
    assert_eq!(crop([0.0; 4], (0, 0), &t), None);
    // A wide panorama's object longer than the frame is tall: the
    // square cannot hold it.
    assert_eq!(
        crop([1000.0, 200.0, 3600.0, 600.0], (12000, 2000), &t),
        None
    );
}

/// A box moved or grown by a few pixels, and a mask a click trimmed,
/// ask for the crop there was.
#[test]
fn a_crop_stays_put_under_a_small_change() {
    let t = Tuning::default();
    let at = |d: f32| crop([3010.0, 2010.0, 3310.0 + d, 2210.0], (6000, 4000), &t);
    assert!(at(0.0).is_some());
    for d in [-8.0, -3.0, 3.0, 8.0] {
        assert_eq!(at(d), at(0.0), "{d}");
    }
}

/// From the frame to a crop's fractions and back on the raster: an
/// object lands where it was, to a texel, with an edge as narrow.
#[test]
fn an_object_goes_to_its_crop_and_back_to_its_place() {
    let object = [4100.0, 700.0, 4460.0, 980.0];
    let mut scene = Scene::of(object);
    let grown = [4080.0, 680.0, 4480.0, 1000.0];
    let found = scene.find(&mut Views::default(), &[boxed(grown)]);
    let rect = found.report.crops[0].expect("a crop");
    let (_, prompts) = &scene.asked[0];
    let Prompt::Box { x0, y0, x1, y1 } = prompts[0] else {
        panic!("{prompts:?}")
    };
    let (rx, ry, side) = (rect.x0 as f32, rect.y0 as f32, rect.width() as f32);
    let back = [
        rx + x0 * side,
        ry + y0 * side,
        rx + x1 * side,
        ry + y1 * side,
    ];
    for (a, b) in back.iter().zip(grown) {
        assert!((a - b).abs() < 0.01, "{back:?}");
    }
    let made = raster(&found, scene.frame);
    let (left, right, soft) = edge(&made, scene.frame, 840.0);
    let texel = 6000.0 / 2048.0;
    assert!((left - object[0]).abs() <= 1.5 * texel, "left {left}");
    assert!((right - object[2]).abs() <= 1.5 * texel, "right {right}");
    assert!(soft <= 6, "{soft} texels between out and in");
    // Nothing anywhere else.
    let (w, data) = &made;
    let far = data.iter().enumerate().filter(|(i, v)| {
        let (x, y) = ((i % w) as f32 * texel, (i / w) as f32 * texel);
        **v > 0.02 && !within([4060.0, 660.0, 4500.0, 1020.0], x, y)
    });
    assert_eq!(far.count(), 0);
}

/// Another picture's views and objects are its own.
#[test]
fn nothing_is_kept_from_one_picture_for_another() {
    let object = [3000.0, 2000.0, 3300.0, 2200.0];
    let mut scene = Scene::of(object);
    let mut views = Views::default();
    let first = scene.find(&mut views, &[boxed(object)]);
    assert_eq!((first.report.encodes, first.report.decodes), (1, 1));
    let again = scene.find(&mut views, &[boxed(object)]);
    assert_eq!((again.report.encodes, again.report.decodes), (0, 0));
    assert_eq!(again.report.crops, first.report.crops);
    let (frame, t) = (scene.frame, Tuning::default());
    let other = find(&mut scene, &mut views, 2, &[boxed(object)], frame, &t).unwrap();
    assert_eq!((other.report.encodes, other.report.decodes), (1, 1));
    assert_eq!(views.len(), 1);
}

/// A click finds its object on the frame, then looks closer at it, with
/// what was found as a box beside the click; the edge is the crop's.
#[test]
fn a_click_on_a_small_object_is_looked_at_again_in_a_crop() {
    let object = [3000.0, 2000.0, 3300.0, 2200.0];
    let mut scene = Scene::of(object);
    let mut views = Views::default();
    let click = point(3150.0, 2100.0, true);
    let found = scene.find(&mut views, &[click]);
    assert_eq!((found.report.encodes, found.report.decodes), (2, 2));
    let rect = found.report.crops[0].expect("a crop");
    assert_eq!(scene.asked[0], (None, vec![point(0.525, 0.525, true)]));
    assert_eq!(scene.asked[1].0, Some(rect));
    assert!(matches!(scene.asked[1].1[0], Prompt::Box { .. }));
    let (left, right, soft) = edge(&raster(&found, scene.frame), scene.frame, 2100.0);
    assert!((left - 3000.0).abs() < 5.0 && (right - 3300.0).abs() < 5.0);
    assert!(soft <= 6, "{soft} texels between out and in");
    // One that takes away where nothing is asks nothing.
    let again = scene.find(&mut views, &[click, point(3350.0, 2100.0, false)]);
    assert_eq!((again.report.encodes, again.report.decodes), (0, 0));
}

/// A click in the margin round the picture, first or later, and a box all
/// of it out there are on nothing and change nothing; alone they are an
/// empty mask, and no model is asked. A click a rounding past the edge is
/// on it.
#[test]
fn what_is_off_the_picture_is_let_go() {
    let object = [5700.0, 3800.0, 6000.0, 4000.0];
    let on = point(5850.0, 3900.0, true);
    let plain = |prompts: &[Prompt]| {
        let mut scene = Scene::of(object);
        let found = scene.find(&mut Views::default(), prompts);
        (raster(&found, scene.frame).1, scene.asked.len())
    };
    let made = plain(&[on]);
    let boxed_out = boxed([6100.0, 100.0, 6500.0, 900.0]);
    let out = [
        point(-300.0, 2000.0, true),
        point(6200.0, 3900.0, true),
        point(5850.0, 4300.0, false),
        point(f32::NAN, 100.0, true),
        boxed_out,
    ];
    for out in out {
        assert_eq!(plain(&[on, out]), made, "{out:?} after");
        assert_eq!(plain(&[out, on]), made, "{out:?} before");
        if !matches!(out, Prompt::Point { positive, .. } if !positive) {
            let (mask, asked) = plain(&[out]);
            assert!(
                asked == 0 && mask.iter().all(|&v| v == 0.0),
                "{out:?} alone"
            );
        }
    }
    let edge = plain(&[point(5850.0, 4000.0002, true)]);
    assert_eq!(edge.0, made.0);
}

/// SAM's own edge is handed over to be shown before Subject is asked for
/// a finer one, and is the mask there would be without Subject.
#[test]
fn the_mask_so_far_is_sams_and_comes_before_subject_is_asked() {
    let object = [3000.0, 2000.0, 3300.0, 2200.0];
    let click = [point(3150.0, 2100.0, true)];
    let mut plain = Scene::of(object);
    let sams = plain.find(&mut Views::default(), &click);
    assert!(plain.so_far.is_empty(), "nothing slower to come");
    let mut fine = Scene::of(object);
    fine.matte = Some(vec![object]);
    fine.find(&mut Views::default(), &click);
    let [(piece, asked)] = &fine.so_far[..] else {
        panic!("{} pieces shown", fine.so_far.len());
    };
    assert_eq!(*asked, 0);
    assert!(fine.mattes > 0);
    let size = (512, 342);
    assert_eq!(
        sam3::draw(std::slice::from_ref(piece), fine.frame, size),
        sam3::draw(&sams.pieces, plain.frame, size)
    );
}

/// One that holds more of the frame is not: the frame's answer to it is
/// as good, and the crop is another run of the encoder. A box round it
/// has its crop, the only run there is.
#[test]
fn a_click_on_a_larger_object_is_not_looked_at_again() {
    let object = [3000.0, 2000.0, 3800.0, 2600.0];
    let click = point(3400.0, 2300.0, true);
    let mut scene = Scene::of(object);
    let found = scene.find(&mut Views::default(), &[click]);
    assert_eq!((found.report.encodes, found.report.decodes), (1, 1));
    assert_eq!(found.report.crops, vec![None]);
    let found = scene.find(&mut Views::default(), &[boxed(object)]);
    assert_eq!(found.report.encodes, 1);
    assert!(found.report.crops[0].is_some());
}

/// Where a closer look is no use, the frame's own answer stands: the
/// object is large, nothing was found, or the crop found another thing.
#[test]
fn the_frames_answer_stands_where_a_crop_is_no_use() {
    let click = point(3150.0, 2100.0, true);
    let mut large = Scene::of([1000.0, 500.0, 5000.0, 3500.0]);
    let found = large.find(&mut Views::default(), &[click]);
    assert_eq!(found.report.crops, vec![None]);
    assert_eq!(found.report.decodes, 1);

    let mut nothing = Scene::of([0.0; 4]);
    let found = nothing.find(&mut Views::default(), &[click]);
    assert_eq!(found.report.crops, vec![None]);
    assert!(raster(&found, nothing.frame).1.iter().all(|&v| v < 0.05));

    let object = [3000.0, 2000.0, 3300.0, 2200.0];
    let mut another = Scene::of(object);
    another.in_crops = Some([2900.0, 1900.0, 2990.0, 1990.0]);
    let found = another.find(&mut Views::default(), &[click]);
    assert_eq!((found.report.crops[0], found.report.decodes), (None, 2));
    let (left, right, _) = edge(&raster(&found, another.frame), another.frame, 2100.0);
    assert!((left - 3000.0).abs() < 30.0 && (right - 3300.0).abs() < 30.0);

    // A box with nothing in its crop is an empty mask, not a failure.
    let mut empty = Scene::of([0.0; 4]);
    let found = empty.find(&mut Views::default(), &[boxed(object)]);
    assert!(found.report.crops[0].is_some());
    assert!(raster(&found, empty.frame).1.iter().all(|&v| v < 0.05));
}

/// Two boxes far apart are two crops, each at its own size, joined in
/// one mask; clicks that only take away are no object.
#[test]
fn each_object_has_a_crop_of_its_own() {
    let mut scene = Scene::of([0.0, 0.0, 6000.0, 4000.0]);
    let (a, b) = (
        [500.0, 500.0, 700.0, 700.0],
        [5000.0, 3000.0, 5400.0, 3300.0],
    );
    let found = scene.find(&mut Views::default(), &[boxed(a), boxed(b)]);
    let crops: Vec<Rect> = found.report.crops.iter().map(|c| c.unwrap()).collect();
    assert_eq!(crops.len(), 2);
    assert!(crops[1].width() > crops[0].width(), "{crops:?}");
    let (w, data) = raster(&found, scene.frame);
    let at =
        |x: f32, y: f32| data[(y * 2048.0 / 6000.0) as usize * w + (x * 2048.0 / 6000.0) as usize];
    assert!(at(600.0, 600.0) > 0.95 && at(5200.0, 3150.0) > 0.95);
    assert!(at(3000.0, 2000.0) < 0.01);

    let frame = scene.frame;
    let cut = [point(600.0, 600.0, false)];
    let t = Tuning::default();
    assert!(find(&mut scene, &mut Views::default(), 1, &cut, frame, &t).is_err());
}

/// A click that takes away in a small box's crop is told to the large
/// box beside it too, whose mask, read on the whole frame, may be the
/// one that ran over there.
#[test]
fn a_large_box_hears_every_click_that_takes_away() {
    let mut scene = Scene::of([0.0, 0.0, 6000.0, 4000.0]);
    let (large, small) = (
        [200.0, 200.0, 3200.0, 3600.0],
        [3500.0, 1000.0, 3700.0, 1200.0],
    );
    let cut = point(3400.0, 1100.0, false);
    let found = scene.find(&mut Views::default(), &[boxed(large), boxed(small), cut]);
    assert_eq!(found.report.crops[0], None);
    assert!(found.report.crops[1].is_some());
    let heard = |a: &&(Option<Rect>, Vec<Prompt>)| {
        matches!(
            a.1[..],
            [
                Prompt::Box { .. },
                Prompt::Point {
                    positive: false,
                    ..
                }
            ]
        )
    };
    let on: Vec<Option<Rect>> = scene.asked.iter().filter(heard).map(|a| a.0).collect();
    assert_eq!(on, found.report.crops);
}

#[test]
fn no_more_views_are_kept_than_there_is_room_for() {
    let mut scene = Scene::of([0.0, 0.0, 6000.0, 4000.0]);
    let mut views = Views::default();
    for k in 0..KEPT + 3 {
        let x = 300.0 + 600.0 * k as f32;
        scene.find(&mut views, &[boxed([x, 500.0, x + 100.0, 600.0])]);
        assert!(views.len() <= KEPT);
    }
    assert_eq!(views.len(), KEPT);
}

/// Of the three answers, one that heeds the clicks is taken over one the
/// model rates better; of those that do, the best rated, or the one most
/// like what was found before.
#[test]
fn the_answer_taken_heeds_the_clicks() {
    let answer = |x0: usize, x1: usize, score: f32| Answer {
        logits: (0..MASK * MASK)
            .map(|k| {
                if (x0..x1).contains(&(k % MASK)) {
                    4.0
                } else {
                    -4.0
                }
            })
            .collect(),
        score,
    };
    let three = [
        answer(0, 200, 0.95),
        answer(0, 100, 0.8),
        answer(0, 60, 0.7),
    ];
    let add = point(0.1, 0.5, true);
    let cut = point(0.6, 0.5, false);
    let score = |prompts: &[Prompt], prior: Option<&[f32]>| {
        best(&three, prompts, prior, 0.0).unwrap().score
    };
    assert_eq!(score(&[add], None), 0.95);
    assert_eq!(score(&[add, cut], None), 0.8);
    let before = answer(0, 62, 0.0).logits;
    assert_eq!(score(&[add, cut], Some(&before)), 0.7);
    assert!(best(&[], &[add], None, 0.0).is_none());

    // Rated all but alike, the larger; not one that heeds less.
    let parts = [
        answer(0, 60, 0.95),
        answer(0, 100, 0.9),
        answer(0, 200, 0.7),
    ];
    let taken = |prompts: &[Prompt], near: f32| best(&parts, prompts, None, near).unwrap().score;
    assert_eq!(taken(&[add], 0.0), 0.95);
    assert_eq!(taken(&[add], NEAR), 0.9);
    assert_eq!(taken(&[add], 0.3), 0.7);
    assert_eq!(taken(&[add, cut], 0.3), 0.9);
}

/// Of a part and the whole rated all but alike, a click takes the whole;
/// a box has said how much is meant, and takes the better rated.
#[test]
fn a_click_takes_the_whole_of_a_thing_and_a_box_what_it_is_round() {
    struct PartOrWhole;
    impl Sight for PartOrWhole {
        type Embedding = ();
        fn picture(&mut self, _: Option<Rect>) -> Rgb8 {
            Rgb8::new(30, 20, vec![90; 30 * 20 * 3])
        }
        fn embed(&mut self, _: &Rgb8) -> Result<()> {
            Ok(())
        }
        fn answers(&mut self, _: &(), _: &[Prompt]) -> Result<Vec<Answer>> {
            let to = |x: usize, score| Answer {
                logits: (0..MASK * MASK)
                    .map(|k| if k % MASK < x { 6.0 } else { -6.0 })
                    .collect(),
                score,
            };
            Ok(vec![to(MASK / 4, 0.95), to(MASK / 2, 0.9)])
        }
    }
    let covered = |prompt: Prompt| {
        let (frame, tuning) = ((600, 400), Tuning::default());
        let mut views = Views::default();
        let found = find(&mut PartOrWhole, &mut views, 1, &[prompt], frame, &tuning);
        let (_, data) = raster(&found.expect("found"), frame);
        data.iter().sum::<f32>() / data.len() as f32
    };
    let click = covered(point(60.0, 200.0, true));
    let round = covered(boxed([0.0, 0.0, 150.0, 400.0]));
    assert!((click - 0.5).abs() < 0.02, "{click}");
    assert!((round - 0.25).abs() < 0.02, "{round}");
}

#[test]
fn a_speck_apart_does_not_widen_what_was_found() {
    let mut logits = vec![-5.0f32; MASK * MASK];
    assert_eq!(extent(&logits), None);
    logits[200 * MASK + 250] = 5.0;
    let cell = |v: usize| v as f32 / MASK as f32;
    assert_eq!(
        extent(&logits),
        Some([cell(250), cell(200), cell(251), cell(201)]),
        "alone, it is what was found"
    );
    for y in 10..20 {
        for x in 30..45 {
            logits[y * MASK + x] = 5.0;
        }
    }
    assert_eq!(
        extent(&logits),
        Some([cell(30), cell(10), cell(45), cell(20)])
    );
}
