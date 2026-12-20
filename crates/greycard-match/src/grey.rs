//! The grey axis of a fitted look: what it does to the 33 greys from
//! black to white. A camera's style renders its greys alike from dark
//! to light: neutral, or with one cast throughout, and lightness
//! rising. A fit whose cast changes along the axis (neutral in the
//! darks and magenta from mid-grey up, say), or whose lightness folds
//! back on itself, has carried what its data said about some other
//! color onto greys it never saw, and its table is not written.
//!
//! What the data saw is trusted: a style that tints its shadows and
//! highlights apart on purpose (Fujifilm's Classic Neg.) shows that on
//! the near-grey pairs it has, and the fit follows them there. So the
//! drift that refuses a table is measured over the stretches of the
//! ramp the data had no greys at, or where the fit does not follow the
//! greys it had, each with the seen step on either side
//! ([`GreyAxis::unseen`]): there a tint would be the fit's own.

use crate::color::{decode3, oklab, srgb_encode};

/// Steps of the ramp, black and white among them: the table's own
/// nodes on its diagonal.
pub const STEPS: usize = 33;

/// The most a written table's cast may change along the grey axis:
/// the range of a, and of b, in Oklab over the steps between black
/// and white, once the one cast in proportion to lightness that fits
/// them best is taken off. A channel gain on the greys, the camera's
/// own cast, scores nothing. The user's 26 tables measure 0.0016 to
/// 0.0136; one shoot under warm light, fitted without the hold, 0.018
/// per channel and 0.026 under AgX.
pub const DRIFT_MAX: f32 = 0.015;

/// The weight of near-grey pairs (one a pair whose input chroma is
/// within [`crate::fit::NEUTRAL`], less to none at twice it) a step of
/// the ramp needs, shared between the two steps either side of each
/// pair's lightness, before the fit's grey there counts as seen.
/// Chosen, not measured.
pub const SEEN_MIN: f32 = 32.0;

/// The largest fall in Oklab lightness from one step of the ramp to
/// the next that a written table may have. Tables of the current fit
/// fall by none.
pub const FALL_MAX: f32 = 0.005;

/// What a look does to the grey ramp.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GreyAxis {
    /// The cast that fits the steps best, as a and b per unit of
    /// lightness: what the look does to every grey alike.
    pub cast: [f32; 2],
    /// The larger of the ranges of a and of b over the steps between
    /// black and white with [`GreyAxis::cast`] taken off: how much the
    /// cast changes along the axis.
    pub drift: f32,
    /// The same over each run of steps the data did not see, with the
    /// seen step on either side, the largest: how much the cast changes
    /// where only the fit says what greys do. A seen step counts only in
    /// [`SEEN_RUN`] in a row. [`GreyAxis::drift`] when no step was seen,
    /// and never above it.
    pub unseen: f32,
    /// The largest fall in output lightness from one step to the next;
    /// zero when lightness only rises.
    pub fall: f32,
    /// The grey, from 0 to 1, where that fall starts.
    pub fall_at: f32,
}

impl GreyAxis {
    /// Whether a table with this axis may be written.
    pub fn holds(&self) -> bool {
        self.unseen <= DRIFT_MAX && self.fall <= FALL_MAX
    }
}

/// The fit's mean error on the greys a step saw, in a or b, past which
/// the step is not taken as seen: the fit there is not the data's.
/// Chosen, not measured: a fifth of a just-visible step; the fits on
/// the trial's sets follow their seen greys within 0.0014.
pub const SEEN_ERROR: f32 = 0.004;

/// The root mean square of the fit's error on the greys a step saw, in
/// a or b, past which the step is not taken as seen: greys that
/// disagree with each other (two lights, a tinted wall) say nothing of
/// what the camera does to a grey. Chosen above what real sets show:
/// on the trial's 36 sets and curves the steps that are otherwise seen
/// scatter by 0.0116 at most (RMS), so this keeps a margin of 1.7.
pub const SEEN_SCATTER: f32 = 0.02;

/// The frames a step's near-grey weight must come from, each with
/// [`SEEN_FRAME_MIN`] of it, before the step is taken as seen: one
/// grey wall in one frame is not the camera's grey. Chosen, not
/// measured.
pub const SEEN_FRAMES: usize = 2;

/// The near-grey weight a frame must give a step to count among its
/// [`SEEN_FRAMES`]. Chosen, not measured.
pub const SEEN_FRAME_MIN: f32 = 8.0;

/// The seen steps in a row a stretch needs to bound or split a run of
/// unseen ones; fewer are taken as part of the run they sit in.
/// Chosen, not measured.
pub const SEEN_RUN: usize = 3;

/// What the pairs show at one step of the ramp ([`evidence`]).
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct StepEvidence {
    /// The near-grey weight, each pair's shared between the two steps
    /// around the grey of its lightness.
    pub weight: f32,
    /// The frames giving it [`SEEN_FRAME_MIN`] or more.
    pub frames: usize,
    /// The look's mean error in a and b against the camera's.
    pub error: [f32; 2],
    /// The root mean square of that error.
    pub scatter: [f32; 2],
}

impl StepEvidence {
    /// Whether the data saw this grey, from frames enough, and the look
    /// follows it there.
    pub fn seen(&self) -> bool {
        self.weight >= SEEN_MIN
            && self.frames >= SEEN_FRAMES
            && (0..2).all(|c| self.error[c].abs() <= SEEN_ERROR && self.scatter[c] <= SEEN_SCATTER)
    }
}

/// What the pairs (encoded, each pair's frame in `frames`) show at
/// each step of the ramp, against `look`.
pub fn evidence(
    x_enc: &[[f32; 3]],
    y_enc: &[[f32; 3]],
    frames: &[usize],
    look: impl Fn([f32; 3]) -> [f32; 3],
) -> [StepEvidence; STEPS] {
    #[derive(Default, Clone)]
    struct Sums {
        w: f64,
        e: [f64; 2],
        e2: [f64; 2],
        by_frame: std::collections::HashMap<usize, f64>,
    }
    let mut sums: Vec<Sums> = vec![Sums::default(); STEPS];
    let last = (STEPS - 1) as f32;
    debug_assert_eq!(x_enc.len(), y_enc.len());
    debug_assert_eq!(x_enc.len(), frames.len());
    for ((x, y), f) in x_enc.iter().zip(y_enc).zip(frames) {
        let lab = oklab(decode3(*x));
        let w = crate::fit::near_grey(lab[1].hypot(lab[2]), crate::fit::NEUTRAL);
        if w == 0.0 {
            continue;
        }
        let (ours, theirs) = (oklab(decode3(look(*x))), oklab(decode3(*y)));
        let error = [ours[1] - theirs[1], ours[2] - theirs[2]];
        // A grey's Oklab lightness is the cube root of its linear value.
        let at = srgb_encode(lab[0].clamp(0.0, 1.0).powi(3)) * last;
        let k = (at.floor() as usize).min(STEPS - 2);
        let t = (at - k as f32).clamp(0.0, 1.0);
        for (step, share) in [(k, w * (1.0 - t)), (k + 1, w * t)] {
            let s = &mut sums[step];
            let share = share as f64;
            s.w += share;
            *s.by_frame.entry(*f).or_default() += share;
            for c in 0..2 {
                s.e[c] += share * error[c] as f64;
                s.e2[c] += share * (error[c] as f64).powi(2);
            }
        }
    }
    let mut out = [StepEvidence::default(); STEPS];
    for (o, s) in out.iter_mut().zip(&sums) {
        if s.w <= 0.0 {
            continue;
        }
        *o = StepEvidence {
            weight: s.w as f32,
            frames: s
                .by_frame
                .values()
                .filter(|w| **w >= SEEN_FRAME_MIN as f64)
                .count(),
            error: s.e.map(|v| (v / s.w) as f32),
            scatter: s.e2.map(|v| (v / s.w).sqrt() as f32),
        };
    }
    out
}

/// Which steps of the ramp the data saw and `look` follows there
/// ([`StepEvidence::seen`]).
pub fn seen(
    x_enc: &[[f32; 3]],
    y_enc: &[[f32; 3]],
    frames: &[usize],
    look: impl Fn([f32; 3]) -> [f32; 3],
) -> [bool; STEPS] {
    evidence(x_enc, y_enc, frames, look).map(|e| e.seen())
}

/// The grey ramp through `look` (encoded in, encoded out). Black and
/// white are left out of the cast and its drift: the fit pins white,
/// and black has no chroma to show. No step counts as seen.
pub fn grey_axis(look: impl Fn([f32; 3]) -> [f32; 3]) -> GreyAxis {
    grey_axis_seen(look, &[false; STEPS])
}

/// [`grey_axis`], with the steps the data saw ([`seen`]) left to the
/// data: [`GreyAxis::unseen`] measures the rest.
pub fn grey_axis_seen(look: impl Fn([f32; 3]) -> [f32; 3], seen: &[bool; STEPS]) -> GreyAxis {
    let last = (STEPS - 1) as f32;
    let lab: Vec<[f32; 3]> = (0..STEPS)
        .map(|k| oklab(decode3(look([k as f32 / last; 3]))))
        .collect();
    let mut fall = 0.0f32;
    let mut fall_at = 0.0f32;
    for (k, w) in lab.windows(2).enumerate() {
        if w[0][0] - w[1][0] > fall {
            fall = w[0][0] - w[1][0];
            fall_at = k as f32 / last;
        }
    }
    let inner = &lab[1..STEPS - 1];
    let ll: f32 = inner.iter().map(|p| p[0] * p[0]).sum();
    let cast = if ll > 0.0 {
        [1, 2].map(|c| inner.iter().map(|p| p[0] * p[c]).sum::<f32>() / ll)
    } else {
        [0.0; 2]
    };
    // Over the inner steps `from..=to` (indices into `inner`), the
    // ranges of a and of b with the cast taken off.
    let range = |from: usize, to: usize| {
        [1, 2].map(|c| {
            let left = inner[from..=to].iter().map(|p| p[c] - cast[c - 1] * p[0]);
            let (lo, hi) = left.fold((f32::MAX, f32::MIN), |(lo, hi), v| (lo.min(v), hi.max(v)));
            hi - lo
        })
    };
    let [a, b] = range(0, inner.len() - 1);
    let drift = a.max(b);
    // A seen step counts only in a stretch of [`SEEN_RUN`] in a row:
    // a lone or paired one is part of the unseen run it sits in, so a
    // stray grey cannot split an invented tint into halves.
    let mut kept = [false; STEPS - 2];
    let mut i = 0;
    while i < kept.len() {
        let start = i;
        while i < kept.len() && seen[i + 1] {
            i += 1;
        }
        if i - start >= SEEN_RUN {
            kept[start..i].iter_mut().for_each(|k| *k = true);
        }
        i = i.max(start + 1);
    }
    // Each run of unseen steps, widened by the seen step on either side;
    // per channel, the runs' ranges added up, so seen stretches between
    // the runs take off only the change that happens across them, and
    // a tint built up over several runs is counted whole. The runs share
    // no inner change (a shared step is a seen stretch's end, and the
    // stretch's own change is in no run), so a steady tint is not
    // counted twice; noise in many runs can add past the whole ramp's
    // range, which is why the sum is capped at it.
    let unseen_at = |i: usize| !kept[i];
    let mut unseen = [0.0f32; 2];
    let mut i = 0;
    while i < inner.len() {
        if !unseen_at(i) {
            i += 1;
            continue;
        }
        let start = i;
        while i < inner.len() && unseen_at(i) {
            i += 1;
        }
        let r = range(start.saturating_sub(1), i.min(inner.len() - 1));
        unseen = [unseen[0] + r[0], unseen[1] + r[1]];
    }
    GreyAxis {
        cast,
        drift,
        // Never above the whole ramp's: the check refuses nothing it
        // passed before.
        unseen: unseen[0].min(a).max(unseen[1].min(b)),
        fall,
        fall_at,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::color::encode3;

    #[test]
    fn identity_a_tone_curve_and_a_cast_hold() {
        let id = grey_axis(|x| x);
        assert!(id.drift < 1e-4, "{id:?}");
        assert_eq!(id.fall, 0.0);
        assert!(id.holds());
        // A contrast curve: a style's greys.
        let styled = grey_axis(|x| x.map(|v| v * v * (3.0 - 2.0 * v)));
        assert!(styled.holds(), "{styled:?}");
        // A camera's warm cast, a gain on red and blue: one cast along
        // the whole axis, so no drift, and the cast is read.
        let warm = grey_axis(|x| {
            let l = decode3(x);
            encode3([l[0] * 1.06, l[1], l[2] * 0.92].map(|v| v.min(1.0)))
        });
        assert!(warm.drift < 0.002, "{warm:?}");
        assert!(warm.cast[1] > 0.005, "{warm:?}");
        assert!(warm.holds());
    }

    /// The bad table's shape: greys from the middle up pushed magenta,
    /// neutral below.
    #[test]
    fn a_tint_that_changes_along_the_axis_and_a_fold_are_refused() {
        let magenta = |x: [f32; 3]| {
            let g = x[1];
            let t = ((g - 0.5) / 0.25).clamp(0.0, 1.0);
            [g + 0.05 * t, g - 0.15 * t, g + 0.01 * t].map(|v| v.clamp(0.0, 1.0))
        };
        let axis = grey_axis(magenta);
        assert!(axis.drift > 0.05, "{axis:?}");
        assert!(!axis.holds());
        // Lightness turned back on itself, the channels together.
        let folded = grey_axis(|x| x.map(|v| if v > 0.8 { 0.8 - 0.5 * (v - 0.8) } else { v }));
        assert!(folded.drift < 1e-3, "{folded:?}");
        assert!(folded.fall > FALL_MAX, "{folded:?}");
        assert!(folded.fall_at > 0.8, "{folded:?}");
        assert!(!folded.holds());
    }

    /// A split tone, cyan-blue shadows and amber highlights, as a style
    /// may put on its greys on purpose, `amp` in b at either end.
    fn split_tone(amp: f32) -> impl Fn([f32; 3]) -> [f32; 3] {
        move |x| {
            let mut lab = oklab(decode3(x));
            let t = ((lab[0] - 0.6) / 0.3).clamp(-1.0, 1.0);
            lab[1] += 0.3 * amp * t;
            lab[2] += amp * t;
            encode3(crate::color::from_oklab(lab))
        }
    }

    /// The bad table's shape, `k` of it: greys from the middle up
    /// pushed magenta, neutral below.
    fn magenta(k: f32) -> impl Fn([f32; 3]) -> [f32; 3] {
        move |x| {
            let g = x[1];
            let t = ((g - 0.5) / 0.25).clamp(0.0, 1.0) * k;
            [g + 0.05 * t, g - 0.15 * t, g + 0.01 * t].map(|v| v.clamp(0.0, 1.0))
        }
    }

    fn seen_at(steps: &[usize]) -> [bool; STEPS] {
        let mut s = [false; STEPS];
        steps.iter().for_each(|&k| s[k] = true);
        s
    }

    /// Where the data saw the greys, a split tone is the camera's and
    /// passes; with no grey seen it is refused, as before.
    #[test]
    fn a_split_tone_the_data_saw_holds() {
        let unseen = grey_axis(split_tone(0.02));
        assert!(unseen.drift > DRIFT_MAX, "{unseen:?}");
        assert_eq!(unseen.unseen, unseen.drift);
        assert!(!unseen.holds());
        let seen = grey_axis_seen(split_tone(0.02), &[true; STEPS]);
        assert_eq!(seen.drift, unseen.drift);
        assert_eq!(seen.unseen, 0.0);
        assert!(seen.holds(), "{seen:?}");
    }

    /// The bad table's shape with its darks seen: the magenta it puts
    /// on the greys it never saw, from mid-grey up, is still measured
    /// against the last grey it saw, and refused.
    #[test]
    fn a_tint_past_the_seen_greys_is_refused() {
        let darks: Vec<usize> = (0..=16).collect();
        let axis = grey_axis_seen(magenta(1.0), &seen_at(&darks));
        assert!(axis.unseen > 0.05, "{axis:?}");
        assert!(!axis.holds());
        // A step seen alone in the middle of the tint does not split it:
        // fewer than SEEN_RUN in a row are part of the run.
        let mut more = darks.clone();
        more.push(24);
        let split = grey_axis_seen(magenta(1.0), &seen_at(&more));
        assert_eq!(split.unseen, axis.unseen);
    }

    type Look<'a> = &'a dyn Fn([f32; 3]) -> [f32; 3];

    /// Tints just past the limit, with stray steps seen inside them:
    /// a lone or paired seen step does not lower what is measured, so
    /// each is refused as it is today.
    #[test]
    fn stray_seen_steps_do_not_halve_a_tint_near_the_limit() {
        let cases: [(Look, &[usize]); 4] = [
            (&split_tone(0.0098), &[16]),
            (&magenta(0.26), &[20]),
            (&magenta(0.38), &[8, 24]),
            (&magenta(0.3), &[19, 20]),
        ];
        for (look, steps) in cases {
            let full = grey_axis(look);
            assert!(
                full.drift > DRIFT_MAX && full.drift < 0.025,
                "{steps:?}: {full:?}"
            );
            let axis = grey_axis_seen(look, &seen_at(steps));
            assert_eq!(axis.unseen, full.drift, "{steps:?}: {axis:?}");
            assert!(!axis.holds(), "{steps:?}: {axis:?}");
        }
    }

    /// Seen stretches of three inside an invented tint: the runs either
    /// side are added up, so each of these is refused as it is today.
    #[test]
    fn seen_stretches_do_not_cut_a_tint_into_passing_pieces() {
        let cases: [(Look, &[usize]); 6] = [
            (&split_tone(0.0098), &[15, 16, 17]),
            (&split_tone(0.015), &[15, 16, 17]),
            (&split_tone(0.02), &[8, 9, 10, 15, 16, 17, 22, 23, 24]),
            (&magenta(0.38), &[19, 20, 21]),
            (&magenta(0.26), &[15, 16, 17]),
            (&magenta(0.26), &[22, 23, 24]),
        ];
        for (look, steps) in cases {
            let full = grey_axis(look);
            assert!(full.drift > DRIFT_MAX, "{steps:?}: {full:?}");
            let axis = grey_axis_seen(look, &seen_at(steps));
            assert!(axis.unseen <= axis.drift, "{steps:?}: {axis:?}");
            assert!(!axis.holds(), "{steps:?}: {axis:?}");
        }
        // Where a stretch holds a share of the change itself (the tint
        // rises over steps 16 to 24, and 19 to 21 hold two of its eight
        // rises), only that share comes off: the frames showed it.
        let look = magenta(0.26);
        let axis = grey_axis_seen(&look, &seen_at(&[19, 20, 21]));
        assert!(axis.unseen > 0.7 * axis.drift, "{axis:?}");
        assert!(axis.unseen < 0.8 * axis.drift, "{axis:?}");
    }

    /// Greys from dark to light, `per` pairs a step from each of
    /// `frames` frames.
    fn ramp(per: usize, frames: usize) -> (Vec<[f32; 3]>, Vec<usize>) {
        let (mut x, mut f) = (vec![], vec![]);
        for k in 1..STEPS - 1 {
            let g = k as f32 / (STEPS - 1) as f32;
            for frame in 0..frames {
                for _ in 0..per {
                    x.push([g; 3]);
                    f.push(frame);
                }
            }
        }
        (x, f)
    }

    /// A split tone the frames show from dark to light, from several
    /// frames, and the look following it: every inner step is seen, and
    /// the drift past the limit is the camera's, so it holds.
    #[test]
    fn a_split_tone_several_frames_show_holds() {
        let look = split_tone(0.0098);
        let (x, f) = ramp(16, 3);
        let y: Vec<_> = x.iter().map(|v| look(*v)).collect();
        let at = seen(&x, &y, &f, &look);
        assert!(at[1..STEPS - 1].iter().all(|s| *s), "{at:?}");
        let axis = grey_axis_seen(&look, &at);
        assert!(axis.drift > DRIFT_MAX, "{axis:?}");
        assert!(axis.holds(), "{axis:?}");
        // The same greys from one frame are not seen, and it is refused.
        let one = vec![0; x.len()];
        let at = seen(&x, &y, &one, &look);
        assert!(!at.iter().any(|s| *s), "{at:?}");
        assert!(!grey_axis_seen(&look, &at).holds());
    }

    /// A split tone whose shadows several frames show, but whose
    /// highlights are missing from the frames: the seen shadow stretch
    /// lowers what is measured, yet the unseen highlight drift still
    /// exceeds the limit and is refused. With the full ramp shown, the
    /// same look holds.
    #[test]
    fn a_split_tone_with_unseen_highlights_is_refused() {
        let look = split_tone(0.02);
        let (x_all, f_all) = ramp(16, 3);
        let y_all: Vec<_> = x_all.iter().map(|v| look(*v)).collect();

        // Full ramp seen across three frames: holds.
        let at_all = seen(&x_all, &y_all, &f_all, &look);
        assert!(at_all[1..STEPS - 1].iter().all(|s| *s), "{at_all:?}");
        let full = grey_axis_seen(&look, &at_all);
        assert!(full.drift > DRIFT_MAX, "{full:?}");
        assert_eq!(full.unseen, 0.0);
        assert!(full.holds(), "{full:?}");

        // Dark half only (highlights missing): dark steps are seen and
        // excuse the shadow stretch, but the unseen highlight drift still
        // exceeds `DRIFT_MAX` and is refused.
        let mut x_dark = Vec::new();
        let mut y_dark = Vec::new();
        let mut f_dark = Vec::new();
        for ((&xi, &yi), &fi) in x_all.iter().zip(&y_all).zip(&f_all) {
            if xi[0] < 0.45 {
                x_dark.push(xi);
                y_dark.push(yi);
                f_dark.push(fi);
            }
        }
        let at_dark = seen(&x_dark, &y_dark, &f_dark, &look);
        assert!(at_dark[1..=14].iter().all(|s| *s), "{at_dark:?}");
        assert!(!at_dark[15..STEPS - 1].iter().any(|s| *s), "{at_dark:?}");
        let partial = grey_axis_seen(&look, &at_dark);
        assert!(partial.unseen < partial.drift, "{partial:?}");
        assert!(partial.unseen > DRIFT_MAX, "{partial:?}");
        assert!(!partial.holds(), "{partial:?}");
    }

    /// Greys are seen at their own lightness, with weight enough from
    /// frames enough, and a colored pair sees nothing.
    #[test]
    fn seen_counts_near_greys_at_their_lightness() {
        let grey = [0.5f32; 3];
        let id = |x: [f32; 3]| x;
        let two: Vec<usize> = (0..64).map(|i| i % 2).collect();
        let at = seen(&[grey; 64], &[grey; 64], &two, id);
        assert!(at[16], "{at:?}");
        assert_eq!(at.iter().filter(|s| **s).count(), 1, "{at:?}");
        assert!(!seen(&[grey; 16], &[grey; 16], &two[..16], id)[16]);
        let warm = [0.6, 0.4, 0.3];
        let many: Vec<usize> = (0..640).map(|i| i % 4).collect();
        assert!(
            !seen(&vec![warm; 640], &vec![warm; 640], &many, id)
                .iter()
                .any(|s| *s)
        );
        // A grey the camera tints and the look does not: seen, but not
        // followed, so not taken as seen.
        let tinted = [0.52, 0.5, 0.48];
        assert!(!seen(&[grey; 64], &[tinted; 64], &two, id)[16]);
        assert!(seen(&[grey; 64], &[tinted; 64], &two, |_| tinted)[16]);
    }

    /// Greys that disagree with each other, half pushed toward blue and
    /// half toward yellow, average to the look's grey but are not seen.
    #[test]
    fn greys_that_disagree_are_not_seen() {
        let grey = [0.5f32; 3];
        let lab = oklab(decode3(grey));
        let shifted = |db: f32| encode3(crate::color::from_oklab([lab[0], lab[1], lab[2] + db]));
        let y: Vec<_> = (0..64)
            .map(|i| shifted(if i % 2 == 0 { 0.03 } else { -0.03 }))
            .collect();
        let frames: Vec<usize> = (0..64).map(|i| i % 4).collect();
        let e = evidence(&[grey; 64], &y, &frames, |x| x)[16];
        assert!(e.error[1].abs() < SEEN_ERROR, "{e:?}");
        assert!(e.scatter[1] > SEEN_SCATTER, "{e:?}");
        assert!(!e.seen());
    }
}
