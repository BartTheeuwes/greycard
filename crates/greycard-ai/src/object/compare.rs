//! The old Object mask and the new side by side, as pictures: for the
//! trial of the two (`GREYCARD_AI_COMPARE`, and the `object_compare`
//! example). Only pictures are made here; whoever asks writes them.
//! Goes with the old mask when the trial is over.

use crate::image::{Mask, Rgb8};
use crate::sam::Prompt;
use crate::sam3;

/// The longer side of a zoomed picture's panel.
const PANEL: usize = 900;
/// The gap between two panels.
const GAP: usize = 12;

/// Each picture by its file's name, with `preview` the whole picture as
/// the model sees it, `prompts` in fractions of it, and the two masks at
/// one size:
///
/// - `legacy_mask.png`, `new_mask.png`: the rasters.
/// - `legacy_zoom.png`, `new_zoom.png`: the rasters round the object.
/// - `legacy_overlay.png`, `new_overlay.png`: the mask in red over the
///   picture, with the boxes white, the clicks that add green, and those
///   that take away blue.
/// - `side_by_side.png`, round the object: the picture, the old overlay,
///   the new one, and the difference, red where only the old mask is and
///   cyan where only the new one is.
pub fn pictures(
    preview: &Rgb8,
    prompts: &[Prompt],
    legacy: &Mask,
    new: &Mask,
) -> Vec<(&'static str, Rgb8)> {
    let (w, h) = (new.width, new.height);
    let shown = sam3::resample(preview, w, h);
    let zoom = about(prompts, new);
    let close = |p: &Rgb8| enlarged(&cut(p, zoom));
    let grey = |m: &Mask| Rgb8::new(w, h, m.to_u8().into_iter().flat_map(|v| [v; 3]).collect());
    let overlay = |m: &Mask| tinted(&shown, |i| [m.data[i], 0.0]);
    let marked = |mut p: Rgb8, view: [usize; 4]| {
        mark(&mut p, prompts, (w, h), view);
        p
    };
    let differ = tinted(&faded(&shown), |i| {
        let d = legacy.data[i] - new.data[i];
        [d.max(0.0), (-d).max(0.0)]
    });
    let (old, now) = (overlay(legacy), overlay(new));
    let panels = [
        close(&shown),
        marked(close(&old), zoom),
        marked(close(&now), zoom),
        close(&differ),
    ];
    vec![
        ("legacy_mask.png", grey(legacy)),
        ("new_mask.png", grey(new)),
        ("legacy_zoom.png", close(&grey(legacy))),
        ("new_zoom.png", close(&grey(new))),
        ("legacy_overlay.png", marked(old, [0, 0, w, h])),
        ("new_overlay.png", marked(now, [0, 0, w, h])),
        ("side_by_side.png", beside(&panels)),
    ]
}

/// The part of the picture to look closer at, in `new`'s pixels: the
/// prompts and the new mask, and a third as much again round them. The
/// old mask is not asked: where it leaks over the frame there would be
/// nothing to see closer.
fn about(prompts: &[Prompt], new: &Mask) -> [usize; 4] {
    let (w, h) = (new.width, new.height);
    let mut b = [f32::MAX, f32::MAX, f32::MIN, f32::MIN];
    let mut take = |x: f32, y: f32| {
        b = [b[0].min(x), b[1].min(y), b[2].max(x), b[3].max(y)];
    };
    for p in prompts {
        match *p {
            Prompt::Point { x, y, .. } => take(x * w as f32, y * h as f32),
            Prompt::Box { x0, y0, x1, y1 } => {
                take(x0 * w as f32, y0 * h as f32);
                take(x1 * w as f32, y1 * h as f32);
            }
        }
    }
    for (i, &v) in new.data.iter().enumerate() {
        if v > 0.5 {
            take((i % w) as f32, (i / w) as f32);
        }
    }
    let pad = (0.3 * (b[2] - b[0]).max(b[3] - b[1])).max(24.0);
    let low = |v: f32| (v - pad).max(0.0) as usize;
    let high = |v: f32, most: usize| ((v + pad).ceil() as usize).clamp(1, most);
    let (x1, y1) = (high(b[2], w), high(b[3], h));
    [low(b[0]).min(x1 - 1), low(b[1]).min(y1 - 1), x1, y1]
}

/// The part of `p` between (x0, y0) and (x1, y1).
pub(super) fn cut(p: &Rgb8, [x0, y0, x1, y1]: [usize; 4]) -> Rgb8 {
    let mut data = Vec::with_capacity((x1 - x0) * (y1 - y0) * 3);
    for y in y0..y1 {
        data.extend_from_slice(&p.data[(y * p.width + x0) * 3..(y * p.width + x1) * 3]);
    }
    Rgb8::new(x1 - x0, y1 - y0, data)
}

fn enlarged(p: &Rgb8) -> Rgb8 {
    let scale = PANEL as f32 / p.width.max(p.height) as f32;
    let to = |v: usize| ((v as f32 * scale).round() as usize).max(1);
    sam3::resample(p, to(p.width), to(p.height))
}

/// `p` with red laid over it by `with`'s first and cyan by its second.
fn tinted(p: &Rgb8, with: impl Fn(usize) -> [f32; 2]) -> Rgb8 {
    let mut out = p.clone();
    for (i, px) in out.data.as_chunks_mut::<3>().0.iter_mut().enumerate() {
        for (amount, tint) in with(i)
            .into_iter()
            .zip([[255.0, 30.0, 30.0], [0.0, 220.0, 255.0]])
        {
            for (v, t) in px.iter_mut().zip(tint) {
                *v = (*v as f32 + (t - *v as f32) * amount * 0.6).round() as u8;
            }
        }
    }
    out
}

/// `p` in a quiet grey, for a difference to be seen on.
fn faded(p: &Rgb8) -> Rgb8 {
    let grey = |l: f32| [(40.0 + l * 90.0) as u8; 3];
    let data = p.luma().into_iter().flat_map(grey).collect();
    Rgb8::new(p.width, p.height, data)
}

/// The prompts drawn on `p`, which shows the part `view` (x0, y0, x1,
/// y1) of a picture of `whole` pixels: a box's outline white, a click
/// that adds a green cross, one that takes away a blue bar, each on
/// black.
fn mark(p: &mut Rgb8, prompts: &[Prompt], whole: (usize, usize), view: [usize; 4]) {
    let v = view.map(|v| v as f32);
    let (sx, sy) = (
        p.width as f32 / (v[2] - v[0]),
        p.height as f32 / (v[3] - v[1]),
    );
    let on = |x: f32, y: f32| {
        [
            (x * whole.0 as f32 - v[0]) * sx,
            (y * whole.1 as f32 - v[1]) * sy,
        ]
    };
    let thick = (p.width.max(p.height) as f32 / 500.0).max(1.5);
    let arm = thick * 5.0;
    let mut bar = |a: [f32; 2], b: [f32; 2], color: [u8; 3]| {
        for (grow, color) in [(thick, [0; 3]), (0.0, color)] {
            let half = thick / 2.0 + grow / 2.0;
            let span = |a: f32, b: f32, most: usize| {
                let low = (a.min(b) - half).max(0.0) as usize;
                let high = ((a.max(b) + half).ceil().max(0.0) as usize).min(most);
                low..high
            };
            for y in span(a[1], b[1], p.height) {
                for x in span(a[0], b[0], p.width) {
                    let i = (y * p.width + x) * 3;
                    p.data[i..i + 3].copy_from_slice(&color);
                }
            }
        }
    };
    for prompt in prompts {
        match *prompt {
            Prompt::Box { x0, y0, x1, y1 } => {
                let ([l, t], [r, b]) = (on(x0, y0), on(x1, y1));
                for (from, to) in [
                    ([l, t], [r, t]),
                    ([l, b], [r, b]),
                    ([l, t], [l, b]),
                    ([r, t], [r, b]),
                ] {
                    bar(from, to, [255; 3]);
                }
            }
            Prompt::Point { x, y, positive } => {
                let [x, y] = on(x, y);
                let color = if positive {
                    [60, 255, 60]
                } else {
                    [60, 120, 255]
                };
                bar([x - arm, y], [x + arm, y], color);
                if positive {
                    bar([x, y - arm], [x, y + arm], color);
                }
            }
        }
    }
}

fn beside(panels: &[Rgb8]) -> Rgb8 {
    let height = panels.iter().map(|p| p.height).max().unwrap_or(1);
    let width = panels.iter().map(|p| p.width + GAP).sum::<usize>() - GAP;
    let mut out = Rgb8::new(width, height, vec![255; width * height * 3]);
    let mut left = 0;
    for p in panels {
        for y in 0..p.height {
            let to = (y * width + left) * 3;
            out.data[to..to + p.width * 3]
                .copy_from_slice(&p.data[y * p.width * 3..(y + 1) * p.width * 3]);
        }
        left += p.width + GAP;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every picture is there; the whole ones are the masks' size, the
    /// closer ones are of the object, and the difference is red where
    /// the old mask alone is and cyan where the new one alone is.
    #[test]
    fn the_pictures_show_the_two_masks_and_where_they_part() {
        let (w, h) = (200usize, 100usize);
        let preview = Rgb8::new(400, 200, vec![120; 400 * 200 * 3]);
        let over = |x0: usize, x1: usize| {
            let on = |k: usize| (x0..x1).contains(&(k % w)) && (40..60).contains(&(k / w));
            Mask::new(
                w,
                h,
                (0..w * h).map(|k| f32::from(u8::from(on(k)))).collect(),
            )
        };
        // The old one leaks to the left, the new one reaches further right.
        let (legacy, new) = (over(80, 118), over(100, 122));
        let prompts = [
            Prompt::Box {
                x0: 0.5,
                y0: 0.4,
                x1: 0.6,
                y1: 0.6,
            },
            Prompt::Point {
                x: 0.45,
                y: 0.5,
                positive: false,
            },
        ];
        let made = pictures(&preview, &prompts, &legacy, &new);
        let get = |name: &str| &made.iter().find(|p| p.0 == name).expect(name).1;
        for name in ["legacy_mask.png", "new_mask.png", "legacy_overlay.png"] {
            assert_eq!((get(name).width, get(name).height), (w, h), "{name}");
        }
        let at = |p: &Rgb8, x: usize, y: usize| {
            let i = (y * p.width + x) * 3;
            [p.data[i], p.data[i + 1], p.data[i + 2]]
        };
        assert_eq!(at(get("new_mask.png"), 110, 50), [255; 3]);
        assert_eq!(at(get("new_mask.png"), 85, 50), [0; 3]);
        let [r, g, _] = at(get("legacy_overlay.png"), 84, 44);
        assert!(r > 180 && g < 90, "the old mask in red: {r} {g}");
        assert_eq!(at(get("new_overlay.png"), 84, 44), [120; 3]);
        // The click that takes away, where it is.
        assert_eq!(at(get("new_overlay.png"), 90, 50), [60, 120, 255]);
        // The last panel, of the same part of the picture as the rest.
        let zoom = about(&prompts, &new);
        let panel = enlarged(&cut(&preview_at(&preview, w, h), zoom));
        let sheet = get("side_by_side.png");
        assert_eq!(sheet.width, 4 * panel.width + 3 * GAP);
        let place = |x: usize, y: usize| {
            let s = panel.width as f32 / (zoom[2] - zoom[0]) as f32;
            let to = |v: usize, low: usize| ((v - low) as f32 * s) as usize;
            at(
                sheet,
                3 * (panel.width + GAP) + to(x, zoom[0]),
                to(y, zoom[1]),
            )
        };
        let [r, g, b] = place(90, 45);
        assert!(r > g + 60 && r > b + 60, "the old alone: {r} {g} {b}");
        let [r, g, b] = place(120, 45);
        assert!(g > r + 60 && b > r + 60, "the new alone: {r} {g} {b}");
        let [r, g, b] = place(110, 45);
        assert!(r == g && g == b, "both: {r} {g} {b}");
    }

    fn preview_at(p: &Rgb8, w: usize, h: usize) -> Rgb8 {
        sam3::resample(p, w, h)
    }

    /// Prompts at the frame's very edge, and no mask at all, are drawn
    /// and cut within the picture.
    #[test]
    fn prompts_at_the_edge_and_an_empty_mask_stay_in_the_picture() {
        let preview = Rgb8::new(64, 48, vec![9; 64 * 48 * 3]);
        let none = Mask::new(64, 48, vec![0.0; 64 * 48]);
        for (x, y) in [(0.0, 0.0), (1.0, 1.0)] {
            let prompts = [
                Prompt::Point {
                    x,
                    y,
                    positive: true,
                },
                Prompt::Box {
                    x0: 0.0,
                    y0: 0.0,
                    x1: 1.0,
                    y1: 1.0,
                },
            ];
            assert_eq!(pictures(&preview, &prompts[..1], &none, &none).len(), 7);
            assert_eq!(pictures(&preview, &prompts, &none, &none).len(), 7);
        }
    }
}
