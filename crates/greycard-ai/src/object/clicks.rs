//! An object made a prompt at a time.
//!
//! The first prompt, a box or a click that adds, says what the object is.
//! Each click after it changes the one place it is in and nothing else:
//! round a click that adds, what of an answer the mask has not got; round
//! one that takes away, what of it the mask has.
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
/// each click that adds puts up to 11 more on it.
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
    /// The first prompt's mask with SAM's edge, and the view it was in.
    sams: Piece,
    at: Option<Rect>,
    seen: (Rgb8, Mask),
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
fn value(piece: &Piece, x: f32, y: f32) -> f32 {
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
/// given; none where nothing in them adds.
pub(super) fn made<S: Sight>(
    sight: &mut S,
    views: &mut Views<S::Embedding>,
    key: u64,
    object: &[Prompt],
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
    let last = views.made.iter().filter(kept).max_by_key(|s| s.told.len());
    let (mut mask, mut sams, mut at, mut seen, from) = match last {
        Some(s) => (
            s.mask.clone(),
            s.sams.clone(),
            s.at,
            s.seen.clone(),
            s.told.len(),
        ),
        None => {
            let (mask, sams, at, seen) = begun(sight, views, key, told[0], frame, tuning, run)?;
            (mask, sams, at, seen, 1)
        }
    };
    run.crops.push(at);
    for n in from..told.len() {
        let (at_click, adds) = point(&told[n]).expect("a box is an object's first");
        // With nothing in the mask, what was asked having had no answer or
        // all of it taken off, there is no size to go by: it begins here.
        if adds && mask.area() == 0.0 {
            (mask, sams, at, seen) = begun(sight, views, key, told[n], frame, tuning, run)?;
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
        let part = changed(
            sight,
            views,
            key,
            (&mask, &sams, at),
            &told[..=n],
            click,
            frame,
            tuning,
            run,
        )?;
        match part {
            Some(part) if adds => mask.0.push(part),
            Some(part) => mask.less(&part),
            None => run.unheeded += 1,
        }
    }
    let pieces = mask.0.clone();
    // One whose matte failed is not kept as one that had it.
    if from < told.len() || told.len() == 1 {
        views.made.retain(|s| s.told != told || s.fine != fine);
        while views.made.len() >= STEPS {
            views.made.pop_front();
        }
        views.made.push_back(Step {
            told,
            frame,
            tuning: *tuning,
            fine: sight.has_matte(),
            mask,
            sams,
            at,
            seen: seen.clone(),
        });
    }
    found.seen = Some(seen);
    Ok(pieces)
}

/// The mask of an object's first prompt, with SAM's edge as well, and the
/// view it was found in.
#[allow(clippy::type_complexity)]
fn begun<S: Sight>(
    sight: &mut S,
    views: &mut Views<S::Embedding>,
    key: u64,
    first: Prompt,
    frame: (usize, usize),
    tuning: &Tuning,
    run: &mut Report,
) -> Result<(Made, Piece, Option<Rect>, (Rgb8, Mask))> {
    let (at, answer) = match first {
        Prompt::Box { x0, y0, x1, y1 } => {
            let at = crop([x0, y0, x1, y1], frame, tuning);
            let answer = look(sight, views, key, at, &[first], frame, None, tuning, run)?;
            (at, answer)
        }
        Prompt::Point { .. } => {
            let whole = look(sight, views, key, None, &[first], frame, None, tuning, run)?;
            if held(&whole.logits) < tuning.click_crop_area {
                closer(sight, views, key, first, None, whole, frame, tuning, run)?
            } else {
                (None, whole)
            }
        }
    };
    let (sams, seen) = refined(sight, views, key, at, &answer, frame, tuning, run)?;
    let edged = edged(sight, &sams, frame, run)?;
    let mask = Made(vec![edged.unwrap_or_else(|| sams.clone())]);
    Ok((mask, sams, at, seen))
}

/// The place the last click of `told` changes: a hole it fills; else what
/// the edge took off SAM's mask there, or put on it; else what is in the
/// answer to the prompts together, as far as that is modest; else what is
/// found under the click by itself, a small thing; else what is of the
/// click's color about it; else the least the model had for it, up to
/// [`MOST`].
// The run's own state beside what it is asked; one caller.
#[allow(clippy::too_many_arguments)]
fn changed<S: Sight>(
    sight: &mut S,
    views: &mut Views<S::Embedding>,
    key: u64,
    (mask, sams, at): (&Made, &Piece, Option<Rect>),
    told: &[Prompt],
    click: Click,
    frame: (usize, usize),
    tuning: &Tuning,
    run: &mut Report,
) -> Result<Option<Piece>> {
    let Click { at: c, adds, .. } = click;
    let area = mask.area();
    if adds && let Some(p) = hole(mask, sams, click, area) {
        return Ok(Some(p));
    }
    if (value(sams, c[0], c[1]) >= 0.5) == adds {
        let mut part = sams.clone();
        if !adds {
            part.mask.data.iter_mut().for_each(|v| *v = 1.0 - *v);
        }
        if let Some(p) = held_to(part, mask, click).filter(|p| size(p) <= MOST_CUT * area) {
            return Ok(Some(p));
        }
    }
    let at = at.filter(|r| within(bounds(*r), c[0], c[1]));
    let near = crop([c[0], c[1], c[0], c[1]], frame, tuning).filter(|r| at != Some(*r));
    // The click as one that adds, and the clicks of the other kind as
    // ones that take away.
    let under = |[x, y]: [f32; 2], positive| Prompt::Point { x, y, positive };
    let before = &told[..told.len() - 1];
    let other = || before.iter().filter_map(point).filter(|k| k.1 != adds);
    let mut alone = vec![under(c, true)];
    alone.extend(other().map(|(k, _)| under(k, false)));
    let boxed = point(&told[0]).is_none();
    let (most_together, most_alone) = match (adds, boxed) {
        (true, true) => (MOST_BOXED, MOST_ALONE),
        (true, false) => (MOST_LOOSE, MOST_ALONE),
        (false, _) => (MOST_TOLD_OFF, MOST_OFF),
    };
    let together = [(at, told, adds, most_together)];
    let mut by_itself = vec![(at, &alone[..], true, most_alone)];
    by_itself.extend(near.map(|near| (Some(near), &alone[..], true, most_alone)));
    let mut least: Option<(f32, Option<Rect>, Answer)> = None;
    for asked in [&together[..], &by_itself] {
        let mut best: Option<(Option<Rect>, Answer)> = None;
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
                let hit = |(k, _)| cell(on, MASK, MASK, k).is_some_and(|k| here[k]);
                if other().any(hit) {
                    continue;
                }
                let sign = if holds { 1.0 } else { -1.0 };
                for (l, h) in a.logits.iter_mut().zip(&here) {
                    *l = if *h { *l * sign } else { (*l * sign).min(-OUT) };
                }
                let size = count(&here) * each / area;
                if size > most {
                    if (adds || !holds) && size <= MOST && least.as_ref().is_none_or(|l| size < l.0)
                    {
                        least = Some((size, at, a));
                    }
                } else if best.as_ref().is_none_or(|b| a.score > b.1.score) {
                    best = Some((at, a));
                }
            }
        }
        if let Some((at, answer)) = best
            && let Some(p) = drawn(
                sight, views, key, mask, click, at, answer, frame, tuning, run,
            )?
        {
            return Ok(Some(p));
        }
    }
    let at = near.or(at);
    let guide = &views.of(key, at, sight, run)?.guide;
    let part = alike(guide, at.unwrap_or(whole_of(frame)), mask, click, area);
    match (part, least) {
        (None, Some((_, at, answer))) => drawn(
            sight, views, key, mask, click, at, answer, frame, tuning, run,
        ),
        (part, _) => Ok(part),
    }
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
fn hole(mask: &Made, sams: &Piece, click: Click, area: f32) -> Option<Piece> {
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
    let of_sams = over(rect, w, h, |x, y| value(sams, x, y));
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
