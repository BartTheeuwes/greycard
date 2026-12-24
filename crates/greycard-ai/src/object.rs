//! The Object mask: clicks and boxes in, a mask over the picture out,
//! made at the size of what was asked for.
//!
//! SAM answers on a square of 256 cells whatever it is shown. Shown the
//! whole frame, an object a tenth of it across gets 25 cells, and its
//! edge, a cell or two wide in the model's answer, is a halo on the
//! picture. So a small object is looked at again in a crop of the
//! picture's own pixels round it ([`crop`]), where it gets a hundred:
//! round its box, or, for clicks alone, round what the model found of
//! it on the whole frame. The answer is then held to the crop's own
//! color edges ([`refine_color`]) and laid back where it was cut from
//! ([`sam3::draw`]).
//!
//! The model and the picture are behind [`Sight`], so the editor can ask
//! the card for room before a run and a test can answer for the model.
//!
//! What a trial would change is in the constants below, together in
//! [`Tuning`].

pub mod compare;

use std::collections::VecDeque;
use std::time::Instant;

use crate::image::{Mask, Rgb8};
use crate::refine::refine_color;
use crate::runtime::{Error, Result};
use crate::sam::{Answer, Embedding, MASK, Prompt, Sam, objects, within};
use crate::sam3::{self, Piece, Rect};

/// A crop's side, in the object's longer side: at least this, and up to
/// a fifth more ([`SIDES_A_DOUBLING`]).
pub const CROP_SCALE: f32 = 2.5;
/// The least a crop is across, in the picture's own pixels.
pub const MIN_CROP: f32 = 512.0;
/// A crop this much of the frame's longer side across, or more, is not
/// worth its run of the encoder: the whole frame is read instead.
pub const MAX_CROP_FRACTION: f32 = 0.75;
/// Nor is one this much of the frame's area.
pub const MAX_CROP_AREA: f32 = 0.5;
/// Crops come in this many sizes a doubling, and their centers on a grid
/// of [`PLACES_A_SIDE`] to their side: so a click that moves what was
/// found by a little finds the crop it had, and its embedding, and the
/// same clicks find the same crop whatever was asked before them.
const SIDES_A_DOUBLING: f32 = 4.0;
const PLACES_A_SIDE: f32 = 8.0;
/// The longer side a crop is refined at, at most: four pixels a cell of
/// the model's answer.
pub const GUIDE_SIDE: usize = 1024;
/// The refinement's radius: the guide's longer side over this, held to
/// [`RADIUS`].
pub const SIDE_A_RADIUS: usize = 256;
/// The least and the most the refinement's radius may be, in the
/// guide's pixels.
pub const RADIUS: (usize, usize) = (2, 6);
/// The refinement's regularizer, in Oklab units squared: a window whose
/// color varies by less than about its square root, 0.03, is flat, as
/// for a mask's own Refine edge (greycard-render's `refine::EPS`).
pub const EPS: f32 = 9e-4;
/// The slope put on the model's logits before their sigmoid: one is the
/// model's own softness, more a harder edge in the same place. At one
/// and a half the edges of four trial photos were a tenth to a quarter
/// narrower, with no steps in them, and a pale roof on a pale sky was
/// whole; at two and a half little more was gained.
pub const SHARPEN: f32 = 1.5;
/// The least the crop's answer must overlap what was found on the whole
/// frame (intersection over union) to stand for it.
pub const AGREE: f32 = 0.4;
/// How near the best rating another answer to clicks alone may be rated
/// for the larger of them to be taken. One click is on a part, on what
/// that is a part of, and on the whole thing, and the model often rates
/// the three all but alike. Set on 40 pictures with a true outline and
/// then tried on 60 others, five clicks each: the mask came a good deal
/// nearer the outline for 11 of the 300 clicks and further for 1 by the
/// smaller model, 14 and 1 by the larger. The outlines are of whole
/// things, so this does not say what it costs someone after a part, who
/// has the box and the clicks that take away.
pub const NEAR: f32 = 0.08;
/// The most of a mask a click that takes away may take with the part of
/// it found under the click ([`part`]).
pub const MOST_TAKEN: f32 = 0.6;
/// The model's answer (its logit) at a click that takes away, for the
/// object to be gone from there: a twentieth of the mask or less. At
/// barely under zero, a chimney clicked away stayed as a ghost.
pub const GONE: f32 = -2.0;
/// The views kept with their embeddings, about 20 MB each: the whole
/// frame and four crops.
pub const KEPT: usize = 5;

/// The numbers above, as one run takes them.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Tuning {
    pub crop_scale: f32,
    pub min_crop: f32,
    pub max_crop_fraction: f32,
    pub max_crop_area: f32,
    pub side_a_radius: usize,
    pub radius: (usize, usize),
    pub eps: f32,
    pub sharpen: f32,
    pub agree: f32,
    pub near: f32,
    pub most_taken: f32,
    pub gone: f32,
}

impl Default for Tuning {
    fn default() -> Self {
        Self {
            crop_scale: CROP_SCALE,
            min_crop: MIN_CROP,
            max_crop_fraction: MAX_CROP_FRACTION,
            max_crop_area: MAX_CROP_AREA,
            side_a_radius: SIDE_A_RADIUS,
            radius: RADIUS,
            eps: EPS,
            sharpen: SHARPEN,
            agree: AGREE,
            near: NEAR,
            most_taken: MOST_TAKEN,
            gone: GONE,
        }
    }
}

/// The picture an object is looked for in, and the model that looks.
pub trait Sight {
    type Embedding;
    /// The picture as shown: the part of it under a rectangle of its own
    /// pixels, at those pixels, or the whole of it at the preview's size.
    fn picture(&mut self, crop: Option<Rect>) -> Rgb8;
    /// The model's encoder on one such picture.
    fn embed(&mut self, picture: &Rgb8) -> Result<Self::Embedding>;
    /// Its decoder's answers to one object's prompts, in fractions of
    /// the picture embedded.
    fn answers(&mut self, on: &Self::Embedding, prompts: &[Prompt]) -> Result<Vec<Answer>>;
}

/// SAM on a picture already made, for a run with no editor round it: a
/// test's, and the `object_compare` example's.
pub struct OnPicture<'a> {
    pub sam: &'a mut Sam,
    pub picture: &'a Rgb8,
}

/// The longer side the whole of a picture is shown at, as the editor's
/// preview is.
pub const PREVIEW: usize = 2048;

impl OnPicture<'_> {
    /// The whole picture as the model sees it.
    pub fn preview(&self) -> Rgb8 {
        reduced(self.picture.clone(), PREVIEW)
    }
}

impl Sight for OnPicture<'_> {
    type Embedding = Embedding;

    fn picture(&mut self, crop: Option<Rect>) -> Rgb8 {
        match crop {
            Some(r) => compare::cut(self.picture, [r.x0, r.y0, r.x1, r.y1]),
            None => self.preview(),
        }
    }

    fn embed(&mut self, picture: &Rgb8) -> Result<Embedding> {
        self.sam.embed_antialiased(picture)
    }

    fn answers(&mut self, on: &Embedding, prompts: &[Prompt]) -> Result<Vec<Answer>> {
        self.sam.answers(on, prompts)
    }
}

/// One view of the picture kept: its embedding, and the picture its
/// answers are refined against.
struct View<E> {
    /// None for the whole frame.
    crop: Option<Rect>,
    embedding: E,
    guide: Rgb8,
}

/// The views of one picture kept, the last used at the back.
pub struct Views<E> {
    key: u64,
    kept: VecDeque<View<E>>,
}

impl<E> Default for Views<E> {
    fn default() -> Self {
        Self {
            key: 0,
            kept: VecDeque::new(),
        }
    }
}

impl<E> Views<E> {
    pub fn clear(&mut self) {
        self.kept.clear();
    }

    /// How many are kept.
    pub fn len(&self) -> usize {
        self.kept.len()
    }

    pub fn is_empty(&self) -> bool {
        self.kept.is_empty()
    }

    /// The view of `crop` on the picture `key` names, made if it is not
    /// kept; what was kept of another picture goes.
    fn of<S: Sight<Embedding = E>>(
        &mut self,
        key: u64,
        crop: Option<Rect>,
        sight: &mut S,
        report: &mut Report,
    ) -> Result<&View<E>> {
        if self.key != key {
            self.clear();
            self.key = key;
        }
        if let Some(i) = self.kept.iter().position(|v| v.crop == crop) {
            let hit = self.kept.remove(i).expect("found");
            self.kept.push_back(hit);
        } else {
            while self.kept.len() >= KEPT {
                self.kept.pop_front();
            }
            let t = Instant::now();
            let picture = sight.picture(crop);
            report.render += t.elapsed().as_secs_f64();
            let t = Instant::now();
            let embedding = sight.embed(&picture)?;
            report.encode += t.elapsed().as_secs_f64();
            report.encodes += 1;
            let guide = match crop {
                Some(_) => reduced(picture, GUIDE_SIDE),
                None => picture,
            };
            self.kept.push_back(View {
                crop,
                embedding,
                guide,
            });
        }
        Ok(self.kept.back().expect("just pushed"))
    }
}

/// What a run did and what it took, in seconds.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Report {
    /// The crop each object was made in, none for the whole frame.
    pub crops: Vec<Option<Rect>>,
    /// The encoder's runs: none where every view was kept.
    pub encodes: usize,
    pub decodes: usize,
    pub render: f64,
    pub encode: f64,
    pub decode: f64,
    pub refine: f64,
}

/// An object mask's pieces, one an object, for [`sam3::draw`] to lay in
/// one raster.
pub struct Found {
    pub pieces: Vec<Piece>,
    pub report: Report,
    /// The last object's view and the model's answer on it before it was
    /// refined, for looking at.
    pub seen: Option<(Rgb8, Mask)>,
}

/// The mask for `prompts`, in pixels of a picture of `frame` (width,
/// height), named `key` for the views kept of it.
pub fn find<S: Sight>(
    sight: &mut S,
    views: &mut Views<S::Embedding>,
    key: u64,
    prompts: &[Prompt],
    frame: (usize, usize),
    tuning: &Tuning,
) -> Result<Found> {
    // A box is told of every click that takes away in what it is looked
    // at in: a large one's mask can run over any of the frame.
    let reach = |b| bounds(crop(b, frame, tuning).unwrap_or(whole_of(frame)));
    let asked = objects(prompts, reach);
    if asked.is_empty() {
        return Err(Error::Shape("no prompts".into()));
    }
    let mut found = Found {
        pieces: Vec::new(),
        report: Report::default(),
        seen: None,
    };
    for object in &asked {
        let boxed = object.iter().find_map(|p| match *p {
            Prompt::Box { x0, y0, x1, y1 } => Some([x0, y0, x1, y1]),
            Prompt::Point { .. } => None,
        });
        let run = &mut found.report;
        let (at, answer) = match boxed {
            Some(b) => {
                let at = crop(b, frame, tuning);
                let answer = look(sight, views, key, at, object, frame, None, tuning, run)?;
                (at, answer)
            }
            None => {
                let whole = look(sight, views, key, None, object, frame, None, tuning, run)?;
                closer(sight, views, key, object, whole, frame, tuning, run)?
            }
        };
        let view = views.of(key, at, sight, run)?;
        let t = Instant::now();
        let guide = &view.guide;
        let long = guide.width.max(guide.height);
        let radius = (long / tuning.side_a_radius).clamp(tuning.radius.0, tuning.radius.1);
        let said = to_mask(&answer.logits, guide.width, guide.height, tuning.sharpen);
        let mask = refine_color(&said, guide, radius, tuning.eps);
        run.refine += t.elapsed().as_secs_f64();
        run.crops.push(at);
        found.seen = Some((guide.clone(), said));
        found.pieces.push(Piece {
            rect: at.unwrap_or(whole_of(frame)),
            mask,
        });
    }
    Ok(found)
}

/// The object of clicks alone, found on the whole frame as `whole`,
/// looked at again in a crop round it: the crop and its answer, or none
/// and `whole` where it is too large for one, nothing was found, or the
/// crop's answer is of something else.
// The run's own state beside what it is asked; one caller.
#[allow(clippy::too_many_arguments)]
fn closer<S: Sight>(
    sight: &mut S,
    views: &mut Views<S::Embedding>,
    key: u64,
    object: &[Prompt],
    whole: Answer,
    frame: (usize, usize),
    tuning: &Tuning,
    run: &mut Report,
) -> Result<(Option<Rect>, Answer)> {
    let Some(found) = extent(&whole.logits) else {
        return Ok((None, whole));
    };
    let (w, h) = (frame.0 as f32, frame.1 as f32);
    let found = [found[0] * w, found[1] * h, found[2] * w, found[3] * h];
    // Every click that adds is in the crop, found or not.
    let mut about = found;
    for p in object {
        if let Prompt::Point {
            x,
            y,
            positive: true,
        } = *p
        {
            about = [
                about[0].min(x),
                about[1].min(y),
                about[2].max(x),
                about[3].max(y),
            ];
        }
    }
    let Some(rect) = crop(about, frame, tuning) else {
        return Ok((None, whole));
    };
    // What was found, as a box beside the clicks: a click alone in the
    // crop would ask again whether the wing, the bird, or the branch
    // was meant.
    let mut asked = vec![Prompt::Box {
        x0: found[0],
        y0: found[1],
        x1: found[2],
        y1: found[3],
    }];
    asked.extend_from_slice(object);
    let prior = under(&whole.logits, rect, frame);
    let answer = look(
        sight,
        views,
        key,
        Some(rect),
        &asked,
        frame,
        Some(&prior),
        tuning,
        run,
    )?;
    if overlap(&answer.logits, &prior) < tuning.agree {
        return Ok((None, whole));
    }
    Ok((Some(rect), answer))
}

/// One object's prompts, in the frame's pixels, asked of the view at
/// `at`: the best of the answers there ([`best`]), less the part under
/// each click that takes away and has some of it left ([`GONE`]).
///
/// The model may leave such a click unheeded, or heed it with an answer
/// of something else altogether: told a gull and not its tail, it gives
/// the gull, or its wing. So what is under the click is asked for by
/// itself, and taken off.
// The run's own state beside what it is asked.
#[allow(clippy::too_many_arguments)]
fn look<S: Sight>(
    sight: &mut S,
    views: &mut Views<S::Embedding>,
    key: u64,
    at: Option<Rect>,
    object: &[Prompt],
    frame: (usize, usize),
    prior: Option<&[f32]>,
    tuning: &Tuning,
    run: &mut Report,
) -> Result<Answer> {
    let prompts = place(object, at.unwrap_or(whole_of(frame)));
    let view = views.of(key, at, sight, run)?;
    let t = Instant::now();
    let answers = sight.answers(&view.embedding, &prompts)?;
    run.decodes += 1;
    let adding: Vec<Prompt> = prompts.iter().copied().filter(adds).collect();
    // A box says how much is meant.
    let boxed = prompts.iter().any(|p| matches!(p, Prompt::Box { .. }));
    let near = if boxed { 0.0 } else { tuning.near };
    let mut answer = best(&answers, &adding, prior, near)
        .ok_or_else(|| Error::Shape("no answers".into()))?
        .clone();
    for p in &prompts {
        let Prompt::Point {
            x,
            y,
            positive: false,
        } = *p
        else {
            continue;
        };
        if sample(&answer.logits, x, y) <= tuning.gone {
            continue;
        }
        let asked = turned_about(x, y, &adding);
        let under = sight.answers(&view.embedding, &asked)?;
        run.decodes += 1;
        if let Some(part) = part(&under, &asked, &answer, tuning.most_taken) {
            for (l, &p) in answer.logits.iter_mut().zip(&part.logits) {
                *l = l.min(-p);
            }
        }
    }
    // A click with no part of its own under it: an answer that goes with
    // more of the clicks, if the model gave one.
    if let Some(other) = best(&answers, &prompts, prior, near)
        && heeded(other, &prompts) > heeded(&answer, &prompts)
    {
        answer = other.clone();
    }
    run.decode += t.elapsed().as_secs_f64();
    Ok(answer)
}

fn adds(p: &Prompt) -> bool {
    matches!(p, Prompt::Point { positive: true, .. })
}

/// What is asked to find the part under a click that takes away, at
/// (`x`, `y`): that click as one that adds, and those that add as ones
/// that take away.
fn turned_about(x: f32, y: f32, adding: &[Prompt]) -> Vec<Prompt> {
    let mut asked = vec![Prompt::Point {
        x,
        y,
        positive: true,
    }];
    asked.extend(adding.iter().filter_map(|p| match *p {
        Prompt::Point { x, y, .. } => Some(Prompt::Point {
            x,
            y,
            positive: false,
        }),
        Prompt::Box { .. } => None,
    }));
    asked
}

/// Of the answers to a click on what is to go, `asked`, the one to take
/// off `from`: it has the click, none of those that add to the object,
/// and no more than `most` of the object, or the click was on the
/// object itself; of those left, the one the model rates best.
fn part<'a>(under: &'a [Answer], asked: &[Prompt], from: &Answer, most: f32) -> Option<&'a Answer> {
    let object = from.logits.iter().filter(|&&l| l > 0.0).count() as f32;
    let taken = |a: &Answer| {
        let both = a.logits.iter().zip(&from.logits);
        both.filter(|&(&a, &b)| a > 0.0 && b > 0.0).count() as f32 / object.max(1.0)
    };
    under
        .iter()
        .filter(|a| heeded(a, asked) == asked.len() && taken(a) <= most)
        .max_by(|a, b| a.score.total_cmp(&b.score))
}

/// How many of the clicks an answer goes with: one that adds is in it,
/// one that takes away is not.
fn heeded(a: &Answer, prompts: &[Prompt]) -> usize {
    prompts
        .iter()
        .filter(|p| match **p {
            Prompt::Point { x, y, positive } => (sample(&a.logits, x, y) > 0.0) == positive,
            Prompt::Box { .. } => false,
        })
        .count()
}

/// The answer that goes with the most of the clicks in `prompts`; of
/// those alike, the one most like `prior` where there is one, else the
/// largest of those the model rates within `near` of the best.
fn best<'a>(
    answers: &'a [Answer],
    prompts: &[Prompt],
    prior: Option<&[f32]>,
    near: f32,
) -> Option<&'a Answer> {
    let most = answers.iter().map(|a| heeded(a, prompts)).max()?;
    let alike = || answers.iter().filter(|a| heeded(a, prompts) == most);
    if let Some(prior) = prior {
        let like = |a: &Answer| overlap(&a.logits, prior);
        return alike().max_by(|a, b| like(a).total_cmp(&like(b)));
    }
    let top = alike().map(|a| a.score).max_by(f32::total_cmp)?;
    let size = |a: &Answer| a.logits.iter().filter(|&&l| l > 0.0).count();
    alike()
        .filter(|a| a.score >= top - near)
        .max_by(|a, b| size(a).cmp(&size(b)).then(a.score.total_cmp(&b.score)))
}

/// The crop an object of box `about` (the frame's pixels) is looked at
/// in: a square about it, [`CROP_SCALE`] times its longer side or a
/// little more and [`MIN_CROP`] at least, moved inside the frame. None
/// where the whole frame does as well: the crop would be most of it, or
/// cannot hold the object.
pub fn crop(about: [f32; 4], frame: (usize, usize), tuning: &Tuning) -> Option<Rect> {
    let (w, h) = (frame.0 as f32, frame.1 as f32);
    let about = [
        about[0].clamp(0.0, w),
        about[1].clamp(0.0, h),
        about[2].clamp(0.0, w),
        about[3].clamp(0.0, h),
    ];
    let long = (about[2] - about[0]).max(about[3] - about[1]);
    let times = (long * tuning.crop_scale / tuning.min_crop).max(1.0);
    let step = (times.log2() * SIDES_A_DOUBLING - 1e-3).ceil();
    // In whole pixels: `square` drops a fraction from the side and not
    // from the place, and a crop against the frame's right or bottom
    // edge would end a pixel short of it, and of an object there.
    let side = (tuning.min_crop * (step / SIDES_A_DOUBLING).exp2()).round();
    let grid = side / PLACES_A_SIDE;
    let center = |a: f32, b: f32| ((a + b) / 2.0 / grid).round() * grid;
    let (cx, cy) = (center(about[0], about[2]), center(about[1], about[3]));
    let rect = sam3::square([cx, cy, cx, cy], 1.0, frame, side);
    let across = rect.width().max(rect.height()) as f32;
    let area = (rect.width() * rect.height()) as f32;
    let b = bounds(rect);
    let holds = b[0] <= about[0] && b[1] <= about[1] && b[2] >= about[2] && b[3] >= about[3];
    (holds
        && rect.width() > 0
        && across < tuning.max_crop_fraction * w.max(h)
        && area < tuning.max_crop_area * w * h)
        .then_some(rect)
}

/// The prompts of one object, in the frame's pixels, as fractions of
/// `rect`: its box cut to it, its clicks outside it left out, since
/// nothing out there is in the answer.
fn place(object: &[Prompt], rect: Rect) -> Vec<Prompt> {
    let b = bounds(rect);
    let (w, h) = (rect.width() as f32, rect.height() as f32);
    let to = |x: f32, y: f32| {
        (
            ((x - b[0]) / w).clamp(0.0, 1.0),
            ((y - b[1]) / h).clamp(0.0, 1.0),
        )
    };
    object
        .iter()
        .filter_map(|p| match *p {
            Prompt::Point { x, y, positive } => within(b, x, y).then(|| {
                let (x, y) = to(x, y);
                Prompt::Point { x, y, positive }
            }),
            Prompt::Box { x0, y0, x1, y1 } => {
                let ((x0, y0), (x1, y1)) = (to(x0, y0), to(x1, y1));
                Some(Prompt::Box { x0, y0, x1, y1 })
            }
        })
        .collect()
}

fn whole_of(frame: (usize, usize)) -> Rect {
    Rect {
        x0: 0,
        y0: 0,
        x1: frame.0,
        y1: frame.1,
    }
}

fn bounds(r: Rect) -> [f32; 4] {
    [r.x0, r.y0, r.x1, r.y1].map(|v| v as f32)
}

/// `picture` at `side` on its longer side at most, every pixel counted.
fn reduced(picture: Rgb8, side: usize) -> Rgb8 {
    let long = picture.width.max(picture.height);
    if long <= side {
        return picture;
    }
    let to = |v: usize| ((v * side) as f32 / long as f32).round().max(1.0) as usize;
    sam3::resample(&picture, to(picture.width), to(picture.height))
}

/// The answer at (`x`, `y`) in fractions of its square, bilinear between
/// its cells' centers and held to its edge.
fn sample(logits: &[f32], x: f32, y: f32) -> f32 {
    let top = (MASK - 1) as f32;
    let fx = (x * MASK as f32 - 0.5).clamp(0.0, top);
    let fy = (y * MASK as f32 - 0.5).clamp(0.0, top);
    let (x0, y0) = (fx as usize, fy as usize);
    let (x1, y1) = ((x0 + 1).min(MASK - 1), (y0 + 1).min(MASK - 1));
    let (tx, ty) = (fx - x0 as f32, fy - y0 as f32);
    let at = |x: usize, y: usize| logits[y * MASK + x];
    let a = at(x0, y0) + (at(x1, y0) - at(x0, y0)) * tx;
    let b = at(x0, y1) + (at(x1, y1) - at(x0, y1)) * tx;
    a + (b - a) * ty
}

/// The answer as a mask of `width` by `height`: the logits brought to
/// that size and then made a mask, so the edge between two cells is
/// where the model has it rather than a ramp from one to the other.
fn to_mask(logits: &[f32], width: usize, height: usize, sharpen: f32) -> Mask {
    let mut data = Vec::with_capacity(width * height);
    for y in 0..height {
        let v = (y as f32 + 0.5) / height as f32;
        for x in 0..width {
            let u = (x as f32 + 0.5) / width as f32;
            let l = sample(logits, u, v) * sharpen;
            data.push(1.0 / (1.0 + (-l).exp()));
        }
    }
    Mask::new(width, height, data)
}

/// The whole frame's answer as a crop at `rect` would have it.
fn under(logits: &[f32], rect: Rect, frame: (usize, usize)) -> Vec<f32> {
    let side = MASK as f32;
    let mut out = Vec::with_capacity(MASK * MASK);
    for y in 0..MASK {
        let v = (rect.y0 as f32 + (y as f32 + 0.5) / side * rect.height() as f32) / frame.1 as f32;
        for x in 0..MASK {
            let u =
                (rect.x0 as f32 + (x as f32 + 0.5) / side * rect.width() as f32) / frame.0 as f32;
            out.push(sample(logits, u, v));
        }
    }
    out
}

/// Two answers' objects, intersection over union; none where neither
/// has one.
fn overlap(a: &[f32], b: &[f32]) -> f32 {
    let (mut both, mut either) = (0usize, 0usize);
    for (&a, &b) in a.iter().zip(b) {
        both += usize::from(a > 0.0 && b > 0.0);
        either += usize::from(a > 0.0 || b > 0.0);
    }
    both as f32 / either.max(1) as f32
}

/// Parts of an answer under this many cells are specks, where a larger
/// one is there.
const SPECK: usize = 4;

/// The box round an answer's object, in fractions of its square; none
/// where it has none. Specks apart from it are not in it.
fn extent(logits: &[f32]) -> Option<[f32; 4]> {
    let on = |i: usize| logits[i] > 0.0;
    let mut seen = vec![false; MASK * MASK];
    let mut stack = Vec::new();
    // The box of the parts that count, and of all of them.
    let (mut parts, mut all): (Option<[usize; 4]>, Option<[usize; 4]>) = (None, None);
    let join = |to: &mut Option<[usize; 4]>, b: [usize; 4]| {
        *to = Some(to.map_or(b, |a| {
            [
                a[0].min(b[0]),
                a[1].min(b[1]),
                a[2].max(b[2]),
                a[3].max(b[3]),
            ]
        }));
    };
    for start in 0..MASK * MASK {
        if !on(start) || seen[start] {
            continue;
        }
        seen[start] = true;
        stack.push(start);
        let (mut b, mut cells) = ([MASK, MASK, 0, 0], 0);
        while let Some(i) = stack.pop() {
            let (x, y) = (i % MASK, i / MASK);
            b = [b[0].min(x), b[1].min(y), b[2].max(x + 1), b[3].max(y + 1)];
            cells += 1;
            let next = [
                (x > 0).then(|| i - 1),
                (x + 1 < MASK).then_some(i + 1),
                (y > 0).then(|| i - MASK),
                (y + 1 < MASK).then_some(i + MASK),
            ];
            for j in next.into_iter().flatten() {
                if on(j) && !seen[j] {
                    seen[j] = true;
                    stack.push(j);
                }
            }
        }
        join(&mut all, b);
        if cells >= SPECK {
            join(&mut parts, b);
        }
    }
    parts.or(all).map(|b| b.map(|v| v as f32 / MASK as f32))
}

#[cfg(test)]
mod tests;
