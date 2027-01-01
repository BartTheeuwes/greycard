//! What "organic" asks of a simulated grain, as numbers a test can
//! check, each a measurement of the grain over flat patches and a band
//! it must fall in. A prototype for the grain's rebuild
//! (`docs/roadmap.md`, "Grain rebuilt to be the best there is"; issue
//! 594, Roughness's blotches).
//!
//! Every measurement is made the same way: a [`Model`] draws its grain
//! over square windows of a 6000 by 4000 frame at 1:1, far enough apart
//! that no two share a hash, at a set of flat tones; the tone is taken
//! off and what is left measured. Today's grain ([`models::Today`]) is
//! read exactly as the export reads it. A reference ([`models::Reference`])
//! meets every band, so they can all be met at once; and each
//! measurement is shown to catch the flaw it is for, put into the
//! reference on purpose ([`models::Flaw`]).
//!
//! The requirements, and where each band comes from. The film figures
//! are the roadmap's, from scans; the reference grain's model is the
//! Boolean model of Newson, Galerne and Delon, "Stochastic Modeling and
//! Resolution-Free Rendering of Film Grain" (HAL preprint hal-01358392,
//! 2016), as Newson, Faraj, Delon and Galerne render it in "Realistic
//! Film Grain Rendering" (IPOL 2017). Greycard's grain need not be any one film's,
//! so the bands are wider than film's where a film figure exists.
//!
//! - **Uniform: nothing larger than the grain.** Its strength is the
//!   same everywhere: the local energy is uncorrelated past four grain
//!   lengths ([`ENERGY_CORR_MAX`]); and so is the grain itself
//!   ([`FAR_CORR_MAX`]), which is what Selwyn's law (the RMS
//!   granularity's: deviation times the root of the area it is
//!   averaged over is constant) asks. Clumps fail the first, blotches
//!   the second.
//! - **Gaussian: no spikes and no gaps.** Close to Gaussian, as a sum
//!   of many crystals is: excess kurtosis in [`KURTOSIS`] (film 0.1 to 0.6,
//!   the Boolean model -0.2 to 0), and no more pixels near zero than a
//!   Gaussian has ([`NEAR_ZERO_MAX`]; 4% for a Gaussian).
//! - **Shapeless: no shape and no pattern.** The same in every direction
//!   ([`ISOTROPY_MAX`], beyond what chance allows the patches); no
//!   frequency stronger than chance allows, so nothing repeats
//!   ([`measure::peak_limit`]); and no hard edges, its steps between
//!   neighbors close to Gaussian too
//!   ([`EDGE_KURTOSIS_MAX`]).
//! - **Tonal: strength follows the tone.** Strongest in the midtones
//!   ([`PEAK_TONE`]), rising to the peak and falling from it, and a
//!   share of the peak in the shadows and the highlights
//!   ([`END_TONES`], [`ENDS`]), as film printed on its papers
//!   (`greycard-film`'s `tests/grain_tone.rs`).
//! - **Mean: the tone stays.** The patch's mean light, each channel,
//!   moves less than one 8-bit step ([`MEAN_SHIFT_MAX`]) at every tone and
//!   every Amount, beyond twice the patches' standard error.
//! - **Scale: the same at every size.** The grain written at a half or a
//!   quarter of the frame's size is the full-size grain seen from far
//!   enough to make them the same size: its deviation and its length
//!   within [`SCALE_RATIO`] of the full size's averaged down.
//! - **Color: as the edit asks.** Color grain, which a color picture
//!   has unless the user chooses otherwise, is partly shared: the
//!   channels' grain correlates within [`CHANNEL_CORR`] (color
//!   negatives 0.17 to 0.64). Monochrome grain, which a black and white
//!   picture always has and a color one may, is one grain for all
//!   three channels ([`MONO_CHANNEL_CORR_MIN`]), adding no color. In
//!   either, the grain is as strong in every channel at mid grey
//!   ([`CHANNEL_BALANCE`]), or it is tinted. Each is measured as its
//!   own [`Case`] (issue 772).
//! - **Controls: every setting keeps all of the above.** And each
//!   control does one thing: the Amount scales the deviation ([`AMOUNT_TOLERANCE`]), the
//!   Size the length ([`SIZE_TOLERANCE`]), and the Roughness widens the
//!   spectrum, as a wider spread of crystal sizes does
//!   ([`ROUGHNESS_SPREAD_MIN`]). The Film section's grain
//!   ([`models::FilmGrain`]) has the Amount alone, so only the first.

mod fft;
mod measure;
mod models;
#[cfg(test)]
mod tests;

pub use measure::{
    Case, GREYS, GrainColor, Measures, Model, Plan, SCALE_CASE, at_scale, measure, measure_on,
};
pub use models::{Analytic, FilmGrain, Flaw, Reference, Today};

/// Uniform: the local energy's mean correlation, 4 to 16 grain lengths
/// out (3 to 12 for coarse grain).
/// A Gaussian field has its correlation squared there, nothing.
pub const ENERGY_CORR_MAX: f64 = 0.02;
/// Uniform: the grain's own mean correlation over the same lags.
pub const FAR_CORR_MAX: f64 = 0.02;
/// Gaussian: excess kurtosis.
pub const KURTOSIS: (f64, f64) = (-0.3, 1.0);
/// Gaussian: pixels within a twentieth of a deviation of nothing.
pub const NEAR_ZERO_MAX: f64 = 0.06;
/// Shapeless: the strongest direction's energy over the weakest's, before
/// three standard errors of chance.
pub const ISOTROPY_MAX: f64 = 1.1;
/// Shapeless: excess kurtosis of the steps between neighbors.
pub const EDGE_KURTOSIS_MAX: f64 = 1.0;
/// Tonal: where the strength peaks, encoded grey. Film printed peaks at
/// 0.3 to 0.6 (0.7 on Multigrade, whose curve has two humps).
pub const PEAK_TONE: (f32, f32) = (0.25, 0.7);
/// Tonal: the greys the ends are read at, places in [`GREYS`]: 0.1
/// and 0.8, the darkest and lightest every print reaches. A print's
/// paper is black near 0.05 and white near 0.85, where its grain
/// vanishes, so the greys beyond are left to the rise and the fall.
pub const END_TONES: (usize, usize) = (1, 8);
/// Tonal: the strength at [`END_TONES`], a share of the peak's. Film
/// printed: 0.19 to 0.52 at 0.1, 0.22 to 0.63 at 0.8.
pub const ENDS: (f64, f64) = (0.15, 0.65);
/// Tonal: how far under the peak's rise (or over its fall) a tone may
/// step, a share of the peak: the patches' chance.
pub const MONOTONE_SLACK: f64 = 0.03;
/// Mean: one 8-bit step.
pub const MEAN_SHIFT_MAX: f64 = 1.0 / 255.0;
/// Scale: the smaller's deviation, and its length, over the larger's
/// averaged down.
pub const SCALE_RATIO: (f64, f64) = (0.8, 1.25);
/// Color, of color grain: the correlation between any two channels.
pub const CHANNEL_CORR: (f64, f64) = (0.15, 0.75);
/// Color, of monochrome grain: the least correlation between any two
/// channels, which are one grain, short of rounding.
pub const MONO_CHANNEL_CORR_MIN: f64 = 0.999;
/// Color, of either: how far a channel's deviation at mid grey may be
/// from the three's mean, a share of it, beyond twice the patches'
/// standard error.
pub const CHANNEL_BALANCE: f64 = 0.02;
/// Controls: the deviation's share off a straight line in the Amount.
pub const AMOUNT_TOLERANCE: f64 = 0.05;
/// Controls: the length's share off a straight line in the Size, where the
/// grain is over a pixel and a half long.
pub const SIZE_TOLERANCE: f64 = 0.2;
/// Controls: the spectrum's spread at the most Roughness over at the least.
pub const ROUGHNESS_SPREAD_MIN: f64 = 1.1;

/// One requirement's verdict.
#[derive(Debug, Clone)]
pub struct Verdict {
    pub id: &'static str,
    pub pass: bool,
    pub detail: String,
}

impl std::fmt::Display for Verdict {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "{} {}: {}",
            self.id,
            if self.pass { "pass" } else { "FAIL" },
            self.detail
        )
    }
}

fn within(v: f64, band: (f64, f64)) -> bool {
    v >= band.0 && v <= band.1
}

/// Every requirement one measurement answers: all but scale and
/// controls, which take more than one.
pub fn judge(m: &Measures) -> Vec<Verdict> {
    let mut out = Vec::new();
    out.push(Verdict {
        id: "Uniform",
        pass: m.energy_corr.abs() <= ENERGY_CORR_MAX && m.far_corr.abs() <= FAR_CORR_MAX,
        detail: format!(
            "energy correlation {:.4} (|·| ≤ {ENERGY_CORR_MAX}), far correlation {:.4} (|·| ≤ {FAR_CORR_MAX})",
            m.energy_corr, m.far_corr
        ),
    });
    out.push(Verdict {
        id: "Gaussian",
        pass: within(m.kurtosis, KURTOSIS) && m.near_zero <= NEAR_ZERO_MAX,
        detail: format!(
            "excess kurtosis {:.2} ({:?}), near zero {:.1}% (≤ {}%)",
            m.kurtosis,
            KURTOSIS,
            100.0 * m.near_zero,
            100.0 * NEAR_ZERO_MAX
        ),
    });
    let isotropy_limit = ISOTROPY_MAX * (3.0 * m.isotropy_se).exp();
    out.push(Verdict {
        id: "Shapeless",
        pass: m.isotropy <= isotropy_limit && m.peak <= m.peak_limit && m.edge_kurtosis <= EDGE_KURTOSIS_MAX,
        detail: format!(
            "isotropy {:.3} (≤ {:.3}), peak {:.2} (≤ {:.2}), edge kurtosis {:.2} (≤ {EDGE_KURTOSIS_MAX})",
            m.isotropy, isotropy_limit, m.peak, m.peak_limit, m.edge_kurtosis
        ),
    });
    out.push(tone(m));
    // The shift with the most beyond chance, and its error.
    let (worst, se) = m
        .mean_shift
        .iter()
        .flatten()
        .zip(m.mean_shift_se.iter().flatten())
        .fold((0.0, 0.0), |(a, ase): (f64, f64), (&b, &bse)| {
            if b.abs() - 2.0 * bse > a.abs() - 2.0 * ase {
                (b, bse)
            } else {
                (a, ase)
            }
        });
    out.push(Verdict {
        id: "Mean",
        pass: worst.abs() - 2.0 * se <= MEAN_SHIFT_MAX,
        detail: format!(
            "largest shift {:+.2} ± {:.2} of an 8-bit step (|·| ≤ 1 beyond 2 errors)",
            worst * 255.0,
            se * 255.0
        ),
    });
    out.push(color(m));
    out
}

/// Color, by the grain's color the case asks for: partly shared, or one
/// grain; and in either, as strong in every channel, or the grain
/// itself is tinted.
fn color(m: &Measures) -> Verdict {
    let c = m.channel_corr;
    let (correlated, band) = match m.case.color {
        GrainColor::Shared => (
            c.iter().all(|&v| within(v, CHANNEL_CORR)),
            format!("{CHANNEL_CORR:?}"),
        ),
        GrainColor::Mono => (
            c.iter().all(|&v| v >= MONO_CHANNEL_CORR_MIN),
            format!("≥ {MONO_CHANNEL_CORR_MIN}"),
        ),
    };
    let b = m.channel_balance;
    let balanced = b
        .iter()
        .zip(m.channel_balance_se)
        .all(|(&v, se)| (v - 1.0).abs() <= CHANNEL_BALANCE + 2.0 * se);
    Verdict {
        id: "Color",
        pass: correlated && balanced,
        detail: format!(
            "channel correlations {:.3} {:.3} {:.3} ({band}), deviations {:.3} {:.3} {:.3} of their mean (within {CHANNEL_BALANCE} + {:.3})",
            c[0],
            c[1],
            c[2],
            b[0],
            b[1],
            b[2],
            2.0 * m.channel_balance_se.iter().copied().fold(0.0, f64::max)
        ),
    }
}

fn tone(m: &Measures) -> Verdict {
    let sd = &m.tone_rms;
    let (top, peak) = sd
        .iter()
        .cloned()
        .enumerate()
        .fold((0, 0.0), |a, (i, v)| if v > a.1 { (i, v) } else { a });
    let ends = (sd[END_TONES.0] / peak, sd[END_TONES.1] / peak);
    let slack = MONOTONE_SLACK * peak;
    let rising = sd[..=top].windows(2).all(|w| w[1] >= w[0] - slack);
    let falling = sd[top..].windows(2).all(|w| w[1] <= w[0] + slack);
    let at = GREYS[top];
    Verdict {
        id: "Tonal",
        pass: at >= PEAK_TONE.0
            && at <= PEAK_TONE.1
            && within(ends.0, ENDS)
            && within(ends.1, ENDS)
            && rising
            && falling,
        detail: format!(
            "peak at {at} ({:?}), {:.2} of it at {} and {:.2} at {} ({:?}){}",
            PEAK_TONE,
            ends.0,
            GREYS[END_TONES.0],
            ends.1,
            GREYS[END_TONES.1],
            ENDS,
            if rising && falling {
                ""
            } else {
                ", not one hump"
            }
        ),
    }
}

/// Scale for one model, at a half and a quarter of the size.
pub fn judge_scale(model: &dyn Model, plan: Plan) -> Verdict {
    let mut pass = true;
    let mut detail = Vec::new();
    for k in [2, 4] {
        let (small, large, ls, ll) = at_scale(model, plan, k);
        let (r, l) = (small / large, ls / ll);
        pass &= within(r, SCALE_RATIO) && within(l, SCALE_RATIO);
        detail.push(format!("1/{k}: deviation {r:.2}, length {l:.2}"));
    }
    Verdict {
        id: "Scale",
        pass,
        detail: format!("{} ({:?})", detail.join("; "), SCALE_RATIO),
    }
}

/// Controls' three laws over a family of models made from (Amount, Size,
/// Roughness), about `base`; each setting's other requirements are the
/// caller's.
pub fn judge_controls<M: Model>(
    make: impl Fn(f32, f32, f32) -> M,
    base: (f32, f32, f32),
    plan: Plan,
    case: Case,
) -> (Verdict, Vec<Measures>) {
    let (a, s, r) = base;
    let at = |a, s, r| measure_on(&make(a, s, r), plan, case);
    let one = at(a, s, r);
    let amounts = [0.5 * a, 2.0 * a].map(|x| (x, at(x, s, r)));
    let sizes = [2.0 * s, 4.0 * s].map(|x| (x, at(a, x, r)));
    let roughs = [0.0, 1.0].map(|x| (x, at(a, s, x)));
    let (mut pass, mut detail) =
        amount_law(&one, &amounts.each_ref().map(|(x, m)| ((x / a) as f64, m)));
    let lengthy = |m: &Measures| m.length >= 1.5;
    let mut prev = (s, &one);
    for (x, m) in &sizes {
        let want = (x / prev.0) as f64;
        let got = m.length / prev.1.length;
        if lengthy(prev.1) {
            pass &= (got / want - 1.0).abs() <= SIZE_TOLERANCE;
        }
        detail.push(format!("Size ×{want} from {}: length ×{got:.2}", prev.0));
        prev = (*x, m);
    }
    let spreads = [roughs[0].1.spread, one.spread, roughs[1].1.spread];
    let monotone = spreads[1] >= 0.98 * spreads[0] && spreads[2] >= 0.98 * spreads[1];
    let wide = spreads[2] / spreads[0] >= ROUGHNESS_SPREAD_MIN;
    pass &= monotone && wide;
    detail.push(format!(
        "Roughness 0, {r}, 1: spread {:.3}, {:.3}, {:.3}",
        spreads[0], spreads[1], spreads[2]
    ));
    let all = std::iter::once(one)
        .chain(amounts.into_iter().map(|p| p.1))
        .chain(sizes.into_iter().map(|p| p.1))
        .chain(roughs.into_iter().map(|p| p.1))
        .collect();
    (
        Verdict {
            id: "Controls",
            pass,
            detail: detail.join("; "),
        },
        all,
    )
}

/// Controls' first law: the deviation of `one`'s grain at each share
/// of its Amount, of `amounts`, is that share of its own, within
/// [`AMOUNT_TOLERANCE`]. Whether it holds, and each share's figures.
pub fn amount_law(one: &Measures, amounts: &[(f64, &Measures)]) -> (bool, Vec<String>) {
    let mut pass = true;
    let mut detail = Vec::new();
    for &(want, m) in amounts {
        let got = m.rms / one.rms;
        pass &= (got / want - 1.0).abs() <= AMOUNT_TOLERANCE;
        detail.push(format!("Amount ×{want}: deviation ×{got:.2}"));
    }
    (pass, detail)
}

/// A measurement's verdicts and numbers, for a report.
pub fn report(m: &Measures, verdicts: &[Verdict]) -> String {
    let mut s = format!(
        "{}\n  deviation {:.4}, length {:.2} px, spread {:.3}, patches {} px\n  tone deviation {}\n",
        m.name,
        m.rms,
        m.length,
        m.spread,
        m.side,
        m.tone_rms
            .iter()
            .zip(GREYS)
            .map(|(v, g)| format!("{g}:{v:.4}"))
            .collect::<Vec<_>>()
            .join(" ")
    );
    for v in verdicts {
        s += &format!("  {v}\n");
    }
    s
}
