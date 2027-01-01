//! Hot and dead photosites, repaired on the mosaic.
//!
//! A photosite that reads far above every same-color neighbor is a
//! defect, not a picture: the demosaic would spread it into a colored
//! dot, and neither denoiser removes it, since nothing around it agrees
//! with it. The rule follows darktable's `hotpixels.c` (copyright
//! 2011-2024 darktable developers, GPL-3.0-or-later): compare with the
//! same-color neighbors two photosites away and replace a hot one
//! with the brightest of them, which the reference notes gives the
//! fewest artifacts when the pixel was not hot after all. Two things
//! are ours: the eight neighbors rather than four, and the threshold,
//! which is not a fixed level but a number of standard deviations of
//! the frame's measured noise at the neighbors' level, so the same
//! setting means the same thing at ISO 100 and ISO 32000.
//!
//! The same-color test alone cannot be left on. Anything at most two
//! photosites across passes it: a star, a specular glint, the
//! catchlight in an eye (a portrait in the test set lost the color of
//! its catchlight to it), a bright speck of texture. Ours adds a second
//! test, on the other three positions of the pattern: their sites
//! adjacent to the candidate must sit at their own local background.
//! A defect is one photosite, and its neighbors of the other colors
//! read what the scene put there; anything the lens drew is spread over
//! several sites by the optics and lights every color round it. With
//! that test the repair is on by default. A site it misses (a defect
//! on a busy background) is the per-camera defect map's to take.
//!
//! **X-Trans.** The reference's X-Trans path builds, for each site of
//! the 6x6 pattern, a table of the four nearest same-color sites by a
//! search outward, since they sit at no one offset. Ours builds its
//! tables from the pattern the same way, once a call
//! ([`super::sites`]), with what the Bayer rule reads carried over: the
//! same-color test reads every site of a green candidate's color in its
//! 5x5 (twelve to sixteen, the adjacent greens of a 2x2 block among
//! them) and of a red or blue one's in its 7x7 (eleven), and the others
//! test reads each of the two other colors, its sites in the 3x3 as
//! the adjacent ones and its sites two and three out as the
//! background. Every 3x3 of X-Trans holds all three colors, so each
//! other color has an adjacent site at every candidate. Red and blue
//! read the 7x7 because their 5x5 holds five, to Bayer's eight: a speck
//! of texture clears five far more often, and on a texture of 2x2 cells
//! the repair took fourteen times Bayer's rate of sites with the 5x5,
//! and a seventh of it with the 7x7.

use rayon::prelude::*;

use super::noise::NoiseModel;
pub use super::rcd::is_bayer;
use super::sites::{Phases, of_color};
use crate::error::{Error, Result};
use crate::raw::CfaPattern;

/// Whether the repair reads this pattern: 2x2 Bayer or X-Trans.
pub fn repairs(pattern: &CfaPattern) -> bool {
    is_bayer(pattern) || pattern.is_xtrans()
}

/// How far out a photosite has to be.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct HotPixelOptions {
    /// Standard deviations of the noise beyond the brightest (or below
    /// the darkest) same-color neighbor. This is what keeps noise
    /// from counting at high ISO.
    pub sigmas: f32,
    /// The factor a photosite must exceed its brightest same-color
    /// neighbor by (a dead one, fall below its darkest by). This is
    /// what keeps fine texture from counting at base ISO, where the
    /// noise is a fraction of a percent and detail is not.
    pub ratio: f32,
    /// The factor the other colors' adjacent photosites may stand
    /// above their own background (for a dead site, below it) with the
    /// site still a defect. A defect is one photosite; anything the
    /// lens drew, a glint or a star or a catchlight, lights every
    /// color round it. Infinite leaves the test out.
    pub others: f32,
    /// The least `sigmas` falls to on a frame dense with defects (see
    /// [`gate`]). At `sigmas` or above, the gate is `sigmas` on every
    /// frame.
    pub floor: f32,
    /// The share of a candidate's own excess an adjacent site of
    /// another color must stand out by, besides `others` and
    /// [`OTHERS_SIGMAS`], to count as lit ([`OTHERS_SHARE`]). Zero
    /// counts any.
    pub share: f32,
    /// The factor a hot site and its brightest same-color neighbors
    /// must stand above the median of its same-color neighbors by for
    /// those neighbors to be taken as one defect with it
    /// ([`CLUSTER_RATIO`]). Infinite judges every site against its
    /// brightest neighbor.
    pub cluster: f32,
}

/// The normal repair: the same-color and others tests at a fixed gate,
/// which a frame dense with defects does not lower, a neighbor lit by
/// any share counted, and no defect of several sites taken.
impl Default for HotPixelOptions {
    fn default() -> Self {
        Self {
            sigmas: DEFAULT_SIGMAS,
            ratio: DEFAULT_RATIO,
            others: DEFAULT_OTHERS,
            floor: DEFAULT_SIGMAS,
            share: 0.0,
            cluster: f32::INFINITY,
        }
    }
}

impl HotPixelOptions {
    /// The aggressive repair: the normal one, with the gate falling to
    /// [`DEFAULT_FLOOR`] on a frame dense with defects, a defect's
    /// bleed into the next site no reason to spare it
    /// ([`OTHERS_SHARE`]), and a defect of several sites of one color
    /// taken ([`CLUSTER_RATIO`]). It takes more of a long exposure's
    /// defects, and on a daylight frame now and then a speck of shadow
    /// noise clamped at black.
    pub fn aggressive() -> Self {
        Self {
            floor: DEFAULT_FLOOR,
            share: OTHERS_SHARE,
            cluster: CLUSTER_RATIO,
            ..Self::default()
        }
    }

    /// The aggressive repair with its full gate at `sigmas`. The floor
    /// is the lower of [`DEFAULT_FLOOR`] and the same share of `sigmas`
    /// as it is of [`DEFAULT_SIGMAS`], so a gate asked for at or below
    /// the floor still falls on a dense frame rather than standing still.
    pub fn aggressive_at(sigmas: f32) -> Self {
        let floor = DEFAULT_FLOOR.min(sigmas * DEFAULT_FLOOR / DEFAULT_SIGMAS);
        Self {
            sigmas,
            floor,
            ..Self::aggressive()
        }
    }
}

/// Six sigmas: the noise's tail never gets there over a frame, on the
/// samples here, and a defect is far beyond it.
pub const DEFAULT_SIGMAS: f32 = 6.0;
/// Four sigmas: on the night frames measured, the sites between four
/// and six sigmas recur at the same sensor position in other frames of
/// the body nearly as often as those past six, on the ground and in
/// the sky; between three and four, in the sky, an eighth as often,
/// which is faint stars and noise more than defects.
pub const DEFAULT_FLOOR: f32 = 4.0;
/// The aggressive repair's cluster factor: a hot site and up to two of
/// its brightest same-color neighbors standing this far above the
/// median of its same-color neighbors, and past the gate's sigmas
/// ([`Cluster`]), are taken as one defect, and the site judged against
/// the brightest neighbor left. A fixed defect of
/// three greens in a row (x, x+2, x+3) on a 26 MP X-Trans body stands 8
/// to 1,550 times its surroundings, a speck of texture with a bright
/// cell beside it three (§924).
pub const CLUSTER_RATIO: f32 = 5.0;
/// The density of defects, repairs past the full `sigmas` a megapixel
/// judged, up to which the gate stays at `sigmas`: above every frame measured
/// but the long night exposures (the most, 1.2, a 40 MP body at 1/85 s).
pub const DENSE_FROM: f32 = 2.0;
/// The density at which the gate reaches its floor: a 13-second frame
/// at ISO 800 of a night landscape, the stars over a dark ground, has
/// 5.4.
pub const DENSE_AT: f32 = 5.0;
/// The fewest repairs past the full `sigmas` that move the gate: a
/// small frame's one or two defects are no density to judge by.
pub const DENSE_LEAST: usize = 20;

/// The gate a frame's repair uses, in sigmas of the noise, given its
/// `density` of defects past `sigmas` a megapixel. Where defects are
/// rare, a site a few sigmas out is more likely the noise's tail than a
/// defect; where a long exposure or a warm sensor has made them common,
/// the same site is more likely one of them, and the frame's own count
/// says which it is. `sigmas` up to [`DENSE_FROM`], `floor` from
/// [`DENSE_AT`], and between them in proportion to the density's
/// logarithm.
pub fn gate(density: f32, sigmas: f32, floor: f32) -> f32 {
    if floor >= sigmas || density <= DENSE_FROM {
        return sigmas;
    }
    let t = ((density / DENSE_FROM).ln() / (DENSE_AT / DENSE_FROM).ln()).min(1.0);
    sigmas - t * (sigmas - floor)
}
/// The reference tests at four thirds against four neighbors. Against
/// eight and with the sigma test beside it, three is where real frames
/// keep a few dozen candidates, and even those include catchlights and
/// specks of texture; the others test takes those out, and lower is
/// for frames known to be full of defects.
pub const DEFAULT_RATIO: f32 = 3.0;

/// One and a half: a catchlight, a lit lantern's point or a glint on
/// a phone puts the other colors' adjacent sites at several times
/// their background, a defect leaves them at it. On ten frames
/// rendered with and without the repair, every site this lets through
/// at the default ratio was a lone colored dot, and the sites flagged
/// in several frames of one body (defects for certain) mostly read
/// at background.
pub const DEFAULT_OTHERS: f32 = 1.5;
/// The noise half of the others test: a neighbor counts as lit only
/// past this many sigmas above its background as well, so the noise
/// in a dark patch, where any ratio is easy, does not light it. Lower
/// than [`DEFAULT_SIGMAS`] on purpose: an error here spares a defect,
/// an error the other way recolors a highlight.
pub const OTHERS_SIGMAS: f32 = 3.0;
/// The share half of the others test: a neighbor counts as lit only
/// past this share of the candidate's own excess as well. A defect
/// bleeds a few hundredths of its excess into the photosite beside it
/// (one recurring site of §229 lit its neighbor 4.7 times a dark
/// background with three hundredths), which the ratio and the sigmas
/// alone count as the scene. A point of light the lens draws puts
/// more on the site beside it: 0.13 of its excess at the sharpest, a
/// Gaussian of 0.4 photosites centered on one, and 0.12 for the
/// lowest-sharing star of the frames measured in the notes
/// (§924), where five of the six sites
/// spared below 0.08 sit at a sensor position repaired in other frames
/// of the body.
pub const OTHERS_SHARE: f32 = 0.08;

/// The least noise either test assumes, in units of the range from
/// black to white: two ten-thousandths, about three units of a 14-bit
/// raw, which is a clean sensor's read noise at base ISO. The noise
/// estimate cannot see the read noise where a frame's shadows are
/// clamped at black and often puts it at zero; without this floor a
/// site three units above clamped neighbors would count as hot (on a
/// one-second frame of a dark room, half the repairs were that).
pub const MIN_SIGMA: f32 = 2e-4;

/// What the repair did.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct HotPixelStats {
    /// Photosites above all their neighbors, replaced by the brightest.
    pub hot: usize,
    /// Photosites below all their neighbors, replaced by the darkest.
    pub dead: usize,
}

/// One of the other positions of the 2x2 pattern round a candidate
/// (on X-Trans, one of the other two colors), as the candidate's
/// nearest sites of it read.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Neighbors {
    /// The brightest of the adjacent sites of this position (for a
    /// dead candidate, the darkest).
    pub near: f32,
    /// The median of this position's sites two and three photosites
    /// out: the local background they are judged against.
    pub background: f32,
    /// The noise at the background's level.
    pub sigma: f32,
}

/// A photosite the same-color tests flag, and how the other colors
/// round it read.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Candidate {
    /// Index into the samples.
    pub index: usize,
    /// Above its same-color neighbors (true) or below them.
    pub hot: bool,
    /// The site as shot.
    pub value: f32,
    /// The brightest (or darkest) same-color neighbor, its repair.
    pub replacement: f32,
    /// How many sigmas of the noise the site stands beyond its
    /// replacement.
    pub sigmas: f32,
    /// On Bayer the horizontal, vertical and diagonal neighbors'
    /// positions; on X-Trans the two other colors in RGB order, and
    /// `None` last.
    pub others: [Option<Neighbors>; 3],
}

impl Candidate {
    /// Whether the other colors' adjacent sites stand out from their
    /// own background the way this site does (brighter for a hot one,
    /// darker for a dead one) by both `factor` and `sigmas` of the
    /// noise: a picture, then, not a defect.
    ///
    /// `factor` below one is taken as one.
    pub fn others_follow(&self, factor: f32, sigmas: f32, share: f32) -> bool {
        self.others_factor(sigmas, share) > factor.max(1.0)
    }

    /// How far this site stands beyond its same-color neighbors: above
    /// the brightest for a hot site, below the darkest for a dead one.
    pub fn excess(&self) -> f32 {
        if self.hot {
            self.value - self.replacement
        } else {
            self.replacement - self.value
        }
    }

    /// How far the other colors follow this site: over the positions
    /// whose adjacent site stands beyond its background the way this
    /// site does, by more than `sigmas` of the noise and by more than
    /// `share` of this site's own [`excess`](Self::excess), the largest
    /// factor it stands by (infinite over a background at zero), and
    /// one when no position does. The repair spares the site when this
    /// is above its others factor.
    pub fn others_factor(&self, sigmas: f32, share: f32) -> f32 {
        let least = share * self.excess();
        self.others
            .iter()
            .flatten()
            .filter_map(|n| {
                let (excess, factor) = if self.hot {
                    (n.near - n.background, n.near / n.background)
                } else {
                    (n.background - n.near, n.background / n.near)
                };
                (excess > sigmas * n.sigma && excess > least).then_some(factor)
            })
            .fold(1.0, f32::max)
    }

    /// The largest share of this site's own excess that a position's
    /// adjacent site stands beyond its background by, over the
    /// positions past `sigmas` of the noise; zero when none is. A
    /// defect's bleed into the next photosite is a few hundredths of
    /// it, a point of light's spread onto its neighbors a tenth or more.
    pub fn others_share(&self, sigmas: f32) -> f32 {
        let excess = self.excess();
        self.others
            .iter()
            .flatten()
            .filter_map(|n| {
                let e = if self.hot {
                    n.near - n.background
                } else {
                    n.background - n.near
                };
                (e > sigmas * n.sigma).then_some(e / excess)
            })
            .fold(0.0, f32::max)
    }
}

/// One class of the sites round a candidate that the others test
/// reads: offsets of its adjacent sites and of its sites two and three
/// out, and their color.
struct Class {
    near: Vec<isize>,
    ring: Vec<isize>,
    color: usize,
}

/// What the tests read round a site of one position of the pattern:
/// its color, the offsets of its same-color neighbors, and the other
/// classes. The same-color offsets are a fixed `N` (eight on Bayer,
/// sixteen on X-Trans), a site with fewer padded with its first one
/// again; the scan counts only the first `count`, and takes the three
/// brightest from them, since both would see the padding's copies.
struct Site<const N: usize> {
    color: usize,
    same: [isize; N],
    /// How many of `same` are the site's own, the rest padding.
    count: usize,
    others: Vec<Class>,
}

/// The most same-color sites any X-Trans site reads: a green's in its
/// 5x5 (a red's or blue's 7x7 holds eleven).
const XTRANS_SAME: usize = 16;
/// Bayer's: the eight two photosites away.
const BAYER_SAME: usize = 8;

/// Offsets into a buffer `width` wide.
fn linear(offsets: impl IntoIterator<Item = (isize, isize)>, width: usize) -> Vec<isize> {
    offsets
        .into_iter()
        .map(|(dy, dx)| dy * width as isize + dx)
        .collect()
}

/// The tests' reads for each site of `pattern`, 2x2 Bayer or X-Trans.
///
/// Bayer: the same-color neighbors two photosites away (eight), and the
/// other three positions of the 2x2, one photosite across, down and
/// diagonal, each its sites in the 3x3 and in the 7x7 outside it.
/// X-Trans: the same color's sites in the 5x5 for green and the 7x7 for
/// red and blue, and the other two colors, each its sites in the 3x3
/// and in the 7x7 outside it.
fn layout<const N: usize>(pattern: &CfaPattern, width: usize) -> Phases<Site<N>> {
    let xtrans = pattern.is_xtrans();
    let padded = |same: Vec<isize>| -> ([isize; N], usize) {
        assert!(
            !same.is_empty() && same.len() <= N,
            "{} same-color sites",
            same.len()
        );
        (
            std::array::from_fn(|k| same.get(k).copied().unwrap_or(same[0])),
            same.len(),
        )
    };
    let color_at = |y: usize, x: usize| {
        pattern
            .color_at(y, x)
            .rgb_index()
            .expect("repaired patterns are RGB")
    };
    let adjacent = |&(dy, dx): &(isize, isize)| dy.abs() <= 1 && dx.abs() <= 1;
    Phases::build(pattern, |y, x| {
        let color = color_at(y, x);
        if xtrans {
            let others = (0..3)
                .filter(|&c| c != color)
                .map(|c| {
                    let (near, ring): (Vec<_>, Vec<_>) = of_color(pattern, y, x, c, 3)
                        .into_iter()
                        .partition(adjacent);
                    Class {
                        near: linear(near, width),
                        ring: linear(ring, width),
                        color: c,
                    }
                })
                .collect();
            // Green its 5x5, red and blue their 7x7: see the module doc.
            let (same, count) = padded(linear(
                of_color(pattern, y, x, color, if color == 1 { 2 } else { 3 }),
                width,
            ));
            Site {
                color,
                same,
                count,
                others,
            }
        } else {
            let same = [-2isize, 0, 2]
                .into_iter()
                .flat_map(|dy| [-2isize, 0, 2].map(|dx| (dy, dx)))
                .filter(|&d| d != (0, 0));
            let others = [(0isize, 1isize), (1, 0), (1, 1)]
                .into_iter()
                .map(|(py, px)| {
                    let (near, ring): (Vec<_>, Vec<_>) = (-3isize..=3)
                        .filter(|d| (d - py).rem_euclid(2) == 0)
                        .flat_map(|dy| {
                            (-3isize..=3)
                                .filter(|d| (d - px).rem_euclid(2) == 0)
                                .map(move |dx| (dy, dx))
                        })
                        .partition(adjacent);
                    Class {
                        near: linear(near, width),
                        ring: linear(ring, width),
                        color: color_at(y + py as usize, x + px as usize),
                    }
                })
                .collect();
            let (same, count) = padded(linear(same, width));
            Site {
                color,
                same,
                count,
                others,
            }
        }
    })
}

/// How the scan takes a defect of several photosites of one color: a
/// hot site and its brightest same-color neighbors are one defect when
/// each stands above the median of the site's same-color neighbors by
/// `ratio` and by `sigmas` of the noise. The sigmas are the gate's,
/// not the scan's: a scan taken down to a lower floor still sets a
/// neighbor aside only where the full gate would count it far.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Cluster {
    pub ratio: f32,
    pub sigmas: f32,
}

impl Cluster {
    /// No defect of several sites: each site against its brightest
    /// neighbor.
    pub const NONE: Cluster = Cluster {
        ratio: f32::INFINITY,
        sigmas: f32::INFINITY,
    };
}

/// The photosites the same-color tests flag, with the other colors
/// round each measured; the repair keeps those whose other colors do
/// not follow. Sites within three of the edge are never candidates.
#[allow(clippy::too_many_arguments)]
pub fn candidates(
    samples: &[f32],
    width: usize,
    height: usize,
    pattern: &CfaPattern,
    model: &NoiseModel,
    sigmas: f32,
    ratio: f32,
    cluster: Cluster,
) -> Result<Vec<Candidate>> {
    if !repairs(pattern) {
        return Err(Error::Unsupported(format!(
            "hot pixel repair needs a 2x2 Bayer or an X-Trans pattern, got {pattern}"
        )));
    }
    if samples.len() != width * height {
        return Err(Error::Unsupported(
            "hot pixels: sample buffer size mismatch".into(),
        ));
    }
    if width < 7 || height < 7 || sigmas <= 0.0 {
        return Ok(Vec::new());
    }
    let ratio = ratio.max(1.0);
    let size = (width, height);
    Ok(if pattern.is_xtrans() {
        scan(
            samples,
            size,
            &layout::<XTRANS_SAME>(pattern, width),
            model,
            sigmas,
            ratio,
            cluster,
        )
    } else {
        scan(
            samples,
            size,
            &layout::<BAYER_SAME>(pattern, width),
            model,
            sigmas,
            ratio,
            cluster,
        )
    })
}

/// [`candidates`] over a layout: the same-color tests at every site
/// three or more from the edge, then the others measured round each
/// site they flag.
fn scan<const N: usize>(
    samples: &[f32],
    (width, height): (usize, usize),
    layout: &Phases<Site<N>>,
    model: &NoiseModel,
    k: f32,
    ratio: f32,
    cluster: Cluster,
) -> Vec<Candidate> {
    // The model's noise, never below a sensor's read noise: where the
    // samples are clamped at black the estimate sees no spread and
    // can put the read noise at zero, and then a site a few units
    // above black over neighbors at zero is many sigmas out.
    let sigma = |c: usize, level: f32| model.sigma(c, level.max(0.0)).max(MIN_SIGMA);
    let at = |i: usize, o: isize| samples[(i as isize + o) as usize];
    (3..height - 3)
        .into_par_iter()
        .flat_map_iter(|y| {
            let mut row = Vec::new();
            let sites = layout.row(y);
            let sites = sites.iter().cycle().skip(3 % sites.len());
            for (x, site) in (3..width - 3).zip(sites) {
                let i = y * width + x;
                let v = samples[i];
                let near = &samples[i - 3 * width - 3..=i + 3 * width + 3];
                let base = (3 * width + 3) as isize;
                // The darkest, and how many neighbors the site does not
                // stand `ratio` above, without branches. A Bayer site,
                // which has no padding, reads all `N`, so the loop's
                // length is known when it compiles and the tests run four
                // at a time. Every other site reads only its own. X-Trans
                // keeps that one loop: its 4 green sites of 36 with no
                // padding gain less from a second than the second costs
                // the other 32.
                let (mn, level) = if N == BAYER_SAME && site.count == N {
                    darkest_and_level(&site.same, near, base, ratio, v)
                } else {
                    darkest_and_level(&site.same[..site.count], near, base, ratio, v)
                };
                // Nearly every site fails both ratio tests, and they need
                // neither the noise nor the three brightest, whose
                // branches the processor mispredicts on noise: leave those
                // first. A hot site's reference is the brightest, or with
                // a cluster at least the third brightest, so it needs
                // none, or fewer than three, of its neighbors at its
                // level.
                let hot_room = if cluster.ratio.is_finite() { 3 } else { 1 };
                let may_be_dead = v * ratio < mn;
                if level >= hot_room && !may_be_dead {
                    continue;
                }
                // The three brightest, over the site's own same-color
                // neighbors, not its padding.
                let same = &site.same[..site.count];
                let mut top = [f32::NEG_INFINITY; 3];
                for &o in same {
                    let n = near[(base + o) as usize];
                    if n > top[2] {
                        top[2] = n;
                        if top[2] > top[1] {
                            top.swap(1, 2);
                            if top[1] > top[0] {
                                top.swap(0, 1);
                            }
                        }
                    }
                }
                let c = site.color;
                // A hot site is judged against its brightest same-color
                // neighbor, unless that neighbor and the site both stand
                // out from the median of the site's same-color neighbors
                // by the cluster ratio and sigmas: then it, and the next
                // if it does too, are taken as the rest of a defect of
                // several sites, which the brightest alone would hide.
                // The median only where the brightest alone has spared
                // the site and the site could stand that far out.
                let plain = v - top[0] > k * sigma(c, top[0]) && v > top[0] * ratio;
                let (cr, ck) = (cluster.ratio, cluster.sigmas);
                let reference = if plain || !cr.is_finite() || v <= mn.max(0.0) * cr {
                    top[0]
                } else {
                    let mut same = [0f32; XTRANS_SAME];
                    for (s, &o) in same.iter_mut().zip(&site.same[..site.count]) {
                        *s = near[(base + o) as usize];
                    }
                    let same = &mut same[..site.count];
                    same.sort_unstable_by(f32::total_cmp);
                    let median = same[site.count / 2].max(0.0);
                    let far = |n: f32| n - median > ck * sigma(c, median) && n > median * cr;
                    if !far(v) || !far(top[0]) {
                        top[0]
                    } else if !far(top[1]) {
                        top[1]
                    } else {
                        top[2]
                    }
                };
                let (up, down) = (sigma(c, reference), sigma(c, mn));
                let (hot, sigmas, replacement) = if v - reference > k * up && v > reference * ratio
                {
                    (true, (v - reference) / up, reference)
                } else if mn - v > k * down && v * ratio < mn {
                    (false, (mn - v) / down, mn)
                } else {
                    continue;
                };
                // The other classes round the site, each judged on its
                // adjacent sites against its own sites two and three
                // out.
                let mut others = [None; 3];
                for (slot, class) in others.iter_mut().zip(&site.others) {
                    let mut near = if hot {
                        f32::NEG_INFINITY
                    } else {
                        f32::INFINITY
                    };
                    for &o in &class.near {
                        let s = at(i, o);
                        near = if hot { near.max(s) } else { near.min(s) };
                    }
                    let mut ring = [0f32; 40];
                    let n = class.ring.len();
                    for (r, &o) in ring.iter_mut().zip(&class.ring) {
                        *r = at(i, o);
                    }
                    let ring = &mut ring[..n];
                    ring.sort_unstable_by(f32::total_cmp);
                    let background = ring[n / 2];
                    *slot = Some(Neighbors {
                        near,
                        background,
                        sigma: sigma(class.color, background),
                    });
                }
                row.push(Candidate {
                    index: i,
                    hot,
                    value: v,
                    replacement,
                    sigmas,
                    others,
                });
            }
            row
        })
        .collect()
}

/// The darkest of a site's same-color neighbors `same`, offsets from
/// `base` in `near`, and how many of them the site's value `v` does
/// not stand `ratio` above. Inlined, so a call with a whole array
/// compiles to a loop of fixed length.
#[inline(always)]
fn darkest_and_level(same: &[isize], near: &[f32], base: isize, ratio: f32, v: f32) -> (f32, u32) {
    let mut mn = f32::INFINITY;
    let mut level = 0u32;
    for &o in same {
        let n = near[(base + o) as usize];
        mn = mn.min(n);
        level += u32::from(n * ratio >= v);
    }
    (mn, level)
}

/// Repair `samples` (one per photosite, levels normalized, no gains
/// applied) in place. `model` is the noise of the samples as they are.
pub fn fix_hot_pixels(
    samples: &mut [f32],
    width: usize,
    height: usize,
    pattern: &CfaPattern,
    model: &NoiseModel,
    options: &HotPixelOptions,
) -> Result<HotPixelStats> {
    // Decisions on the values as shot, then the replacements. The
    // candidates are taken down to the floor; the sites past the full
    // sigmas that the others test keeps say how dense the frame's
    // defects are, and so where its gate sits.
    let scanned = options.sigmas.min(options.floor);
    let found = candidates(
        samples,
        width,
        height,
        pattern,
        model,
        scanned,
        options.ratio,
        Cluster {
            ratio: options.cluster,
            sigmas: options.sigmas,
        },
    )?;
    let defect = |c: &Candidate| !c.others_follow(options.others, OTHERS_SIGMAS, options.share);
    if scanned >= options.sigmas {
        // A fixed gate: every candidate is past it already.
        return Ok(replace(samples, found.into_iter().filter(defect)));
    }
    let sure = found
        .iter()
        .filter(|c| c.sigmas > options.sigmas && defect(c))
        .count();
    let judged = (width.saturating_sub(6) * height.saturating_sub(6)) as f32 / 1e6;
    let threshold = if sure >= DENSE_LEAST && judged > 0.0 {
        gate(sure as f32 / judged, options.sigmas, options.floor)
    } else {
        options.sigmas
    };
    if threshold < options.sigmas {
        log::debug!(
            "hot pixels: {sure} past {} sigmas, {:.2} a megapixel; the gate falls to {threshold:.2}",
            options.sigmas,
            sure as f32 / judged
        );
    }
    Ok(replace(
        samples,
        found
            .into_iter()
            .filter(|c| c.sigmas > threshold && defect(c)),
    ))
}

/// Each of `repairs` replaced in `samples`, counted.
fn replace(samples: &mut [f32], repairs: impl Iterator<Item = Candidate>) -> HotPixelStats {
    let mut stats = HotPixelStats::default();
    for c in repairs {
        samples[c.index] = c.replacement;
        if c.hot {
            stats.hot += 1;
        } else {
            stats.dead += 1;
        }
    }
    stats
}

#[cfg(test)]
mod tests;
