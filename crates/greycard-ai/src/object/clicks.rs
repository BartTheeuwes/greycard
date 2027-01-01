//! An object made a prompt at a time.
//!
//! The first prompt, a box or a click that adds, says what the object is.
//! Each click after it changes the one place it is in and nothing else:
//! round a click that adds, what of an answer the mask has not got; round
//! one that takes away, what of it the mask has.
//!
//! Where clicks alone put a thing together, one of them may be on another
//! thing as large as what is there or larger, the trousers after the
//! shirt. That is no change to a place, and it begins as a first click
//! does ([`Change::Another`]), beside what is there.
//!
//! SAM asked of all of them at once gives another mask each time. Of 39
//! clicks where the most was missing from 18 masks, 12 changed nothing,
//! since the model had left the place out for all that, or the edge from
//! Subject's matte cut it off again; 11 made the mask worse, and clicks
//! on three wires were a click on the sky.

use super::*;
use crate::refine::oklab;
use crate::sam3::cells_to;

/// The most one click may change, in the mask's own areas. What the edge
/// took off or put on there ([`edge`]), or a hole filled:
const MOST_CUT: f32 = 0.3;
/// What is in the answer to all the prompts: a box says how much is
/// meant, and clicks alone put a thing together, a shirt and then the
/// trousers.
const MOST_BOXED: f32 = 0.2;
const MOST_LOOSE: f32 = 1.0;
/// What is found under the click by itself, where that had no answer.
const MOST_ALONE: f32 = 0.1;
/// And the two for a click that takes away. With these a click where a
/// hundredth of the object or more was wrong made the mask better four
/// times in five, and worse by three hundredths or more 4 times in 94;
/// with twice as much allowed, and more, the answers were of what the
/// object is on as often as not.
const MOST_TOLD_OFF: f32 = 0.2;
const MOST_OFF: f32 = 0.05;

/// And where all of these were over that, and the click's color said
/// nothing, the least of them goes, up to this: a click is not left
/// without an answer the model has for it. For one that takes away only
/// the answer to the prompts together: on 46 masks with an eighth or more
/// too much in them that made 80 of 96 such clicks better and 5 worse,
/// where without it 60 of 107 were better, 4 worse, and 43 did nothing (a
/// mask put right sooner is clicked less).
/// What is under the click alone was as often the object itself.
const MOST: f32 = 0.6;

/// How much of the mask an answer for another thing may hold and still be
/// one beside it: with more it is likelier what the mask is a part of, the
/// person for the trousers after the shirt.
const BESIDE: f32 = 0.5;
/// And how far below the best rated it may be. SAM often rates a person .9
/// and what they wear .4: of 128 clicks on a second garment larger than the
/// first, the answer taken had the first in it for 47 where only those
/// rated alike were looked at, and for 2 with this.
const FAR: f32 = 0.5;
/// A piece found for a click is taken for what the click is on where SAM
/// rates it this well, and a thing beside the mask is looked for first where
/// it does not. A shoe missing from a pair, and a strap from its bag, were
/// rated .7 to .95, and a fold or a shadow of a larger garment 0 to .5.
const SURE: f32 = 0.6;
/// And such a thing is rated no more than this below the piece. A pole, a
/// planter, and five garments that were meant were up to .17 below; the
/// ceiling behind the string of a lantern was .35 below.
const LESS: f32 = 0.2;

/// A hole this small is filled wherever in it the click is; a larger one
/// where the click is this near its middle, in the most of it anything is
/// from its edge, or where SAM had it. Of 153 holes in the masks of 421
/// objects, each clicked where the most was missing, that filled 134, and
/// one of them was not the object's.
const SPECK_HOLE: f32 = 0.01;
const MIDDLE: f32 = 0.6;
/// How narrow a hole gets, in the depth of the click in it, for what is
/// past there to be another one.
const NECK: f32 = 0.35;

/// How far from a click, in the mask's size, what is of its color goes
/// with it where the model has no answer; and how far off its color, in
/// Oklab, is still that and is not.
const ABOUT: f32 = 0.12;
const LIKE: (f32, f32) = (0.06, 0.12);

/// The mask at a click for the click to be heeded already: one that adds,
/// one that takes away. What is between is a place half in the mask, and
/// a click makes it one or the other.
const FULL: f32 = 0.9;
const EMPTY: f32 = 0.1;
/// An answer's logit off the place kept of it, at most.
const OUT: f32 = 6.0;

/// The objects kept as they were made: a click more costs its own runs and
/// not those before it. One made on the whole frame is some 40 MB, and
/// each click that adds puts up to 22 more on it, the half of that with
/// SAM's edge.
const STEPS: usize = 2;

/// An object as it is after some of its prompts.
pub(super) struct Step {
    /// The one it began with first.
    told: Vec<Prompt>,
    /// What else it hangs on.
    frame: (usize, usize),
    tuning: Tuning,
    fine: bool,
    mask: Made,
    begun: Begun,
    seen: (Rgb8, Mask),
}

/// What was begun in an object: its first prompt's mask, and one for each
/// click since on another thing ([`Change::Another`]) or on what was
/// missing ([`Change::Missing`]).
#[derive(Clone)]
struct Begun {
    /// Each with SAM's edge.
    sams: Made,
    /// The view each was found in, and for what was missing the view of the
    /// thing it is about.
    at: Vec<Option<Rect>>,
    /// Whether each was put in by a click after the first prompt.
    later: Vec<bool>,
}

impl Begun {
    /// The one of them (`x`, `y`) is about: of those whose view it is in,
    /// one SAM has it in, and then the one looked at closest. None where it
    /// is in no view.
    fn about(&self, [x, y]: [f32; 2]) -> Option<usize> {
        let across = |at: Option<Rect>| at.map_or(usize::MAX, |r| r.width().max(r.height()));
        (0..self.at.len())
            .filter(|&i| self.at[i].is_none_or(|r| within(bounds(r), x, y)))
            .min_by_key(|&i| (value(&self.sams.0[i], x, y) < 0.5, across(self.at[i])))
    }

    /// `sams`, what a click at `c` found missing, with SAM's edge: a click
    /// has back what the finer one cut out of it, as in the rest. It has no
    /// view of its own: a click about it is asked where one was before.
    fn with(&mut self, sams: Piece, c: [f32; 2]) {
        let at = self.about(c).and_then(|i| self.at[i]);
        self.sams.0.push(sams);
        self.at.push(at);
        self.later.push(true);
    }

    /// What a click at `c` that takes away has under it where only later
    /// clicks put it in: all of it, with what its finer edge put about it,
    /// and nothing SAM has of the rest. Of two that overlap, as a bag and
    /// the leg it is on, the smaller, and on the larger only what SAM has
    /// of it. SAM is not asked for a part of it first: on 17 such pieces
    /// what it had was a third of the piece in the median, and nothing of
    /// three.
    fn put_in(&self, c: Click, mask: &Made, frame: (usize, usize)) -> Option<Piece> {
        let [x, y] = c.at;
        let under = |i: &usize| value(&self.sams.0[*i], x, y) >= 0.5;
        let (put, rest): (Vec<usize>, Vec<usize>) = (0..self.at.len()).partition(under);
        if put.iter().any(|&i| !self.later[i]) {
            return None;
        }
        let by_size = |a: &&usize, b: &&usize| {
            let [a, b] = [a, b].map(|i| size(&self.sams.0[**i]));
            a.total_cmp(&b)
        };
        let least = *put.iter().min_by(by_size)?;
        let own = &self.sams.0[least];
        let of = |all: &[usize]| {
            let all = all.iter().filter(|i| **i != least);
            Made(all.map(|&i| self.sams.0[i].clone()).collect())
        };
        let (larger, rest) = (of(&put), of(&rest));
        // SAM's own with it, or a petal its edge cut off would stay.
        let mut whole = Made(vec![own.clone()]);
        whole.0.extend(mask.0.iter().cloned());
        // Down to its faintest, for no outline to stay of it.
        let click = Click { firm: EMPTY, ..c };
        let rect = super::edge::about(own, frame)?;
        let long = rect.width().max(rect.height()) as f32;
        let to = |v: usize| ((v as f32 * GUIDE_SIDE as f32 / long).round() as usize).max(1);
        let (w, h) = (to(rect.width()), to(rect.height()));
        let off = Mask::new(
            w,
            h,
            over(rect, w, h, |x, y| {
                let its = (1.0 - larger.at(x, y)).max(value(own, x, y));
                its.min(1.0 - rest.at(x, y))
            }),
        );
        held_to(Piece { rect, mask: off }, &whole, click)
    }

    /// `more`, begun by a later click.
    fn and(&mut self, more: Begun) {
        self.later.extend(more.at.iter().map(|_| true));
        self.sams.0.extend(more.sams.0);
        self.at.extend(more.at);
    }
}

/// What a click is to an object there is.
enum Change {
    /// The place it changes.
    Part(Piece),
    /// What was missing from it, a piece or a small thing beside it, with
    /// SAM's edge: the finer one is drawn on it as on the first.
    Missing(Piece),
    /// What it is on is a thing of its own: this, on the whole frame.
    Another(Answer),
    Nothing,
}

/// A mask as its pieces are drawn: the most of them where they overlap.
#[derive(Clone)]
struct Made(Vec<Piece>);

impl Made {
    fn at(&self, x: f32, y: f32) -> f32 {
        self.0.iter().map(|p| value(p, x, y)).fold(0.0, f32::max)
    }

    /// How much of the frame it holds, in its pixels, near enough.
    fn area(&self) -> f32 {
        self.0.iter().map(size).sum()
    }

    /// `part` taken off it.
    fn less(&mut self, part: &Piece) {
        for p in &mut self.0 {
            let gone = over(p.rect, p.mask.width, p.mask.height, |x, y| {
                value(part, x, y)
            });
            for (v, g) in p.mask.data.iter_mut().zip(gone) {
                *v *= 1.0 - g;
            }
        }
    }
}

/// A click after the first prompt: where, whether it adds, and how much
/// of the mask a place has for it to be in the mask as this click has it.
#[derive(Clone, Copy)]
struct Click {
    at: [f32; 2],
    adds: bool,
    firm: f32,
}

impl Click {
    /// Whether a place with this much of the mask is one it would change.
    fn changes(&self, had: f32) -> bool {
        (had >= self.firm) != self.adds
    }
}

/// How much of the frame `piece` holds, in its pixels.
fn size(piece: &Piece) -> f32 {
    let (m, r) = (&piece.mask, piece.rect);
    let each = r.width() as f32 * r.height() as f32 / (m.width * m.height) as f32;
    m.data.iter().filter(|v| **v >= 0.5).count() as f32 * each
}

/// `piece` at the frame's pixel (`x`, `y`).
pub(super) fn value(piece: &Piece, x: f32, y: f32) -> f32 {
    let r = piece.rect;
    if !within(bounds(r), x, y) {
        return 0.0;
    }
    let (m, w, h) = (&piece.mask, r.width() as f32, r.height() as f32);
    let mx = (x - r.x0 as f32) / w * m.width as f32 - 0.5;
    let my = (y - r.y0 as f32) / h * m.height as f32 - 0.5;
    sam3::sample(m, mx, my)
}

/// `of` at the middle of each of `w` by `h` cells over `on`, asked in the
/// frame's pixels.
fn over<T: Send>(on: Rect, w: usize, h: usize, of: impl Fn(f32, f32) -> T + Sync) -> Vec<T> {
    let (sx, sy) = (on.width() as f32 / w as f32, on.height() as f32 / h as f32);
    (0..w * h)
        .into_par_iter()
        .map(|i| {
            let (x, y) = ((i % w) as f32 + 0.5, (i / w) as f32 + 0.5);
            of(on.x0 as f32 + x * sx, on.y0 as f32 + y * sy)
        })
        .collect()
}

/// The cell of `w` by `h` over `on` that (`x`, `y`) of the frame is in.
fn cell(on: Rect, w: usize, h: usize, [x, y]: [f32; 2]) -> Option<usize> {
    if !within(bounds(on), x, y) {
        return None;
    }
    let u = (x - on.x0 as f32) / on.width() as f32 * w as f32;
    let v = (y - on.y0 as f32) / on.height() as f32 * h as f32;
    Some((v as usize).min(h - 1) * w + (u as usize).min(w - 1))
}

/// The connected place of `on`, `w` across, that `from` is in.
fn place_of(on: &[bool], w: usize, from: usize) -> Vec<bool> {
    let h = on.len() / w;
    let mut seen = vec![false; on.len()];
    let mut todo = vec![from];
    while let Some(i) = todo.pop() {
        if seen[i] || !on[i] {
            continue;
        }
        seen[i] = true;
        let (x, y) = (i % w, i / w);
        for y in y.saturating_sub(1)..(y + 2).min(h) {
            let row = (x.saturating_sub(1)..(x + 2).min(w)).map(|x| y * w + x);
            todo.extend(row.filter(|&j| on[j] && !seen[j]));
        }
    }
    seen
}

fn count(on: &[bool]) -> f32 {
    on.iter().filter(|v| **v).count() as f32
}

fn point(p: &Prompt) -> Option<([f32; 2], bool)> {
    match *p {
        Prompt::Point { x, y, positive } => Some(([x, y], positive)),
        Prompt::Box { .. } => None,
    }
}

/// The pieces of `object`, one object's prompts in the order they were
/// given; none where nothing in them adds. `last` where no object is made
/// after it, for [`Sight::so_far`].
// The run's own state beside what it is asked; one caller.
#[allow(clippy::too_many_arguments)]
pub(super) fn made<S: Sight>(
    sight: &mut S,
    views: &mut Views<S::Embedding>,
    key: u64,
    object: &[Prompt],
    last: bool,
    frame: (usize, usize),
    tuning: &Tuning,
    found: &mut Found,
) -> Result<Vec<Piece>> {
    let begins = |p: &Prompt| point(p).is_none_or(|(_, adds)| adds);
    let Some(first) = object.iter().position(begins) else {
        return Ok(Vec::new());
    };
    let mut told = object.to_vec();
    told[..=first].rotate_right(1);
    let run = &mut found.report;
    views.on(key);
    let fine = sight.has_matte();
    let kept = |s: &&Step| {
        told.starts_with(&s.told) && (s.frame, s.tuning, s.fine) == (frame, *tuning, fine)
    };
    let step = views.made.iter().filter(kept).max_by_key(|s| s.told.len());
    let whole = |n: usize| last && n + 1 == told.len();
    let none = Made(Vec::new());
    let (mut mask, mut begun, mut seen, from) = match step {
        Some(s) => (
            s.mask.clone(),
            s.begun.clone(),
            s.seen.clone(),
            s.told.len(),
        ),
        None => {
            let to = (&none, whole(0));
            let (mask, begun, seen) = opened(sight, views, key, told[0], to, frame, tuning, run)?;
            (mask, begun, seen, 1)
        }
    };
    for n in from..told.len() {
        let (at_click, adds) = point(&told[n]).expect("a box is an object's first");
        // With nothing in the mask, what was asked having had no answer or
        // all of it taken off, there is no size to go by: it begins here.
        if adds && mask.area() == 0.0 {
            let to = (&none, whole(n));
            (mask, begun, seen) = opened(sight, views, key, told[n], to, frame, tuning, run)?;
            continue;
        }
        let has = mask.at(at_click[0], at_click[1]);
        let firm = match adds {
            true if has >= FULL => continue,
            true if has >= 0.5 => FULL,
            false if has < EMPTY => continue,
            false if has < 0.5 => EMPTY,
            _ => 0.5,
        };
        let click = Click {
            at: at_click,
            adds,
            firm,
        };
        let told = &told[..=n];
        let of = (&mask, &begun);
        match changed(sight, views, key, of, told, click, frame, tuning, run)? {
            Change::Part(part) | Change::Missing(part) if !adds => mask.less(&part),
            Change::Part(part) => mask.0.push(part),
            Change::Missing(sams) => {
                let to = (&mask.0[..], whole(n));
                let edged = edged(sight, &sams, Some(at_click), to, frame, run)?;
                mask.0.push(edged.unwrap_or_else(|| sams.clone()));
                begun.with(sams, at_click);
            }
            Change::Another(answer) => {
                let to = (&mask, whole(n));
                let one = told[n];
                let (more, thing, its) =
                    clicked(sight, views, key, one, answer, to, frame, tuning, run)?;
                mask.0.extend(more.0);
                begun.and(thing);
                seen = its;
            }
            Change::Nothing => run.unheeded += 1,
        }
    }
    run.crops.extend(&begun.at);
    let pieces = mask.0.clone();
    // One whose matte failed on the way is neither: some of it has a finer
    // edge and some has not.
    if (from < told.len() || told.len() == 1) && sight.has_matte() == fine {
        views.made.retain(|s| s.told != told || s.fine != fine);
        while views.made.len() >= STEPS {
            views.made.pop_front();
        }
        views.made.push_back(Step {
            told,
            frame,
            tuning: *tuning,
            fine,
            mask,
            begun,
            seen: seen.clone(),
        });
    }
    found.seen = Some(seen);
    Ok(pieces)
}

/// A mask begun: what is drawn of it, the same with SAM's edge and the
/// view it was found in, and what the model said there.
type Thing = (Made, Begun, (Rgb8, Mask));

/// The mask of an object's first prompt. `to` is the mask it is put to, and
/// whether nothing is made after it ([`Sight::so_far`]).
// The run's own state beside what it is asked.
#[allow(clippy::too_many_arguments)]
fn opened<S: Sight>(
    sight: &mut S,
    views: &mut Views<S::Embedding>,
    key: u64,
    first: Prompt,
    to: (&Made, bool),
    frame: (usize, usize),
    tuning: &Tuning,
    run: &mut Report,
) -> Result<Thing> {
    match first {
        Prompt::Box { x0, y0, x1, y1 } => {
            let at = crop([x0, y0, x1, y1], frame, tuning);
            let answer = look(sight, views, key, at, &[first], frame, None, tuning, run)?;
            finished(sight, views, key, (at, answer), to, frame, tuning, run)
        }
        Prompt::Point { .. } => {
            let whole = look(sight, views, key, None, &[first], frame, None, tuning, run)?;
            clicked(sight, views, key, first, whole, to, frame, tuning, run)
        }
    }
}

/// The mask of a click found on the whole frame, looked at closer where it
/// is small there.
// The run's own state beside what it is of.
#[allow(clippy::too_many_arguments)]
fn clicked<S: Sight>(
    sight: &mut S,
    views: &mut Views<S::Embedding>,
    key: u64,
    click: Prompt,
    whole: Answer,
    to: (&Made, bool),
    frame: (usize, usize),
    tuning: &Tuning,
    run: &mut Report,
) -> Result<Thing> {
    let near = if held(&whole.logits) < tuning.click_crop_area {
        closer(sight, views, key, click, None, whole, frame, tuning, run)?
    } else {
        (None, whole)
    };
    finished(sight, views, key, near, to, frame, tuning, run)
}

/// The mask of an answer, with its edge.
// The run's own state beside what it is of.
#[allow(clippy::too_many_arguments)]
fn finished<S: Sight>(
    sight: &mut S,
    views: &mut Views<S::Embedding>,
    key: u64,
    (at, answer): (Option<Rect>, Answer),
    to: (&Made, bool),
    frame: (usize, usize),
    tuning: &Tuning,
    run: &mut Report,
) -> Result<Thing> {
    let (sams, seen) = refined(sight, views, key, at, &answer, frame, tuning, run)?;
    let edged = edged(sight, &sams, None, (&to.0.0, to.1), frame, run)?;
    let mask = Made(vec![edged.unwrap_or_else(|| sams.clone())]);
    let begun = Begun {
        sams: Made(vec![sams]),
        at: vec![at],
        later: vec![false],
    };
    Ok((mask, begun, seen))
}

/// The last click of `told` by itself, as one that adds, and those of the
/// other kind before it as ones that take away.
fn alone(told: &[Prompt], click: Click) -> Vec<Prompt> {
    let under = |[x, y]: [f32; 2], positive| Prompt::Point { x, y, positive };
    let mut asked = vec![under(click.at, true)];
    asked.extend(other(told, click).map(|k| under(k, false)));
    asked
}

/// Where the clicks before the last of `told` are that are of the other
/// kind.
fn other(told: &[Prompt], click: Click) -> impl Iterator<Item = [f32; 2]> {
    let before = &told[..told.len() - 1];
    let points = before.iter().filter_map(point);
    points.filter(move |k| k.1 != click.adds).map(|k| k.0)
}

/// The answers to the last click of `told` by itself on the whole frame, as
/// a first click is asked: those it is in, without what was taken away.
// The run's own state beside what it is asked.
#[allow(clippy::too_many_arguments)]
fn anew<S: Sight>(
    sight: &mut S,
    views: &mut Views<S::Embedding>,
    key: u64,
    told: &[Prompt],
    click: Click,
    frame: (usize, usize),
    run: &mut Report,
) -> Result<Vec<Answer>> {
    let on = whole_of(frame);
    let view = views.of(key, None, sight, run)?;
    let t = Instant::now();
    let mut answers = sight.answers(&view.embedding, &place(&alone(told, click), on))?;
    run.decodes += 1;
    run.decode += t.elapsed().as_secs_f64();
    let holds = |a: &Answer, k| cell(on, MASK, MASK, k).is_some_and(|k| a.logits[k] > 0.0);
    answers.retain(|a| holds(a, click.at) && !other(told, click).any(|k| holds(a, k)));
    Ok(answers)
}

/// Whether the place `here` of a view over `on` goes on past a side of it
/// that is not the frame's.
fn is_cut(here: &[bool], on: Rect, frame: (usize, usize)) -> bool {
    let b = bounds(on);
    let ends = |k: usize| {
        let (x, y) = (k % MASK, k / MASK);
        (x == 0 && b[0] > 0.0)
            || (y == 0 && b[1] > 0.0)
            || (x == MASK - 1 && b[2] < frame.0 as f32)
            || (y == MASK - 1 && b[3] < frame.1 as f32)
    };
    here.iter().enumerate().any(|(k, h)| *h && ends(k))
}

/// Of `answers` over the whole frame the best rated for a thing beside the
/// mask, larger than the first of `than`, in the mask's areas, and rated no
/// more than [`LESS`] below the second. What has the mask in it as well is
/// often rated higher, the person for the trousers after the shirt.
fn beside(
    answers: &[Answer],
    mask: &Made,
    than: (f32, f32),
    frame: (usize, usize),
) -> Option<Answer> {
    let had = over(whole_of(frame), MASK, MASK, |x, y| mask.at(x, y) >= 0.5);
    let area = count(&had);
    let top = answers.iter().map(|a| a.score).fold(f32::MIN, f32::max);
    let is = |a: &&Answer| {
        let on = || a.logits.iter().zip(&had).filter(|(l, _)| **l > 0.0);
        a.score >= (than.1 - LESS).max(top - FAR)
            && on().count() as f32 > than.0 * area
            && on().filter(|(_, h)| **h).count() as f32 <= BESIDE * area
    };
    let rated = |a: &&Answer, b: &&Answer| a.score.total_cmp(&b.score);
    answers.iter().filter(is).max_by(rated).cloned()
}

/// The thing beside the mask that a click is on, of `own` ([`anew`]), rather
/// than the piece found for it: its answer over a view, and its size in the
/// mask's areas. Where SAM is sure of the piece, there or on the whole frame,
/// that is only what is like it in that view: a wire is not the sky about it.
/// And where the view cuts it off, what is like it is looked at first.
fn instead(
    own: &[Answer],
    mask: &Made,
    (piece, on, size): (&Answer, Rect, f32),
    frame: (usize, usize),
    tuning: &Tuning,
) -> Option<Answer> {
    let is_like = |a: &&Answer| {
        let there = under(&a.logits, on, whole_of(frame));
        overlap(&there, &piece.logits) >= tuning.agree
    };
    let like: Vec<Answer> = own.iter().filter(is_like).cloned().collect();
    let here: Vec<bool> = piece.logits.iter().map(|l| *l > 0.0).collect();
    let sure = piece.score >= SURE || like.iter().any(|a| a.score >= SURE);
    let same = (sure || is_cut(&here, on, frame))
        .then(|| beside(&like, mask, (0.5 * size, 0.0), frame))
        .flatten();
    match same {
        None if !sure => beside(own, mask, (0.5 * size, piece.score), frame),
        same => same,
    }
}

/// The place the last click of `told` changes: a hole it fills, or all of
/// what a later click put in there; else what the edge took off SAM's mask
/// there, or put on it; else what is in the answer to the prompts together,
/// as far as that is modest; else what is found under the click by itself, a
/// small thing; else what is of the click's color about it; else the least
/// the model had, up to [`MOST`].
///
/// A click that adds, among clicks alone, may be on a thing of its own, one
/// [`beside`] the mask. That goes before a piece SAM is not [`SURE`] of or
/// the view cuts off, and before the least there was, as [`instead`] has it:
/// in a large picture the view about the click shows it a fold of a coat and
/// not the coat. Where all was too large and nothing is beside the mask, it
/// is what a first click there would have, the mask in it.
// The run's own state beside what it is asked; one caller.
#[allow(clippy::too_many_arguments)]
fn changed<S: Sight>(
    sight: &mut S,
    views: &mut Views<S::Embedding>,
    key: u64,
    (mask, begun): (&Made, &Begun),
    told: &[Prompt],
    click: Click,
    frame: (usize, usize),
    tuning: &Tuning,
    run: &mut Report,
) -> Result<Change> {
    let Click { at: c, adds, .. } = click;
    let (area, sams) = (mask.area(), &begun.sams);
    if adds && let Some(p) = hole(mask, sams, click, area) {
        return Ok(Change::Part(p));
    }
    if !adds
        && let Some(p) = begun.put_in(click, mask, frame)
        && taken(&p, mask) <= MOST_CUT * area
    {
        return Ok(Change::Part(p));
    }
    let about = begun.about(c);
    if (sams.at(c[0], c[1]) >= 0.5) == adds
        && let Some(i) = about
    {
        let mut part = sams.0[i].clone();
        if !adds {
            let (w, h) = (part.mask.width, part.mask.height);
            part.mask.data = over(part.rect, w, h, |x, y| 1.0 - sams.at(x, y));
        }
        // One put in by a click may come back where it could be taken off.
        let with = |p: &Piece| match adds && begun.later[i] {
            true => area + size(p),
            false => area,
        };
        if let Some(p) = held_to(part, mask, click).filter(|p| size(p) <= MOST_CUT * with(p)) {
            return Ok(Change::Part(p));
        }
    }
    let at = about.and_then(|i| begun.at[i]);
    let near = crop([c[0], c[1], c[0], c[1]], frame, tuning).filter(|r| at != Some(*r));
    let alone = alone(told, click);
    let boxed = point(&told[0]).is_none();
    // A box says how much is meant, and what takes away begins nothing.
    let begins = adds && !boxed;
    let (most_together, most_alone) = match (adds, boxed) {
        (true, true) => (MOST_BOXED, MOST_ALONE),
        (true, false) => (MOST_LOOSE, MOST_ALONE),
        (false, _) => (MOST_TOLD_OFF, MOST_OFF),
    };
    let together = [(at, told, adds, most_together)];
    let mut by_itself = vec![(at, &alone[..], true, most_alone)];
    by_itself.extend(near.map(|near| (Some(near), &alone[..], true, most_alone)));
    let mut least: Option<(f32, Option<Rect>, Answer)> = None;
    let mut own: Option<Vec<Answer>> = None;
    let mut larger = false;
    for asked in [&together[..], &by_itself] {
        let mut best: Option<(Option<Rect>, Answer, f32, bool)> = None;
        for &(at, asked, holds, most) in asked {
            let on = at.unwrap_or(whole_of(frame));
            let had = over(on, MASK, MASK, |x, y| mask.at(x, y));
            let k = cell(on, MASK, MASK, c).expect("the click is in the view");
            let each = on.width() as f32 * on.height() as f32 / (MASK * MASK) as f32;
            let view = views.of(key, at, sight, run)?;
            let t = Instant::now();
            let answers = sight.answers(&view.embedding, &place(asked, on))?;
            run.decodes += 1;
            run.decode += t.elapsed().as_secs_f64();
            for mut a in answers {
                let changes = a.logits.iter().zip(&had);
                let changes: Vec<bool> = changes
                    .map(|(l, h)| (*l > 0.0) == holds && click.changes(*h))
                    .collect();
                if !changes[k] {
                    continue;
                }
                let here = place_of(&changes, MASK, k);
                let hit = |k| cell(on, MASK, MASK, k).is_some_and(|k| here[k]);
                if other(told, click).any(hit) {
                    continue;
                }
                let sign = if holds { 1.0 } else { -1.0 };
                for (l, h) in a.logits.iter_mut().zip(&here) {
                    *l = if *h { *l * sign } else { (*l * sign).min(-OUT) };
                }
                let size = count(&here) * each / area;
                // What a view cuts off is larger than it looks there.
                let cut = begins && is_cut(&here, on, frame);
                if size > most {
                    larger |= cut || size > MOST;
                    if (adds || !holds) && size <= MOST && least.as_ref().is_none_or(|l| size < l.0)
                    {
                        least = Some((size, at, a));
                    }
                } else if best.as_ref().is_none_or(|b| a.score > b.1.score) {
                    let whole = !cut && a.score >= SURE;
                    best = Some((at, a, size, whole));
                }
            }
        }
        let Some((at, answer, size, whole)) = best else {
            continue;
        };
        if !whole && begins {
            if own.is_none() {
                own = Some(anew(sight, views, key, told, click, frame, run)?);
            }
            let own = own.as_deref().expect("asked");
            let on = at.unwrap_or(whole_of(frame));
            if let Some(a) = instead(own, mask, (&answer, on, size), frame, tuning) {
                return Ok(Change::Another(a));
            }
        }
        if let Some(p) = drawn(
            sight, views, key, mask, click, at, answer, frame, tuning, run,
        )? {
            return Ok(Change::Missing(p));
        }
    }
    let at = near.or(at);
    let guide = &views.of(key, at, sight, run)?.guide;
    if let Some(p) = alike(guide, at.unwrap_or(whole_of(frame)), mask, click, area) {
        return Ok(Change::Part(p));
    }
    let mut whole = None;
    if larger && begins {
        let own = match own {
            Some(own) => own,
            None => anew(sight, views, key, told, click, frame, run)?,
        };
        let thing = match &least {
            Some((size, at, a)) => {
                let on = at.unwrap_or(whole_of(frame));
                instead(&own, mask, (a, on, *size), frame, tuning)
            }
            None => beside(&own, mask, (MOST, 0.0), frame),
        };
        if let Some(a) = thing {
            return Ok(Change::Another(a));
        }
        let asked = place(&told[told.len() - 1..], whole_of(frame));
        whole = best(&own, &asked, None, tuning.near).cloned();
    }
    if let Some((_, at, answer)) = least
        && let Some(p) = drawn(
            sight, views, key, mask, click, at, answer, frame, tuning, run,
        )?
    {
        return Ok(Change::Missing(p));
    }
    Ok(whole.map_or(Change::Nothing, Change::Another))
}

/// The answer over `at` for the place a click changes, looked at closer
/// and as a mask of it; where the click falls out of it there, as it was
/// found, and then as the model has it, held to no edge.
// The run's own state beside what it is of.
#[allow(clippy::too_many_arguments)]
fn drawn<S: Sight>(
    sight: &mut S,
    views: &mut Views<S::Embedding>,
    key: u64,
    mask: &Made,
    click: Click,
    at: Option<Rect>,
    answer: Answer,
    frame: (usize, usize),
    tuning: &Tuning,
    run: &mut Report,
) -> Result<Option<Piece>> {
    let [x, y] = click.at;
    let positive = true;
    let found = Prompt::Point { x, y, positive };
    let was = answer.clone();
    let near = closer(sight, views, key, found, at, answer, frame, tuning, run)?;
    for (at, answer) in [near, (at, was)] {
        let (piece, (_, said)) = refined(sight, views, key, at, &answer, frame, tuning, run)?;
        let raw = Piece {
            rect: piece.rect,
            mask: said,
        };
        for part in [piece, raw] {
            if let Some(p) = held_to(part, mask, click) {
                return Ok(Some(p));
            }
        }
    }
    Ok(None)
}

/// The hole in the mask that a click that adds is in, to be filled: a
/// speck, or one the click is in the middle of, or that SAM had.
fn hole(mask: &Made, sams: &Made, click: Click, area: f32) -> Option<Piece> {
    let here = mask.0.iter().map(|p| p.rect);
    let here = here.filter(|r| within(bounds(*r), click.at[0], click.at[1]));
    let rect = here.max_by_key(|r| r.width() * r.height())?;
    let long = rect.width().max(rect.height()) as f32;
    let to = |v: usize| ((v as f32 * GUIDE_SIDE as f32 / long).round() as usize).max(1);
    let (w, h) = (to(rect.width()), to(rect.height()));
    let had = over(rect, w, h, |x, y| mask.at(x, y));
    let out: Vec<bool> = had.iter().map(|v| click.changes(*v)).collect();
    let k = cell(rect, w, h, click.at)?;
    let mut here = place_of(&out, w, k);
    let open = (0..w).any(|x| here[x] || here[(h - 1) * w + x])
        || (0..h).any(|y| here[y * w] || here[y * w + w - 1]);
    let each = rect.width() as f32 * rect.height() as f32 / (w * h) as f32;
    let size = count(&here) * each / area;
    if open || size > MOST_CUT {
        return None;
    }
    let of_sams = over(rect, w, h, |x, y| sams.at(x, y));
    let held = of_sams.iter().zip(&here).filter(|(_, h)| **h);
    if held.map(|(v, _)| *v).sum::<f32>() < 0.5 * count(&here) {
        let deep = cells_to(&here.iter().map(|v| !v).collect::<Vec<_>>(), w, h);
        let middle = deep.iter().copied().fold(0.0, f32::max);
        if size > SPECK_HOLE && deep[k] < MIDDLE * middle {
            return None;
        }
        // Two holes that touch are two.
        let neck = NECK * deep[k];
        let wide: Vec<bool> = deep.iter().map(|d| *d > neck).collect();
        let back = cells_to(&place_of(&wide, w, k), w, h);
        for (h, d) in here.iter_mut().zip(back) {
            *h &= d <= neck + 1.5;
        }
    }
    // On into the mask, for no seam between the two.
    let part = here.iter().zip(&had);
    let part = part.map(|(h, v)| f32::from(*h || !click.changes(*v)));
    let part = Mask::new(w, h, part.collect());
    held_to(Piece { rect, mask: part }, mask, click)
}

/// What is about a click and of its color on `guide`, which shows `rect`,
/// no wider than a small part of the mask; none where the color goes on
/// past that, as the sky beside a wire does.
fn alike(guide: &Rgb8, rect: Rect, mask: &Made, click: Click, area: f32) -> Option<Piece> {
    let (w, h) = (guide.width, guide.height);
    let lab = oklab(guide);
    let own = lab[cell(rect, w, h, click.at)?];
    let pixel = rect.width() as f32 / w as f32;
    let far = (area.sqrt() * ABOUT).max(4.0 * pixel);
    let off = over(rect, w, h, |x, y| {
        (x - click.at[0]).hypot(y - click.at[1]) / far
    });
    let part = lab.iter().zip(&off).map(|(v, off)| {
        let apart = (0..3).map(|k| (v[k] - own[k]).powi(2)).sum::<f32>().sqrt();
        let color = 1.0 - ((apart - LIKE.0) / (LIKE.1 - LIKE.0)).clamp(0.0, 1.0);
        if *off <= 1.0 { color } else { 0.0 }
    });
    let mask_of = Mask::new(w, h, part.collect());
    let part = held_to(
        Piece {
            rect,
            mask: mask_of,
        },
        mask,
        click,
    )?;
    let mut past = part.mask.data.iter().zip(&off);
    (!past.any(|(v, off)| *v >= 0.5 && *off > 0.75)).then_some(part)
}

/// How much of the mask `part` takes off: its soft edge is wider than what
/// the mask has there.
fn taken(part: &Piece, mask: &Made) -> f32 {
    let mut part = part.clone();
    let had = over(part.rect, part.mask.width, part.mask.height, |x, y| {
        mask.at(x, y)
    });
    for (v, h) in part.mask.data.iter_mut().zip(had) {
        *v = v.min(h);
    }
    size(&part)
}

/// `part` with nothing but the connected place of it the click would
/// change, and that place's soft edge; none where the click is not in it.
fn held_to(mut part: Piece, mask: &Made, click: Click) -> Option<Piece> {
    let (w, h) = (part.mask.width, part.mask.height);
    let k = cell(part.rect, w, h, click.at)?;
    let had = over(part.rect, w, h, |x, y| mask.at(x, y));
    let on: Vec<bool> = part
        .mask
        .data
        .iter()
        .zip(&had)
        .map(|(p, h)| *p >= 0.5 && click.changes(*h))
        .collect();
    if !on[k] {
        return None;
    }
    let soft = (w.max(h) as f32 / 200.0).max(2.0);
    let off = cells_to(&place_of(&on, w, k), w, h);
    for (v, d) in part.mask.data.iter_mut().zip(off) {
        *v *= 1.0 - ((d - soft) / soft).clamp(0.0, 1.0);
    }
    Some(part)
}

#[cfg(test)]
mod tests;
