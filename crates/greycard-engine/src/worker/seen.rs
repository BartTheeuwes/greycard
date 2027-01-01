//! What the window shows of the open frame, and a develop's first
//! round sharpened only as far as that shows.
//!
//! The capture sharpen's iterations over the whole frame are
//! most of a Clarity or a Dehaze move on a large frame. The window's
//! develop sharpens first only the tiles on screen, at the iterations
//! its zoom can see (`greycard_core::develop::sharpen::Part` and
//! `iterations_seen_at`), and delivers that; the round after it, the
//! settle, sharpens the whole frame and delivers again, giving way to
//! a newer develop between its submissions. The picture at rest is the
//! whole develop's to the bit, and a tile on screen at 1:1 or closer
//! is that picture's already while a slider moves. A view moved before
//! the settle lands is drawn from the first round's picture until it
//! does, unless it needs more iterations than that ran (a zoom in),
//! which has a first round of its own ([`Quick::wants_more`]); a save
//! waiting on the settle has it made before the frame is left or the
//! editor closes.

use greycard_core::develop::sharpen::{self, Part};
use greycard_edit::Edit;

use crate::stages::{Stage, Step, Steps};
use crate::walk::Place;

/// What the window shows of the open frame's developed picture.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Seen {
    /// The rectangle on screen as fractions of the picture's width and
    /// height, at the turn the window draws it: left, top, right, and
    /// bottom.
    pub rect: [f32; 4],
    /// View pixels a picture pixel, physical pixels.
    pub zoom: f32,
}

/// How far past what is on screen the part reaches, picture pixels,
/// besides a view pixel's footprint: the view's minify reads about a
/// pixel past it, the output sharpen and the peaking a few more.
const MARGIN: f32 = 32.0;

/// Whether the first round of a develop of `edit` may sharpen only what
/// is seen. Not with a fill to make, whose rounds after the first walk
/// it again and say how far they have got: those rounds sharpen the
/// whole frame as they always have.
pub(super) fn may_quicken(edit: &Edit) -> bool {
    // Nor with a film after the sharpen: its passes spread across the
    // frame (the couplers reach a fifth of its long edge), so a part
    // sharpened would print the unsharpened rest into the tiles on
    // screen too, and only a second whole print, in a settle, would
    // put it right. Where the device prints the film whole in the drag
    // no settle follows at all; where the CPU makes the quick print,
    // the settle prints the whole frame once, sharpened whole.
    edit.highlight_fill.is_none()
        && edit.retouch.patches.iter().all(|p| p.method.sourced())
        && !edit.film.acts()
}

/// What a first round sharpened of a picture of `size` whose point
/// spread is `sigma`: the tiles of `part` (every tile for none) at
/// `iterations` of the `full` the edit asks for.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Quick {
    pub size: (usize, usize),
    pub sigma: f32,
    pub full: usize,
    pub part: Option<Part>,
    pub iterations: usize,
}

impl Quick {
    /// The tiles and the iterations `seen` needs of the same picture.
    fn needs(&self, seen: &Seen) -> (Option<Part>, usize) {
        let (w, h) = self.size;
        let part = part_of(seen, self.size).filter(|p| !p.covers(w, h, sharpen::tile_for(h)));
        let iterations = sharpen::iterations_seen_at(seen.zoom, self.sigma, self.full);
        (part, iterations)
    }

    /// Whether `seen` needs more iterations than this sharpened (a zoom
    /// in past them) over a part of the picture, which a first round of
    /// its own is made for. A view of every tile (enlarging a window at
    /// a fit view, a zoom below where the view covers the picture) does
    /// not: that round would be the whole sharpen, which the settle is.
    /// Nor does a view of tiles this did not sharpen at no more
    /// iterations (a pan, a zoom out): the settle covers it. Each such round runs
    /// more iterations than the last, never more than the edit's, so a
    /// move has no more of them than there are counts from the floor to
    /// the edit's (`iterations_seen_at` gives eight to the edit's
    /// count), and in practice one or two. Such a round that would run
    /// [`MOST_OF_THE_WORK`] or more is the whole sharpen instead
    /// ([`quickened`] gives none), and no settle follows it.
    pub(super) fn wants_more(&self, seen: &Seen) -> bool {
        let (part, iterations) = self.needs(seen);
        part.is_some() && iterations > self.iterations
    }
}

impl Quick {
    /// What a round that sharpened the whole of a picture of `size`
    /// says, when it was quick for another reason (the film printed
    /// small, [`film_quickened`]): no part and no iterations short, so
    /// it never wants more ([`Quick::wants_more`]) and keeps nothing
    /// outside, and the settle after it makes the picture at rest.
    pub(super) fn whole(size: (usize, usize)) -> Self {
        Self {
            size,
            sigma: 0.0,
            full: 0,
            part: None,
            iterations: 0,
        }
    }
}

/// `steps` with its film printed at about the size `seen` shows a
/// picture of `size` at (`film::quick`); none when there is no film
/// or that would save too little.
pub(super) fn film_quickened(steps: &Steps, seen: &Seen, (w, h): (usize, usize)) -> Option<Steps> {
    let size = crate::film::quick(w, h, seen.zoom)?;
    let mut out = steps.clone();
    let mut any = false;
    for step in &mut out.steps {
        if let Step::Op(Stage::Film(film)) = step {
            film.size = Some(size);
            any = true;
        }
    }
    any.then_some(out)
}

/// Whether `steps` print a film that `plan` puts on the device `gpu`
/// and that the device would print at the frame's `size`, as far as is
/// known before the walk ([`crate::film::prints_on_device`]): then a
/// drag prints the frame's own, not [`film_quickened`]'s.
pub(super) fn film_on_device(
    steps: &Steps,
    plan: &[Place],
    gpu: Option<&greycard_gpu::Context>,
    size: (usize, usize),
) -> bool {
    let Some(ctx) = gpu else {
        return false;
    };
    steps
        .steps
        .iter()
        .zip(plan)
        .find_map(|(step, place)| match step {
            Step::Op(Stage::Film(film)) => Some((film, *place)),
            _ => None,
        })
        .is_some_and(|(film, place)| {
            place == Place::Gpu && crate::film::prints_on_device(ctx, film, size)
        })
}

/// The rectangle of the tiles `quick` sharpened, pixels of its picture:
/// left, top, right, bottom, the far ends exclusive; none for every tile.
pub(super) fn sharpened_rect(quick: &Quick) -> Option<[u32; 4]> {
    let part = quick.part?;
    let (w, h) = quick.size;
    let tile = sharpen::tile_for(h);
    let (cols, bands) = part.tiles(w, h, tile);
    let at = |v: usize, side: usize| (v * tile).min(side) as u32;
    Some([
        at(cols.start, w),
        at(bands.start, h),
        at(cols.end, w),
        at(bands.end, h),
    ])
}

/// `onto`, a first round's picture of the tiles `quick` sharpened, the
/// rest of it unsharpened, given `from`'s pixels outside those tiles:
/// the picture on screen before it, so a zoom in's round leaves what an
/// earlier round sharpened as it was. Neither is a picture at rest, so
/// what this composes is only ever shown, never kept. Nothing for
/// pictures of other sizes or a round of every tile.
pub(super) fn keep_outside(
    ctx: &greycard_gpu::Context,
    from: &greycard_gpu::wgpu::Texture,
    onto: &greycard_gpu::wgpu::Texture,
    quick: &Quick,
) {
    let (w, h) = (onto.width(), onto.height());
    let Some(rect) = sharpened_rect(quick) else {
        return;
    };
    if (from.width(), from.height()) != (w, h) || quick.size != (w as usize, h as usize) {
        return;
    }
    let mut encoder = ctx.device().create_command_encoder(&Default::default());
    for [l, t, r, b] in outside(rect, (w, h)) {
        let at = |texture| greycard_gpu::wgpu::TexelCopyTextureInfo {
            texture,
            mip_level: 0,
            origin: greycard_gpu::wgpu::Origin3d { x: l, y: t, z: 0 },
            aspect: greycard_gpu::wgpu::TextureAspect::All,
        };
        encoder.copy_texture_to_texture(
            at(from),
            at(onto),
            greycard_gpu::wgpu::Extent3d {
                width: r - l,
                height: b - t,
                depth_or_array_layers: 1,
            },
        );
    }
    ctx.queue().submit(Some(encoder.finish()));
}

/// The rectangles of a `w` by `h` picture outside `rect`: the rows above
/// and below it whole, and the two sides of it, none empty.
fn outside([x0, y0, x1, y1]: [u32; 4], (w, h): (u32, u32)) -> Vec<[u32; 4]> {
    [
        [0, 0, w, y0],
        [0, y1, w, h],
        [0, y0, x0, y1],
        [x1, y0, w, y1],
    ]
    .into_iter()
    .filter(|[l, t, r, b]| l < r && t < b)
    .collect()
}

/// The share of the whole sharpen's work a first round may run: one
/// that would run more is not made, and the develop sharpens the whole
/// frame in one round. The settle runs the whole sharpen again after
/// it, so such a round shows the first picture at most a fifth sooner
/// and the picture at rest about four fifths later. At a fit view a
/// sharpen of twenty iterations runs eight first (0.4), and is
/// quickened; one of ten runs eight (0.8), and is not.
const MOST_OF_THE_WORK: f64 = 0.8;

impl Quick {
    /// The share of the whole sharpen's work this round runs: its
    /// iterations of the full count, over its share of the tiles.
    fn share(&self) -> f64 {
        let (w, h) = self.size;
        let tile = sharpen::tile_for(h);
        let tiles = |p: &Part| {
            let (cols, bands) = p.tiles(w, h, tile);
            (cols.len() * bands.len()) as f64
        };
        let whole = Part {
            x0: 0,
            y0: 0,
            x1: w,
            y1: h,
        };
        let area = self
            .part
            .map_or(1.0, |p| tiles(&p) / tiles(&whole).max(1.0));
        // A sharpen of no iterations is never quickened: its round would
        // be the whole of nothing.
        if self.full == 0 {
            return 1.0;
        }
        self.iterations as f64 / self.full as f64 * area
    }
}

/// `steps` with its sharpen made the one `seen` needs of a picture of
/// `size` whose point spread measured `measured`: the tiles on screen,
/// at the iterations its zoom shows, and what that sharpens; none when
/// that is the whole sharpen, [`MOST_OF_THE_WORK`] or more of it, or
/// the list has none.
pub(super) fn quickened(
    steps: &Steps,
    seen: &Seen,
    size: (usize, usize),
    measured: Option<f32>,
) -> Option<(Steps, Quick)> {
    let mut quick = None;
    let mut out = steps.clone();
    for step in &mut out.steps {
        let Step::Op(Stage::Sharpen(options, _)) = step else {
            continue;
        };
        if options.part.is_some() {
            continue;
        }
        let sigma = options.sigma(measured);
        let mut q = Quick {
            size,
            sigma,
            full: options.iterations,
            part: None,
            iterations: options.iterations,
        };
        (q.part, q.iterations) = q.needs(seen);
        if q.share() >= MOST_OF_THE_WORK {
            continue;
        }
        let (part, iterations) = (q.part, q.iterations);
        options.iterations = iterations;
        options.part = part;
        quick = Some(q);
    }
    quick.map(|q| (out, q))
}

/// The part of a `size` picture `seen` shows, with the margin: none for
/// a rectangle that is not one.
pub(super) fn part_of(seen: &Seen, (w, h): (usize, usize)) -> Option<Part> {
    let [l, t, r, b] = seen.rect;
    if !(l.is_finite() && t.is_finite() && r.is_finite() && b.is_finite()) || r <= l || b <= t {
        return None;
    }
    let reach = MARGIN
        + if seen.zoom > 0.0 && seen.zoom.is_finite() {
            1.0 / seen.zoom
        } else {
            0.0
        };
    let at = |v: f32, side: usize| (v * side as f32).clamp(0.0, side as f32);
    let x0 = (at(l, w) - reach).max(0.0).floor() as usize;
    let y0 = (at(t, h) - reach).max(0.0).floor() as usize;
    let x1 = ((at(r, w) + reach).ceil() as usize).min(w);
    let y1 = ((at(b, h) + reach).ceil() as usize).min(h);
    Some(Part { x0, y0, x1, y1 })
}

#[cfg(test)]
mod tests {
    use super::*;
    use greycard_core::develop::sharpen::{Radius, SharpenOptions};

    use crate::stages::Delta;

    fn list(options: SharpenOptions) -> Steps {
        Steps {
            steps: vec![
                Step::Op(Stage::Dehaze(
                    greycard_core::develop::dehaze::DehazeOptions::new(0.3),
                )),
                Step::Op(Stage::Sharpen(options, Delta::No)),
            ],
            skipped: Vec::new(),
        }
    }

    /// The sharpen at twenty iterations, where a view's count moves
    /// furthest (at the default's ten, a view runs eight to ten).
    fn twenty() -> SharpenOptions {
        SharpenOptions {
            iterations: 20,
            ..Default::default()
        }
    }

    fn sharpen_of(steps: &Steps) -> SharpenOptions {
        steps
            .ops()
            .find_map(|s| match s {
                Stage::Sharpen(o, _) => Some(*o),
                _ => None,
            })
            .expect("a sharpen")
    }

    /// At 1:1 on part of a frame: the tiles on screen with the margin,
    /// every iteration; at a fit view: every tile, fewer iterations;
    /// at 1:1 over the whole of a small frame: the whole sharpen, and
    /// the list as it was. The rest of the list is untouched.
    #[test]
    fn a_view_sharpens_what_it_shows() {
        let size = (8256, 5504);
        let steps = list(twenty());
        let close = Seen {
            rect: [0.25, 0.5, 0.5, 0.75],
            zoom: 1.0,
        };
        let (quick, _) = quickened(&steps, &close, size, Some(0.74)).expect("a part");
        let o = sharpen_of(&quick);
        assert_eq!(o.iterations, 20);
        assert_eq!(
            o.part,
            Some(Part {
                x0: 2064 - 33,
                y0: 2752 - 33,
                x1: 4128 + 33,
                y1: 4128 + 33,
            })
        );
        assert_eq!(quick.steps[0], steps.steps[0]);
        let fit = Seen {
            rect: [0.0, 0.0, 1.0, 1.0],
            zoom: 0.26,
        };
        let o = sharpen_of(&quickened(&steps, &fit, size, Some(0.74)).expect("fewer").0);
        assert_eq!((o.iterations, o.part), (8, None));
        let all = Seen {
            rect: [0.0, 0.0, 1.0, 1.0],
            zoom: 1.0,
        };
        assert!(quickened(&steps, &all, (600, 400), Some(0.74)).is_none());
        // No sharpen, nothing to do.
        let none = Steps {
            steps: steps.steps[..1].to_vec(),
            skipped: Vec::new(),
        };
        assert!(quickened(&none, &close, size, None).is_none());
        // A rectangle that is not one is the whole frame's tiles.
        let odd = Seen {
            rect: [0.5, 0.5, 0.5, 0.9],
            zoom: 2.0,
        };
        assert!(quickened(&steps, &odd, size, None).is_none());
    }

    /// The point spread the iterations are read at: the edit's fixed
    /// one, the measured one, or the default.
    #[test]
    fn the_iterations_follow_the_point_spread() {
        let size = (8256, 5504);
        let fit = Seen {
            rect: [0.0, 0.0, 1.0, 1.0],
            zoom: 0.2,
        };
        let at = |options: SharpenOptions, measured| {
            sharpen_of(
                &quickened(&list(options), &fit, size, measured)
                    .expect("fewer")
                    .0,
            )
            .iterations
        };
        let wide = SharpenOptions {
            radius: Radius::Fixed(1.5),
            ..twenty()
        };
        assert_eq!(at(twenty(), Some(0.7)), 8);
        assert_eq!(at(twenty(), None), 8);
        assert!(at(wide, Some(0.7)) > 8);
    }

    /// A first round asks for another only for a view of part of the
    /// picture that needs more iterations than it ran: 1:1 needs every
    /// iteration after a fit view's eight, and a view further in still
    /// after a 0.4 view's; a view of the whole picture at 0.4 (a window
    /// made larger at a fit view) does not, the settle being its round;
    /// nor a pan past its tiles, a view inside them, or a zoom out.
    #[test]
    fn a_first_round_wants_more_only_for_more_iterations() {
        let size = (8256, 5504);
        let steps = list(twenty());
        let fit = Seen {
            rect: [0.0, 0.0, 1.0, 1.0],
            zoom: 0.26,
        };
        let close = Seen {
            rect: [0.25, 0.25, 0.5, 0.5],
            zoom: 1.0,
        };
        let (_, at_fit) = quickened(&steps, &fit, size, Some(0.74)).expect("fewer");
        assert_eq!(at_fit.iterations, 8);
        assert!(at_fit.wants_more(&close), "1:1 needs every iteration");
        assert!(!at_fit.wants_more(&fit));
        assert!(
            !at_fit.wants_more(&Seen { zoom: 0.15, ..fit }),
            "further out"
        );
        let larger = Seen { zoom: 0.4, ..fit };
        assert!(!at_fit.wants_more(&larger), "the whole picture: the settle");
        let nearer = Seen {
            rect: [0.2, 0.2, 0.8, 0.8],
            zoom: 0.4,
        };
        assert!(at_fit.wants_more(&nearer), "0.4 needs eleven");
        let (_, at_nearer) = quickened(&steps, &nearer, size, Some(0.74)).expect("fewer");
        assert_eq!(at_nearer.iterations, 11);
        assert!(at_nearer.wants_more(&close));
        let (_, at_close) = quickened(&steps, &close, size, Some(0.74)).expect("a part");
        let panned = Seen {
            rect: [0.5, 0.25, 0.75, 0.5],
            zoom: 1.0,
        };
        let inside = Seen {
            rect: [0.3, 0.3, 0.45, 0.45],
            zoom: 2.0,
        };
        for seen in [close, panned, inside, fit] {
            assert!(!at_close.wants_more(&seen), "{seen:?}");
        }
    }

    /// A first round that would run [`MOST_OF_THE_WORK`] or more of the
    /// whole sharpen is not made, and one under it is: at a fit view
    /// eight of ten iterations (0.8) is not, eight of eleven is; at 1:1,
    /// every iteration over nine tenths of the frame's tiles is not, over
    /// half of them is.
    #[test]
    fn a_first_round_of_most_of_the_work_is_not_made() {
        let size = (8256, 5504);
        let of = |iterations| {
            list(SharpenOptions {
                iterations,
                ..Default::default()
            })
        };
        let fit = Seen {
            rect: [0.0, 0.0, 1.0, 1.0],
            zoom: 0.26,
        };
        assert!(quickened(&of(10), &fit, size, Some(0.74)).is_none());
        let (_, q) = quickened(&of(11), &fit, size, Some(0.74)).expect("under");
        assert_eq!((q.iterations, q.full), (8, 11));
        let most = Seen {
            rect: [0.0, 0.0, 0.9, 1.0],
            zoom: 1.0,
        };
        assert!(quickened(&of(10), &most, size, Some(0.74)).is_none());
        let half = Seen {
            rect: [0.0, 0.0, 0.5, 1.0],
            zoom: 1.0,
        };
        let (_, q) = quickened(&of(10), &half, size, Some(0.74)).expect("under");
        assert_eq!(q.iterations, 10);
        assert!(q.part.is_some() && q.share() < MOST_OF_THE_WORK);
        // No iterations at all: nothing to quicken, at any view.
        for seen in [fit, half] {
            assert!(quickened(&of(0), &seen, size, Some(0.74)).is_none());
        }
    }

    /// What lies outside a rectangle: every pixel once, none inside.
    #[test]
    fn outside_a_rectangle_is_every_other_pixel_once() {
        let (w, h) = (40u32, 30u32);
        for rect in [
            [10, 5, 30, 20],
            [0, 0, 40, 30],
            [0, 0, 10, 30],
            [35, 25, 40, 30],
        ] {
            let mut seen = vec![0u8; (w * h) as usize];
            for [l, t, r, b] in outside(rect, (w, h)) {
                for y in t..b {
                    for x in l..r {
                        seen[(y * w + x) as usize] += 1;
                    }
                }
            }
            for y in 0..h {
                for x in 0..w {
                    let inside = x >= rect[0] && x < rect[2] && y >= rect[1] && y < rect[3];
                    assert_eq!(
                        seen[(y * w + x) as usize],
                        u8::from(!inside),
                        "{rect:?} {x},{y}"
                    );
                }
            }
        }
    }

    /// The film prints at the size a fit view shows, and the round
    /// that does says it is quick in a way that never wants more and
    /// keeps nothing outside, so the settle after it prints the frame's
    /// own; at 1:1, or with no film, the list is as it was.
    #[test]
    fn a_fit_view_prints_the_film_small() {
        let stage = crate::film::FilmStage {
            negative: "n".into(),
            paper: "p".into(),
            scene_stops: 0.0,
            print_stops: 0.0,
            scan: false,
            filter: Default::default(),
            format: greycard_edit::FilmFormat::default(),
            halation: 1.0,
            grain: 1.0,
            grain_color: None,
            one_color: false,
            size: None,
            reduced_by: 1,
        };
        let steps = Steps {
            steps: vec![
                Step::Keep(crate::stages::Keep::Developed),
                Step::Op(Stage::Film(stage)),
            ],
            skipped: Vec::new(),
        };
        let size = (6000, 4000);
        let fit = Seen {
            rect: [0.0, 0.0, 1.0, 1.0],
            zoom: 0.25,
        };
        let quick = film_quickened(&steps, &fit, size).expect("small");
        let Step::Op(Stage::Film(f)) = &quick.steps[1] else {
            panic!()
        };
        assert_eq!(f.size, Some((1500, 1000)));
        assert_eq!(quick.steps[0], steps.steps[0]);
        let close = Seen { zoom: 1.0, ..fit };
        assert!(film_quickened(&steps, &close, size).is_none());
        let none = Steps {
            steps: steps.steps[..1].to_vec(),
            skipped: Vec::new(),
        };
        assert!(film_quickened(&none, &fit, size).is_none());
        let whole = Quick::whole(size);
        assert!(!whole.wants_more(&close));
        assert!(sharpened_rect(&whole).is_none());
    }

    /// A fill to make keeps the whole sharpen in the first round.
    #[test]
    fn a_fill_keeps_the_whole_sharpen() {
        let mut edit = Edit::default();
        assert!(may_quicken(&edit));
        edit.retouch.patches.push(greycard_edit::retouch::Patch {
            method: greycard_edit::retouch::Method::Fill,
            ..Default::default()
        });
        assert!(!may_quicken(&edit));
        edit.retouch.patches[0].method = greycard_edit::retouch::Method::Heal;
        assert!(may_quicken(&edit));
        edit.highlight_fill = Some("x".into());
        assert!(!may_quicken(&edit));
    }
}
