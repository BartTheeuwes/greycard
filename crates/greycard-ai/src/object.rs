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
//! ([`sam3::draw`]). Where Subject's model is here, its matte of the
//! part of the picture the mask is in gives the edge ([`edge`]).
//!
//! The model and the picture are behind [`Sight`], so the editor can ask
//! the card for room before a run and a test can answer for the model.
//!
//! What was set by trial is in the constants below, together in
//! [`Tuning`].

mod clicks;
pub mod edge;

use std::collections::VecDeque;
use std::time::Instant;

use rayon::prelude::*;

use crate::image::{Mask, Rgb8};
use crate::refine::refine_color;
use crate::runtime::{Error, Result};
use crate::sam::{Answer, Embedding, MASK, Prompt, Sam, objects, within};
use crate::sam3::{self, Piece, Rect};
use crate::subject::{SIZE, Subject};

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
/// nearer the outline for 11 of the 300 clicks and further for 1. The
/// outlines are of whole things, so this does not say what it costs
/// someone after a part, who has the box and the clicks that take away.
pub const NEAR: f32 = 0.08;
/// The views kept with their embeddings, about 20 MB each: the whole
/// frame and four crops.
pub const KEPT: usize = 5;

/// The most of the frame a first click's answer there may hold, by area,
/// for it to be looked at again in a crop: a second run of the encoder,
/// where a box's crop is its only one. Set on 69 clicks on small things
/// with a true outline: with no crop at all the mask was further from the
/// outline for 25 and nearer for 11, and with none over this much of the
/// frame, further for 1 and nearer for 3. On 75 others tried after, those
/// were 28 and 12, and 3 and 0.
pub const CLICK_CROP_AREA: f32 = 0.015;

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
    pub click_crop_area: f32,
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
            click_crop_area: CLICK_CROP_AREA,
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
    /// Whether there is a Subject model to ask for a [`Sight::matte`].
    fn has_matte(&self) -> bool {
        false
    }
    /// Subject's matte of `picture`, for the edge ([`edge`]); none where
    /// it could not be made, and the mask keeps SAM's.
    fn matte(&mut self, _picture: &Rgb8) -> Result<Option<Mask>> {
        Ok(None)
    }
    /// `pieces` are the object at hand, the last of them with SAM's edge,
    /// and its finer one is asked of Subject next, which takes longer than
    /// all before it: what there is to show meanwhile. `whole` where every
    /// prompt is in them and in the objects made before, and only that
    /// edge is to come.
    fn so_far(&mut self, _pieces: &[Piece], _whole: bool) {}
    /// An object is made, these its pieces.
    fn made(&mut self, _pieces: &[Piece]) {}
}

/// SAM on a picture already made, for a run with no editor round it, as a
/// test's.
pub struct OnPicture<'a> {
    pub sam: &'a mut Sam,
    /// For the edge; without it the mask keeps SAM's.
    pub subject: Option<&'a mut Subject>,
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
            Some(r) => cut(self.picture, [r.x0, r.y0, r.x1, r.y1]),
            None => self.preview(),
        }
    }

    fn embed(&mut self, picture: &Rgb8) -> Result<Embedding> {
        self.sam.embed_antialiased(picture)
    }

    fn answers(&mut self, on: &Embedding, prompts: &[Prompt]) -> Result<Vec<Answer>> {
        self.sam.answers(on, prompts)
    }

    fn has_matte(&self) -> bool {
        self.subject.is_some()
    }

    fn matte(&mut self, picture: &Rgb8) -> Result<Option<Mask>> {
        self.subject.as_mut().map(|s| s.mask(picture)).transpose()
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
    /// The objects last made on it, for a click more to start from.
    made: VecDeque<clicks::Step>,
}

impl<E> Default for Views<E> {
    fn default() -> Self {
        Self {
            key: 0,
            kept: VecDeque::new(),
            made: VecDeque::new(),
        }
    }
}

impl<E> Views<E> {
    pub fn clear(&mut self) {
        self.kept.clear();
        self.made.clear();
    }

    /// How many are kept.
    pub fn len(&self) -> usize {
        self.kept.len()
    }

    pub fn is_empty(&self) -> bool {
        self.kept.is_empty()
    }

    /// The picture is the one `key` names: what was kept of another goes.
    fn on(&mut self, key: u64) {
        if self.key != key {
            self.clear();
            self.key = key;
        }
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
        self.on(key);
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
    /// The crop each thing was found in, none for the whole frame: one an
    /// object, and one for each larger thing clicked after its first. What a
    /// click found missing is here with the crop of the thing it is about.
    pub crops: Vec<Option<Rect>>,
    /// The encoder's runs: none where every view was kept.
    pub encodes: usize,
    pub decodes: usize,
    pub render: f64,
    pub encode: f64,
    pub decode: f64,
    pub refine: f64,
    /// The clicks with nothing under them for them to change.
    pub unheeded: usize,
    /// Subject's runs for the edge, the edges asked for and those taken in
    /// the end, and what they took.
    pub looks: usize,
    pub edges: usize,
    pub edged: usize,
    pub edge: f64,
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

/// `prompt` as it is on a picture of `frame`: none for a click in the margin
/// round it or a box all of it out there, which are on nothing; a click no
/// more than a pixel out is on the picture's edge.
fn on_frame(prompt: Prompt, frame: (usize, usize)) -> Option<Prompt> {
    let (w, h) = (frame.0 as f32, frame.1 as f32);
    match prompt {
        Prompt::Point { x, y, positive } => {
            within([-1.0, -1.0, w + 1.0, h + 1.0], x, y).then(|| Prompt::Point {
                x: x.clamp(0.0, w),
                y: y.clamp(0.0, h),
                positive,
            })
        }
        Prompt::Box { x0, y0, x1, y1 } => {
            let on = |a: f32, b: f32, most: f32| a.min(b) < most && a.max(b) > 0.0;
            (on(x0, x1, w) && on(y0, y1, h)).then_some(prompt)
        }
    }
}

/// The mask for `prompts`, in pixels of a picture of `frame` (width,
/// height), named `key` for the views kept of it. Empty where all that
/// adds is off the picture.
pub fn find<S: Sight>(
    sight: &mut S,
    views: &mut Views<S::Embedding>,
    key: u64,
    prompts: &[Prompt],
    frame: (usize, usize),
    tuning: &Tuning,
) -> Result<Found> {
    let given = prompts.len();
    let prompts: Vec<Prompt> = prompts.iter().filter_map(|p| on_frame(*p, frame)).collect();
    // A box is told of every click that takes away in what it is looked
    // at in: a large one's mask can run over any of the frame.
    let reach = |b| bounds(crop(b, frame, tuning).unwrap_or(whole_of(frame)));
    let asked = objects(&prompts, reach);
    if asked.is_empty() && prompts.len() == given {
        return Err(Error::Shape("no prompts".into()));
    }
    let mut found = Found {
        pieces: Vec::new(),
        report: Report::default(),
        seen: None,
    };
    for (i, object) in asked.iter().enumerate() {
        let last = i + 1 == asked.len();
        let pieces = clicks::made(sight, views, key, object, last, frame, tuning, &mut found)?;
        sight.made(&pieces);
        found.pieces.extend(pieces);
    }
    Ok(found)
}

/// An answer over `at` as a mask of it, held to the picture's edges; and
/// the picture it is held to with the mask as the model has it.
// The run's own state beside what it is of.
#[allow(clippy::too_many_arguments)]
fn refined<S: Sight>(
    sight: &mut S,
    views: &mut Views<S::Embedding>,
    key: u64,
    at: Option<Rect>,
    answer: &Answer,
    frame: (usize, usize),
    tuning: &Tuning,
    run: &mut Report,
) -> Result<(Piece, (Rgb8, Mask))> {
    let view = views.of(key, at, sight, run)?;
    let t = Instant::now();
    let guide = &view.guide;
    let long = guide.width.max(guide.height);
    let radius = (long / tuning.side_a_radius).clamp(tuning.radius.0, tuning.radius.1);
    let said = to_mask(&answer.logits, guide.width, guide.height, tuning.sharpen);
    let mask = refine_color(&said, guide, radius, tuning.eps);
    run.refine += t.elapsed().as_secs_f64();
    let rect = at.unwrap_or(whole_of(frame));
    Ok((Piece { rect, mask }, (guide.clone(), said)))
}

/// `piece`, one thing's mask, with its edge from Subject's matte; none
/// where there is no model for one or it did not see the thing, or left
/// out the place `clicked`. It is put to the pieces of `to`, whose other
/// half is [`Sight::so_far`]'s `whole`.
fn edged<S: Sight>(
    sight: &mut S,
    piece: &Piece,
    clicked: Option<[f32; 2]>,
    to: (&[Piece], bool),
    frame: (usize, usize),
    run: &mut Report,
) -> Result<Option<Piece>> {
    if !sight.has_matte() {
        return Ok(None);
    }
    let Some(rect) = edge::about(piece, frame) else {
        return Ok(None);
    };
    let mut so_far = to.0.to_vec();
    so_far.push(piece.clone());
    sight.so_far(&so_far, to.1);
    run.edges += 1;
    let t = Instant::now();
    let (rect, picture) = shown(sight, rect, frame);
    run.render += t.elapsed().as_secs_f64();
    let t = Instant::now();
    let looks = &mut run.looks;
    let held = edge::held(piece, rect, &picture, |p| {
        *looks += 1;
        sight.matte(p)
    })?;
    let held = held.filter(|p| clicked.is_none_or(|[x, y]| clicks::value(p, x, y) >= 0.5));
    run.edge += t.elapsed().as_secs_f64();
    run.edged += usize::from(held.is_some());
    Ok(held)
}

/// `rect` of the frame as the edge is made on: cut from the whole frame
/// at the preview's size where it is as large there as Subject's model
/// looks at, else at the frame's own pixels; [`edge::SIDE`] across at
/// most and [`edge::LEAST`] at least. With it, the part of the frame
/// that is: the preview's pixels are not the frame's.
pub(crate) fn shown<S: Sight>(sight: &mut S, rect: Rect, frame: (usize, usize)) -> (Rect, Rgb8) {
    let long = |w: usize, h: usize| w.max(h);
    let across = long(rect.width(), rect.height());
    let (rect, picture) = if across * PREVIEW >= SIZE * long(frame.0, frame.1) {
        let whole = sight.picture(None);
        let (sx, sy) = (
            whole.width as f32 / frame.0 as f32,
            whole.height as f32 / frame.1 as f32,
        );
        let low = |v: usize, s: f32| (v as f32 * s) as usize;
        let high = |v: usize, s: f32, most: usize| ((v as f32 * s).ceil() as usize).min(most);
        let at = [
            low(rect.x0, sx),
            low(rect.y0, sy),
            high(rect.x1, sx, whole.width),
            high(rect.y1, sy, whole.height),
        ];
        let back = |v: usize, s: f32, most: usize| ((v as f32 / s).round() as usize).min(most);
        let rect = Rect {
            x0: back(at[0], sx, frame.0),
            y0: back(at[1], sy, frame.1),
            x1: back(at[2], sx, frame.0),
            y1: back(at[3], sy, frame.1),
        };
        (rect, cut(&whole, at))
    } else {
        (rect, sight.picture(Some(rect)))
    };
    let picture = reduced(picture, edge::SIDE);
    let across = long(picture.width, picture.height);
    if across >= edge::LEAST {
        return (rect, picture);
    }
    let to = |v: usize| (v * edge::LEAST).div_ceil(across);
    let (w, h) = (to(picture.width), to(picture.height));
    (rect, sam3::resample(&picture, w, h))
}

/// The object of a click, found over `from` as `first`, looked at again
/// in a crop round it: the crop and its answer, or `from` and `first`
/// where it is too large for one, nothing was found, or the crop's answer
/// is of something else.
// The run's own state beside what it is asked.
#[allow(clippy::too_many_arguments)]
fn closer<S: Sight>(
    sight: &mut S,
    views: &mut Views<S::Embedding>,
    key: u64,
    click: Prompt,
    from: Option<Rect>,
    first: Answer,
    frame: (usize, usize),
    tuning: &Tuning,
    run: &mut Report,
) -> Result<(Option<Rect>, Answer)> {
    let Some(found) = extent(&first.logits) else {
        return Ok((from, first));
    };
    let on = from.unwrap_or(whole_of(frame));
    let (x, y) = (on.x0 as f32, on.y0 as f32);
    let (w, h) = (on.width() as f32, on.height() as f32);
    let found = [
        x + found[0] * w,
        y + found[1] * h,
        x + found[2] * w,
        y + found[3] * h,
    ];
    // The click is in the crop, found or not.
    let mut about = found;
    if let Prompt::Point { x, y, .. } = click {
        about = [
            about[0].min(x),
            about[1].min(y),
            about[2].max(x),
            about[3].max(y),
        ];
    }
    let Some(rect) = crop(about, frame, tuning) else {
        return Ok((from, first));
    };
    // What was found, as a box beside the click: a click alone in the
    // crop would ask again whether the wing, the bird, or the branch
    // was meant.
    let asked = [
        Prompt::Box {
            x0: found[0],
            y0: found[1],
            x1: found[2],
            y1: found[3],
        },
        click,
    ];
    let prior = under(&first.logits, rect, on);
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
        return Ok((from, first));
    }
    Ok((Some(rect), answer))
}

/// What an object is, or a part of it, in the frame's pixels, asked of
/// the view at `at`: the best of the answers there ([`best`]).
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
    // A box says how much is meant.
    let boxed = prompts.iter().any(|p| matches!(p, Prompt::Box { .. }));
    let near = if boxed { 0.0 } else { tuning.near };
    let answer = best(&answers, &prompts, prior, near)
        .ok_or_else(|| Error::Shape("no answers".into()))?
        .clone();
    run.decode += t.elapsed().as_secs_f64();
    Ok(answer)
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

pub(crate) fn whole_of(frame: (usize, usize)) -> Rect {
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

/// The part of `picture` between (x0, y0) and (x1, y1).
fn cut(picture: &Rgb8, [x0, y0, x1, y1]: [usize; 4]) -> Rgb8 {
    let mut data = Vec::with_capacity((x1 - x0) * (y1 - y0) * 3);
    for y in y0..y1 {
        let row = y * picture.width;
        data.extend_from_slice(&picture.data[(row + x0) * 3..(row + x1) * 3]);
    }
    Rgb8::new(x1 - x0, y1 - y0, data)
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
    let mut data = vec![0.0; width * height];
    let lines = data.par_chunks_mut(width.max(1)).enumerate();
    lines.for_each(|(y, line)| {
        let v = (y as f32 + 0.5) / height as f32;
        for (x, o) in line.iter_mut().enumerate() {
            let u = (x as f32 + 0.5) / width as f32;
            let l = sample(logits, u, v) * sharpen;
            *o = 1.0 / (1.0 + (-l).exp());
        }
    });
    Mask::new(width, height, data)
}

/// The answer over `on` as a crop at `rect` would have it.
fn under(logits: &[f32], rect: Rect, on: Rect) -> Vec<f32> {
    let side = MASK as f32;
    let to = |a: usize, across: usize, k: usize, from: usize, over: usize| {
        (a as f32 + (k as f32 + 0.5) / side * across as f32 - from as f32) / over as f32
    };
    let mut out = Vec::with_capacity(MASK * MASK);
    for y in 0..MASK {
        let v = to(rect.y0, rect.height(), y, on.y0, on.height());
        for x in 0..MASK {
            let u = to(rect.x0, rect.width(), x, on.x0, on.width());
            out.push(sample(logits, u, v));
        }
    }
    out
}

/// How much of its square an answer's object holds.
fn held(logits: &[f32]) -> f32 {
    logits.iter().filter(|&&l| l > 0.0).count() as f32 / logits.len() as f32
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
    extent_from(logits, 0.0)
}

/// [`extent`], with a part under `least` of the largest one a speck too.
pub(crate) fn extent_from(logits: &[f32], least: f32) -> Option<[f32; 4]> {
    let on = |i: usize| logits[i] > 0.0;
    let mut seen = vec![false; MASK * MASK];
    let mut stack = Vec::new();
    // Each part's cells and the box round it.
    let mut parts: Vec<(usize, [usize; 4])> = Vec::new();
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
        parts.push((cells, b));
    }
    let most = parts.iter().map(|p| p.0).max()?;
    let counts = (least * most as f32).max(SPECK.min(most) as f32);
    let boxes = parts.iter().filter(|p| p.0 as f32 >= counts).map(|p| p.1);
    let round = boxes.reduce(|a, b| {
        [
            a[0].min(b[0]),
            a[1].min(b[1]),
            a[2].max(b[2]),
            a[3].max(b[3]),
        ]
    });
    round.map(|b| b.map(|v| v as f32 / MASK as f32))
}

#[cfg(test)]
mod tests;
