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
                (e > sigmas * n.sigma).then(|| e / excess)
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
mod tests {
    use super::*;
    use crate::develop::noise::tests::Gauss;

    fn field(w: usize, h: usize, level: f32, model: &NoiseModel, seed: u64) -> Vec<f32> {
        let mut g = Gauss(seed);
        (0..w * h)
            .map(|i| level + g.next() * model.sigma(i % 2, level))
            .collect()
    }

    #[test]
    fn finds_the_outliers_and_nothing_else() {
        let (w, h) = (128, 96);
        let model = NoiseModel {
            a: [2e-3; 3],
            b: [1e-5; 3],
        };
        let mut samples = field(w, h, 0.4, &model, 5);
        let sigma = model.sigma(1, 0.4);
        let hot = [(10, 11), (50, 77), (92, 3), (40, 40)];
        let dead = [(20, 64), (70, 100)];
        // Defects: several times the level, or a small fraction of it,
        // which is many sigmas either way.
        for &(y, x) in &hot {
            samples[y * w + x] = 2.0;
        }
        for &(y, x) in &dead {
            samples[y * w + x] = 0.02;
        }
        let before = samples.clone();
        let stats = fix_hot_pixels(
            &mut samples,
            w,
            h,
            &CfaPattern::rggb(),
            &model,
            &HotPixelOptions::default(),
        )
        .unwrap();
        assert_eq!(stats, HotPixelStats { hot: 4, dead: 2 });
        for &(y, x) in hot.iter().chain(&dead) {
            let v = samples[y * w + x];
            assert!((v - 0.4).abs() < 4.0 * sigma, "({x},{y}) -> {v}");
        }
        let changed = samples.iter().zip(&before).filter(|(a, b)| a != b).count();
        assert_eq!(changed, 6, "nothing else touched");
    }

    #[test]
    fn a_small_highlight_survives_and_a_dot_does_not() {
        let (w, h) = (64, 64);
        let model = NoiseModel {
            a: [1e-3; 3],
            b: [1e-5; 3],
        };
        let mut samples = field(w, h, 0.1, &model, 9);
        // A 5x5 highlight: every photosite in it has a same-color
        // neighbor two away that is also in it.
        for y in 20..25 {
            for x in 20..25 {
                samples[y * w + x] = 0.9;
            }
        }
        // A single bright photosite.
        samples[40 * w + 40] = 0.9;
        let stats = fix_hot_pixels(
            &mut samples,
            w,
            h,
            &CfaPattern::rggb(),
            &model,
            &HotPixelOptions::default(),
        )
        .unwrap();
        assert_eq!(stats, HotPixelStats { hot: 1, dead: 0 });
        assert!(samples[40 * w + 40] < 0.2);
        for y in 20..25 {
            for x in 20..25 {
                assert_eq!(samples[y * w + x], 0.9, "({x},{y})");
            }
        }
    }

    /// The base-ISO noise of a clean sensor, and a flat grey mosaic
    /// carrying it.
    fn base_iso() -> NoiseModel {
        NoiseModel {
            a: [1e-3; 3],
            b: [1e-5; 3],
        }
    }

    fn repair(samples: &mut [f32], w: usize, h: usize, options: HotPixelOptions) -> HotPixelStats {
        fix_both(samples, w, h, &CfaPattern::rggb(), &options)
    }

    /// The repair with `options`; with the normal ones, the aggressive
    /// repair as well, which must agree: every case built for the normal
    /// repair (a glint, a star, texture, read noise at black) holds
    /// for the aggressive one too. The tests where they part ask for
    /// each by name.
    fn fix_both(
        samples: &mut [f32],
        w: usize,
        h: usize,
        pattern: &CfaPattern,
        options: &HotPixelOptions,
    ) -> HotPixelStats {
        let mut other = samples.to_vec();
        let stats = fix_hot_pixels(samples, w, h, pattern, &base_iso(), options).unwrap();
        if *options == HotPixelOptions::default() {
            let aggressive = HotPixelOptions::aggressive();
            let also = fix_hot_pixels(&mut other, w, h, pattern, &base_iso(), &aggressive);
            assert_eq!(also.unwrap(), stats, "the aggressive repair parts");
            assert!(other == samples, "the aggressive repair parts");
        }
        stats
    }

    const OLD_RULE: HotPixelOptions = HotPixelOptions {
        sigmas: DEFAULT_SIGMAS,
        ratio: DEFAULT_RATIO,
        others: f32::INFINITY,
        floor: DEFAULT_SIGMAS,
        share: 0.0,
        cluster: f32::INFINITY,
    };

    /// The area under a unit Gaussian of deviation `s` centered at `c`
    /// between `a` and `b`.
    fn gauss_share(a: f64, b: f64, c: f64, s: f64) -> f64 {
        let phi = |z: f64| 0.5 * (1.0 + erf(z / std::f64::consts::SQRT_2));
        phi((b - c) / s) - phi((a - c) / s)
    }

    /// Abramowitz and Stegun 7.1.26, to 1.5e-7: enough for a test spot.
    fn erf(x: f64) -> f64 {
        let t = 1.0 / (1.0 + 0.327_591_1 * x.abs());
        let y = 1.0
            - (((((1.061_405_429 * t - 1.453_152_027) * t) + 1.421_413_741) * t - 0.284_496_736)
                * t
                + 0.254_829_592)
                * t
                * (-x * x).exp();
        y.copysign(x)
    }

    /// A sharp point of white light split between two sites, as a lens
    /// with no anti-alias filter draws a star or a glint: a Gaussian of
    /// 0.40 and 0.45 photosites' deviation, integrated over each site,
    /// centered on the line between two sites one above the other or
    /// side by side, at several offsets along it. It lights two sites
    /// of different colors and its other neighbors at a seventh of
    /// them and less, as a pair of defects might; it must stay.
    #[test]
    fn a_sharp_point_split_between_two_sites_stays() {
        let (w, h) = (64usize, 64usize);
        let model = base_iso();
        for s in [0.40f64, 0.45] {
            for vertical in [true, false] {
                for along in [0.0f64, 0.1, 0.2, 0.3] {
                    for (cy, cx) in [(30usize, 30usize), (31, 30), (30, 31), (31, 31)] {
                        // The center: between (cy, cx) and the site below
                        // or beside it, moved `along` the other way.
                        let (yc, xc) = if vertical {
                            (cy as f64 + 0.5, cx as f64 + along)
                        } else {
                            (cy as f64 + along, cx as f64 + 0.5)
                        };
                        let mut samples = vec![0.02f32; w * h];
                        for y in cy - 4..cy + 6 {
                            for x in cx - 4..cx + 6 {
                                let (fy, fx) = (y as f64, x as f64);
                                let share = gauss_share(fy - 0.5, fy + 0.5, yc, s)
                                    * gauss_share(fx - 0.5, fx + 0.5, xc, s);
                                samples[y * w + x] += (0.9 * share) as f32;
                            }
                        }
                        let shot = samples.clone();
                        fix_hot_pixels(
                            &mut samples,
                            w,
                            h,
                            &CfaPattern::rggb(),
                            &model,
                            &HotPixelOptions::default(),
                        )
                        .unwrap();
                        assert_eq!(
                            samples,
                            shot,
                            "deviation {s}, {} at ({cy},{cx}), {along} along",
                            if vertical { "vertical" } else { "side by side" }
                        );
                    }
                }
            }
        }
    }

    /// A sharp point of white light centered on one site, the sharpest
    /// a lens draws a star: at 0.40 photosites' deviation the sites
    /// beside it take 0.13 of its excess, which is more than a defect's
    /// bleed and must keep it a picture.
    #[test]
    fn a_sharp_point_on_one_site_stays() {
        let (w, h) = (64usize, 64usize);
        let model = base_iso();
        for s in [0.40f64, 0.45] {
            for (cy, cx) in [(30usize, 30usize), (31, 30), (30, 31), (31, 31)] {
                let mut samples = vec![0.02f32; w * h];
                for y in cy - 4..cy + 5 {
                    for x in cx - 4..cx + 5 {
                        let (dy, dx) = (y as f64 - cy as f64, x as f64 - cx as f64);
                        let share = gauss_share(dy - 0.5, dy + 0.5, 0.0, s)
                            * gauss_share(dx - 0.5, dx + 0.5, 0.0, s);
                        samples[y * w + x] += (0.9 * share) as f32;
                    }
                }
                let found = candidates(
                    &samples,
                    w,
                    h,
                    &CfaPattern::rggb(),
                    &model,
                    DEFAULT_SIGMAS,
                    DEFAULT_RATIO,
                    Cluster {
                        ratio: CLUSTER_RATIO,
                        sigmas: DEFAULT_SIGMAS,
                    },
                )
                .unwrap();
                // The center, and at the wider deviation the sites
                // beside it too, which a same-color partner across the
                // center makes a cluster; the center lights each of them.
                let center = found
                    .iter()
                    .find(|c| c.index == cy * w + cx)
                    .unwrap_or_else(|| panic!("deviation {s} at ({cy},{cx})"));
                let share = center.others_share(OTHERS_SIGMAS);
                assert!(share > 1.5 * OTHERS_SHARE, "{share}");
                for c in &found {
                    assert!(c.others_follow(DEFAULT_OTHERS, OTHERS_SIGMAS, OTHERS_SHARE));
                }
                let shot = samples.clone();
                repair(&mut samples, w, h, HotPixelOptions::default());
                assert_eq!(samples, shot, "deviation {s} at ({cy},{cx})");
            }
        }
    }

    #[test]
    fn the_gate_falls_with_the_density_of_defects() {
        let (s, f) = (DEFAULT_SIGMAS, DEFAULT_FLOOR);
        assert_eq!(gate(0.0, s, f), s);
        assert_eq!(gate(DENSE_FROM, s, f), s);
        assert!((gate(DENSE_AT, s, f) - f).abs() < 1e-5);
        assert_eq!(gate(1000.0, s, f), f);
        // Halfway along the logarithm, halfway down.
        let mid = (DENSE_FROM * DENSE_AT).sqrt();
        assert!((gate(mid, s, f) - (s + f) / 2.0).abs() < 1e-4);
        // A floor at or above the sigmas holds the gate.
        assert_eq!(gate(1000.0, s, s), s);
        assert_eq!(gate(1000.0, s, 7.0), s);
    }

    /// A dark frame with weak defects at five sigmas: the repair takes
    /// them when strong defects round them say the frame is full of
    /// defects, and leaves them when there are too few to say so. A
    /// site under the floor stays either way.
    /// A gate asked for at three sigmas, under the default floor of
    /// four, still falls on a dense frame: to two, its floor's share of
    /// three, where a floor of four left it standing at three.
    #[test]
    fn a_low_gate_still_falls_where_defects_are_dense() {
        assert_eq!(
            HotPixelOptions::aggressive_at(DEFAULT_SIGMAS),
            HotPixelOptions::aggressive()
        );
        assert_eq!(HotPixelOptions::aggressive_at(8.0).floor, DEFAULT_FLOOR);
        let (w, h) = (512usize, 512usize);
        let model = NoiseModel {
            a: [1e-6; 3],
            b: [1e-10; 3],
        };
        let level = MIN_SIGMA;
        let at = |z: f32| level + z * MIN_SIGMA;
        let slots: Vec<usize> = (1..31)
            .flat_map(|r| (1..31).map(move |c| (16 * r + 3) * w + 16 * c + 5))
            .collect();
        let mut samples = vec![level; w * h];
        for &i in &slots[..40] {
            samples[i] = at(20.0);
        }
        for &i in &slots[40..50] {
            samples[i] = at(2.5);
        }
        let options = HotPixelOptions::aggressive_at(3.0);
        let stats =
            fix_hot_pixels(&mut samples, w, h, &CfaPattern::rggb(), &model, &options).unwrap();
        assert_eq!(stats.hot, 50);
    }

    #[test]
    fn weak_defects_go_where_strong_ones_are_dense() {
        let (w, h) = (512usize, 512usize);
        // A clean model under the floor of the noise, so every site's
        // sigma is `MIN_SIGMA` and a level is so many sigmas exactly.
        let model = NoiseModel {
            a: [1e-6; 3],
            b: [1e-10; 3],
        };
        let level = MIN_SIGMA;
        let at = |z: f32| level + z * MIN_SIGMA;
        // Slots sixteen apart, away from the edge.
        let slots: Vec<usize> = (1..31)
            .flat_map(|r| (1..31).map(move |c| (16 * r + 3) * w + 16 * c + 5))
            .collect();
        let run = |strong: usize| {
            let mut samples = vec![level; w * h];
            let (strong_sites, rest) = slots.split_at(strong);
            let (weak, under) = rest.split_at(10);
            for &i in strong_sites {
                samples[i] = at(20.0);
            }
            for &i in weak {
                samples[i] = at(5.0);
            }
            for &i in &under[..10] {
                samples[i] = at(3.5);
            }
            let options = HotPixelOptions::aggressive();
            let stats =
                fix_hot_pixels(&mut samples, w, h, &CfaPattern::rggb(), &model, &options).unwrap();
            let weak_left = weak.iter().filter(|&&i| samples[i] > level).count();
            let under_left = under[..10].iter().filter(|&&i| samples[i] > level).count();
            (stats.hot, weak_left, under_left)
        };
        // 40 strong on a quarter of a megapixel: 160 a megapixel.
        assert_eq!(run(40), (50, 0, 10));
        // Five: below the count that moves the gate.
        assert_eq!(run(5), (5, 10, 10));
        // The normal repair, its floor at the sigmas, takes the strong alone.
        let mut samples = vec![level; w * h];
        for &i in &slots[..40] {
            samples[i] = at(20.0);
        }
        for &i in &slots[40..50] {
            samples[i] = at(5.0);
        }
        let normal = HotPixelOptions::default();
        let stats =
            fix_hot_pixels(&mut samples, w, h, &CfaPattern::rggb(), &model, &normal).unwrap();
        assert_eq!(stats.hot, 40);
    }

    /// A defect that bleeds a few hundredths of its excess into the
    /// photosite beside it, as the lanterns' recurring site of §229
    /// does: that neighbor stands many times its background and past
    /// the sigmas, so only the share keeps it from sparing the defect.
    #[test]
    fn a_defects_bleed_does_not_spare_it() {
        let (w, h) = (64usize, 64usize);
        let model = base_iso();
        for bleed in [0.03f32, 0.06] {
            for (y, x) in [(30usize, 30usize), (31, 30), (30, 31), (31, 31)] {
                let mut samples = field(w, h, 0.01, &model, 31 + y as u64 * 2 + x as u64);
                let defect = y * w + x;
                samples[defect] = 0.9;
                samples[defect + 1] += bleed * (0.9 - 0.01);
                let found = candidates(
                    &samples,
                    w,
                    h,
                    &CfaPattern::rggb(),
                    &model,
                    DEFAULT_SIGMAS,
                    DEFAULT_RATIO,
                    Cluster {
                        ratio: CLUSTER_RATIO,
                        sigmas: DEFAULT_SIGMAS,
                    },
                )
                .unwrap();
                let c = found.iter().find(|c| c.index == defect).unwrap();
                // The normal repair, which counts any share, spares it.
                assert!(c.others_follow(DEFAULT_OTHERS, OTHERS_SIGMAS, 0.0));
                let mut normal = samples.clone();
                let normal_options = HotPixelOptions::default();
                let rggb = CfaPattern::rggb();
                let kept = fix_hot_pixels(&mut normal, w, h, &rggb, &model, &normal_options);
                assert_eq!(kept.unwrap().hot, 0);
                let stats = repair(&mut samples, w, h, HotPixelOptions::aggressive());
                assert_eq!(stats.hot, 1, "bleed {bleed} at ({y},{x})");
                assert!(samples[defect] < 0.05, "{}", samples[defect]);
            }
        }
    }

    #[test]
    fn a_one_color_site_goes_and_a_white_glint_stays() {
        let (w, h) = (96, 64);
        let model = base_iso();
        let clean = field(w, h, 0.1, &model, 21);
        let mut samples = clean.clone();
        // A hot blue photosite (RGGB: odd row, odd column), the defect
        // the backlit couple has: one color far up, the sites round it
        // at the background.
        let defect = 21 * w + 21;
        samples[defect] = 0.9;
        // A glint two photosites across: one 2x2 cell, every color lit.
        let glint = [(20, 60), (20, 61), (21, 60), (21, 61)];
        // A catchlight on a site: a 3x3 white point, the center
        // brightest, as the lens spreads one.
        let catchlight: Vec<(usize, usize, f32)> = (-1isize..=1)
            .flat_map(|dy| (-1isize..=1).map(move |dx| (dy, dx)))
            .map(|(dy, dx)| {
                let v = if dy == 0 && dx == 0 { 0.95 } else { 0.5 };
                ((44 + dy) as usize, (40 + dx) as usize, v)
            })
            .collect();
        for &(y, x) in &glint {
            samples[y * w + x] = 0.9;
        }
        for &(y, x, v) in &catchlight {
            samples[y * w + x] = v;
        }
        let shot = samples.clone();

        // The same-color test alone takes the glint's four sites and the
        // catchlight's center along with the defect.
        let mut old = shot.clone();
        let stats = repair(&mut old, w, h, OLD_RULE);
        assert_eq!(stats.hot, 6, "{stats:?}");
        assert!(
            old[44 * w + 40] < 0.6,
            "the old rule darkened the catchlight"
        );

        let stats = repair(&mut samples, w, h, HotPixelOptions::default());
        assert_eq!(stats, HotPixelStats { hot: 1, dead: 0 });
        assert!((samples[defect] - 0.1).abs() < 0.02, "{}", samples[defect]);
        let changed: Vec<usize> = (0..w * h).filter(|&i| samples[i] != shot[i]).collect();
        assert_eq!(changed, [defect], "glint and catchlight as shot");
    }

    #[test]
    fn a_dead_site_goes_and_a_dark_speck_stays() {
        let (w, h) = (64, 64);
        let model = base_iso();
        let mut samples = field(w, h, 0.4, &model, 33);
        // A dead green site, and a speck of dark texture one cell
        // across (every color down).
        let defect = 30 * w + 31;
        samples[defect] = 0.01;
        for (y, x) in [(10, 50), (10, 51), (11, 50), (11, 51)] {
            samples[y * w + x] = 0.02;
        }
        let shot = samples.clone();
        let stats = repair(&mut samples, w, h, HotPixelOptions::default());
        assert_eq!(stats, HotPixelStats { hot: 0, dead: 1 });
        let changed: Vec<usize> = (0..w * h).filter(|&i| samples[i] != shot[i]).collect();
        assert_eq!(changed, [defect]);
        let mut old = shot;
        assert_eq!(repair(&mut old, w, h, OLD_RULE).dead, 5);
    }

    #[test]
    fn fine_texture_is_left_alone() {
        // Texture at the scale of one 2x2 cell, with a contrast wide
        // enough that cells often stand three times above every cell
        // round them: specks of foliage or fur at base ISO, where the
        // noise is no help. Every color of a cell moves together, as
        // anything the lens drew does, with a color of its own.
        let (w, h) = (256, 256);
        let model = base_iso();
        let mut g = Gauss(77);
        let cells: Vec<f32> = (0..(w / 2) * (h / 2))
            .map(|_| 0.05 * (1.2 * g.next()).exp())
            .collect();
        let tint = [0.6f32, 1.0, 0.8];
        let mut samples: Vec<f32> = (0..w * h)
            .map(|i| {
                let (y, x) = (i / w, i % w);
                let c = CfaPattern::rggb().color_at(y, x).rgb_index().unwrap();
                let v = (cells[(y / 2) * (w / 2) + x / 2] * tint[c]).min(1.0);
                v + g.next() * model.sigma(c, v)
            })
            .collect();
        let shot = samples.clone();
        let old = repair(&mut shot.clone(), w, h, OLD_RULE);
        assert!(
            old.hot + old.dead > 20,
            "the old rule takes texture: {old:?}"
        );
        let stats = repair(&mut samples, w, h, HotPixelOptions::default());
        assert_eq!(stats, HotPixelStats::default());
        assert_eq!(samples, shot);
    }

    #[test]
    fn the_others_are_judged_on_their_own_background() {
        // A hot red site on a background the scene makes uneven across
        // colors (strong green, faint blue): the other colors are
        // judged against their own level, not the candidate's.
        let (w, h) = (48, 48);
        let model = base_iso();
        let mut g = Gauss(5);
        let level = [0.05f32, 0.4, 0.02];
        let mut samples: Vec<f32> = (0..w * h)
            .map(|i| {
                let c = CfaPattern::rggb()
                    .color_at(i / w, i % w)
                    .rgb_index()
                    .unwrap();
                level[c] + g.next() * model.sigma(c, level[c])
            })
            .collect();
        samples[20 * w + 20] = 0.6;
        let found = candidates(
            &samples,
            w,
            h,
            &CfaPattern::rggb(),
            &model,
            DEFAULT_SIGMAS,
            DEFAULT_RATIO,
            Cluster::NONE,
        )
        .unwrap();
        assert_eq!(found.len(), 1);
        let c = found[0];
        assert!(c.hot && c.index == 20 * w + 20);
        for (n, want) in c.others.iter().flatten().zip([0.4, 0.4, 0.02]) {
            assert!((n.background - want).abs() < 0.2 * want, "{n:?}");
        }
        assert!(!c.others_follow(DEFAULT_OTHERS, OTHERS_SIGMAS, OTHERS_SHARE));
        assert_eq!(
            repair(&mut samples, w, h, HotPixelOptions::default()).hot,
            1
        );
    }

    /// A flat field of three colors at their own levels, on `pattern`.
    fn colored(w: usize, h: usize, pattern: &CfaPattern, seed: u64) -> Vec<f32> {
        let model = base_iso();
        let level = [0.10f32, 0.20, 0.08];
        let mut g = Gauss(seed);
        (0..w * h)
            .map(|i| {
                let c = pattern.color_at(i / w, i % w).rgb_index().unwrap();
                level[c] + g.next() * model.sigma(c, level[c])
            })
            .collect()
    }

    /// A defect every frame of one 26 MP X-Trans body carries: three
    /// greens of one row, at x, x+2 and x+3, the site between them
    /// dark, the middle one weaker. Each green has the other two among
    /// its same-color neighbors, so against its brightest neighbor none
    /// is a defect, and the normal repair leaves them; the aggressive
    /// one sets the other two aside as one defect with each and takes
    /// all three. The same three sites lit with every color round
    /// them, as the lens draws a line, stay.
    #[test]
    fn three_greens_in_a_row_go_and_a_line_stays() {
        let (w, h) = (48usize, 48usize);
        let pattern = CfaPattern::xtrans();
        let green = |y: usize, x: usize| pattern.color_at(y, x).rgb_index() == Some(1);
        let (y, x) = (20..26)
            .flat_map(|y| (20..26).map(move |x| (y, x)))
            .find(|&(y, x)| green(y, x) && !green(y, x + 1) && green(y, x + 2) && green(y, x + 3))
            .expect("X-Trans has a row of G . G G");
        let dark: Vec<f32> = colored(w, h, &pattern, 41)
            .iter()
            .map(|v| v * 0.1)
            .collect();
        let sites = [y * w + x, y * w + x + 2, y * w + x + 3];

        let mut s = dark.clone();
        for (&i, v) in sites.iter().zip([0.5f32, 0.35, 0.5]) {
            s[i] = v;
        }
        let aggressive = HotPixelOptions::aggressive();
        let normal = HotPixelOptions::default();
        let mut kept = s.clone();
        let kept = fix_hot_pixels(&mut kept, w, h, &pattern, &base_iso(), &normal);
        assert_eq!(kept.unwrap().hot, 0);
        assert_eq!(fix_both(&mut s, w, h, &pattern, &aggressive).hot, 3);
        for &i in &sites {
            assert!(s[i] < 0.05, "{}", s[i]);
        }

        // A thin line through them, as a lens draws one: its core on
        // their row and a fifth of white on the rows either side, so
        // every color round each site is lit. (A line one photosite
        // tall would leave the green at its end with only the green
        // beside it lit, which is the defect's shape; no lens draws
        // one.)
        let mut s = dark.clone();
        for xx in x - 1..=x + 4 {
            s[y * w + xx] = 0.5;
            s[(y - 1) * w + xx] = 0.2;
            s[(y + 1) * w + xx] = 0.2;
        }
        let shot = s.clone();
        assert_eq!(fix_both(&mut s, w, h, &pattern, &aggressive).hot, 0);
        assert_eq!(s, shot);
    }

    /// A green beside a brighter green, on a clean dark X-Trans frame
    /// with too few defects to lower the gate: its partner is set aside
    /// as part of one defect only past the full gate's sigmas, not past
    /// the floor the scan is taken down to. At five sigmas over the
    /// median the partner is the green's reference, and the green,
    /// under three times it, stays; at eight both go.
    #[test]
    fn a_cluster_partner_counts_only_past_the_gate() {
        let (w, h) = (48usize, 48usize);
        let pattern = CfaPattern::xtrans();
        let model = NoiseModel {
            a: [1e-6; 3],
            b: [1e-10; 3],
        };
        let level = MIN_SIGMA;
        let at = |z: f32| level + z * MIN_SIGMA;
        let green = |y: usize, x: usize| pattern.color_at(y, x).rgb_index() == Some(1);
        let (y, x) = (20..26)
            .flat_map(|y| (20..26).map(move |x| (y, x)))
            .find(|&(y, x)| green(y, x) && green(y, x + 1))
            .expect("X-Trans has two greens side by side");
        let options = HotPixelOptions::aggressive();
        let run = |partner: f32| {
            let mut s = vec![level; w * h];
            s[y * w + x] = at(15.0);
            s[y * w + x + 1] = at(partner);
            fix_hot_pixels(&mut s, w, h, &pattern, &model, &options).unwrap()
        };
        assert_eq!(run(5.0).hot, 0);
        assert_eq!(run(8.0).hot, 2);
    }

    /// A red or a blue X-Trans site reads eleven same-color neighbors
    /// in its 7x7, padded to sixteen with the first again. With its
    /// partner at any of the eleven, the partner counts once towards
    /// the neighbors at the site's level, so the pair goes as a
    /// defect of two sites, as the green pair does above.
    #[test]
    fn a_red_or_blue_partner_counts_once_wherever_it_lies() {
        let (w, h) = (48usize, 48usize);
        let pattern = CfaPattern::xtrans();
        let model = NoiseModel {
            a: [1e-6; 3],
            b: [1e-10; 3],
        };
        let level = MIN_SIGMA;
        let at = |z: f32| level + z * MIN_SIGMA;
        let options = HotPixelOptions::aggressive();
        for color in [0, 2] {
            let (y, x) = (20..26)
                .flat_map(|y| (20..26).map(move |x| (y, x)))
                .find(|&(y, x)| pattern.color_at(y, x).rgb_index() == Some(color))
                .expect("X-Trans has red and blue sites");
            let same = of_color(&pattern, y, x, color, 3);
            assert!(same.len() < XTRANS_SAME, "{} neighbors", same.len());
            for (dy, dx) in same {
                let mut s = vec![level; w * h];
                s[y * w + x] = at(15.0);
                let partner = (y as isize + dy) as usize * w + (x as isize + dx) as usize;
                s[partner] = at(8.0);
                let stats = fix_hot_pixels(&mut s, w, h, &pattern, &model, &options).unwrap();
                assert_eq!(stats.hot, 2, "color {color}, partner at ({dy}, {dx})");
            }
        }
    }

    fn fix_on(samples: &mut [f32], w: usize, h: usize, pattern: &CfaPattern) -> HotPixelStats {
        fix_both(samples, w, h, pattern, &HotPixelOptions::default())
    }

    #[test]
    fn every_phase_and_parity_reads_its_neighbors_right() {
        let (w, h) = (40usize, 40usize);
        for phase in 0..4 {
            let pattern = CfaPattern::rggb().shifted(phase & 1, phase >> 1);
            for (cy, cx) in [(20usize, 20usize), (20, 21), (21, 20), (21, 21)] {
                let ci = cy * w + cx;
                let seed = 7 + (phase * 1000 + ci) as u64;
                let at = |dy: isize, dx: isize| {
                    (cy as isize + dy) as usize * w + (cx as isize + dx) as usize
                };
                let tag = format!("phase {phase}, site ({cy},{cx})");

                // A lone hot site goes, and nothing else changes.
                let mut s = colored(w, h, &pattern, seed);
                s[ci] = 0.9;
                let shot = s.clone();
                assert_eq!(fix_on(&mut s, w, h, &pattern).hot, 1, "{tag}");
                let changed: Vec<usize> = (0..w * h).filter(|&i| s[i] != shot[i]).collect();
                assert_eq!(changed, [ci], "{tag}");

                // Any one adjacent site lit to two and a half times its
                // level spares it (short of three, where the lit site
                // would be a candidate of its own).
                for dy in -1isize..=1 {
                    for dx in -1isize..=1 {
                        if (dy, dx) == (0, 0) {
                            continue;
                        }
                        let mut s = shot.clone();
                        s[at(dy, dx)] *= 2.5;
                        assert_eq!(
                            fix_on(&mut s, w, h, &pattern).hot,
                            0,
                            "{tag}: adjacent ({dy},{dx}) lit"
                        );
                    }
                }

                // A site two or three out lit does not.
                for (dy, dx) in [
                    (0isize, 3isize),
                    (2, 1),
                    (-2, -3),
                    (3, 0),
                    (1, -2),
                    (3, 3),
                    (-3, 1),
                    (-1, -3),
                ] {
                    let mut s = shot.clone();
                    s[at(dy, dx)] *= 2.5;
                    assert_eq!(
                        fix_on(&mut s, w, h, &pattern).hot,
                        1,
                        "{tag}: ring ({dy},{dx}) lit"
                    );
                }

                // The dead mirror: a lone dark site goes, and one with
                // any adjacent site dark too stays.
                let mut dark = colored(w, h, &pattern, seed + 1);
                dark[ci] = 0.001;
                let mut s = dark.clone();
                assert_eq!(fix_on(&mut s, w, h, &pattern).dead, 1, "{tag}: dead");
                for dy in -1isize..=1 {
                    for dx in -1isize..=1 {
                        if (dy, dx) == (0, 0) {
                            continue;
                        }
                        let mut s = dark.clone();
                        s[at(dy, dx)] = 0.001;
                        assert_eq!(
                            fix_on(&mut s, w, h, &pattern).dead,
                            0,
                            "{tag}: dead, adjacent ({dy},{dx}) dark"
                        );
                    }
                }
            }

            // The edge band: three sites, never judged.
            for (x, want) in [(2usize, 0usize), (3, 1), (w - 3, 0), (w - 4, 1)] {
                let mut s = colored(w, h, &pattern, 99);
                s[20 * w + x] = 0.9;
                assert_eq!(
                    fix_on(&mut s, w, h, &pattern).hot,
                    want,
                    "phase {phase}, edge x = {x}"
                );
            }
        }
    }

    #[test]
    fn read_noise_at_clamped_black_is_not_a_defect() {
        // A dark frame's shadows: read noise of about three units of a
        // 14-bit raw, clamped at black as the levels are, and the
        // noise estimate's usual answer there, a read noise of zero.
        let (w, h) = (512, 512);
        let read = 1.8e-4f32;
        let mut g = Gauss(41);
        let mut samples: Vec<f32> = (0..w * h).map(|_| (g.next() * read).max(0.0)).collect();
        let blind = NoiseModel {
            a: [1e-4; 3],
            b: [0.0; 3],
        };
        let shot = samples.clone();
        let stats = fix_hot_pixels(
            &mut samples,
            w,
            h,
            &CfaPattern::rggb(),
            &blind,
            &HotPixelOptions::default(),
        )
        .unwrap();
        assert_eq!(stats, HotPixelStats::default());
        assert_eq!(samples, shot);
        // A real defect in the same dark still goes: forty units.
        samples[100 * w + 101] = 0.0025;
        let stats = fix_hot_pixels(
            &mut samples,
            w,
            h,
            &CfaPattern::rggb(),
            &blind,
            &HotPixelOptions::default(),
        )
        .unwrap();
        assert_eq!(stats, HotPixelStats { hot: 1, dead: 0 });
    }

    /// X-Trans at several phases, every site of the period: a lone hot
    /// or dead site goes and nothing else changes; any adjacent site lit
    /// to two and a half times its level (or dark) with it spares it, a
    /// same-color one of a 2x2 green block as much as one of another
    /// color; a site of another color two or three out lit to twice its
    /// level does not. Twice there, not the Bayer test's two and a
    /// half: the ring was set when a red or blue site read the five
    /// same-color sites of its 5x5, where a noisy site lit by two and
    /// a half could stand three times above all five, a candidate of
    /// its own; the 7x7's eleven leave it at two, which the texture
    /// test holds.
    #[test]
    fn every_x_trans_site_reads_its_neighbors_right() {
        let (w, h) = (40usize, 40usize);
        for (px, py) in [(0usize, 0usize), (2, 2), (5, 3)] {
            let pattern = CfaPattern::xtrans().shifted(px, py);
            let color = |y: isize, x: isize| pattern.color_at(y as usize, x as usize);
            for (cy, cx) in (17..23usize).flat_map(|y| (17..23usize).map(move |x| (y, x))) {
                let ci = cy * w + cx;
                let seed = 5 + (px * 1000 + ci) as u64;
                let at = |dy: isize, dx: isize| {
                    (cy as isize + dy) as usize * w + (cx as isize + dx) as usize
                };
                let tag = format!("phase ({px},{py}), site ({cy},{cx})");

                let mut s = colored(w, h, &pattern, seed);
                s[ci] = 0.9;
                let shot = s.clone();
                assert_eq!(fix_on(&mut s, w, h, &pattern).hot, 1, "{tag}");
                let changed: Vec<usize> = (0..w * h).filter(|&i| s[i] != shot[i]).collect();
                assert_eq!(changed, [ci], "{tag}");

                for dy in -1isize..=1 {
                    for dx in -1isize..=1 {
                        if (dy, dx) == (0, 0) {
                            continue;
                        }
                        let mut s = shot.clone();
                        s[at(dy, dx)] *= 2.5;
                        assert_eq!(
                            fix_on(&mut s, w, h, &pattern).hot,
                            0,
                            "{tag}: adjacent ({dy},{dx}) lit"
                        );
                    }
                }

                let own = color(cy as isize, cx as isize);
                for dy in -3isize..=3 {
                    for dx in -3isize..=3 {
                        let (y, x) = (cy as isize + dy, cx as isize + dx);
                        if dy.abs().max(dx.abs()) < 2 || color(y, x) == own {
                            continue;
                        }
                        let mut s = shot.clone();
                        s[at(dy, dx)] *= 2.0;
                        assert_eq!(
                            fix_on(&mut s, w, h, &pattern).hot,
                            1,
                            "{tag}: ring ({dy},{dx}) lit"
                        );
                    }
                }

                let mut dark = colored(w, h, &pattern, seed + 1);
                dark[ci] = 0.001;
                let mut s = dark.clone();
                assert_eq!(fix_on(&mut s, w, h, &pattern).dead, 1, "{tag}: dead");
                for dy in -1isize..=1 {
                    for dx in -1isize..=1 {
                        if (dy, dx) == (0, 0) {
                            continue;
                        }
                        let mut s = dark.clone();
                        s[at(dy, dx)] = 0.001;
                        assert_eq!(
                            fix_on(&mut s, w, h, &pattern).dead,
                            0,
                            "{tag}: dead, adjacent ({dy},{dx}) dark"
                        );
                    }
                }
            }
        }
    }

    /// Texture at the scale of a 2x2 cell with a wide contrast, every
    /// color of a cell moving together with a tint of its own, at base
    /// ISO: what `fine_texture_is_left_alone` makes, on any pattern.
    fn cell_texture(w: usize, h: usize, pattern: &CfaPattern, seed: u64) -> Vec<f32> {
        let model = base_iso();
        let mut g = Gauss(seed);
        let cells: Vec<f32> = (0..(w / 2) * (h / 2))
            .map(|_| 0.05 * (1.2 * g.next()).exp())
            .collect();
        let tint = [0.6f32, 1.0, 0.8];
        (0..w * h)
            .map(|i| {
                let (y, x) = (i / w, i % w);
                let c = pattern.color_at(y, x).rgb_index().unwrap();
                let v = (cells[(y / 2) * (w / 2) + x / 2] * tint[c]).min(1.0);
                v + g.next() * model.sigma(c, v)
            })
            .collect()
    }

    /// On X-Trans, as on Bayer: a one-color site goes, a glint that
    /// lights a 2x2 of every color and a catchlight spread over a 3x3
    /// stay.
    #[test]
    fn x_trans_defects_go_and_pictures_stay() {
        let (w, h) = (96, 96);
        let pattern = CfaPattern::xtrans().shifted(1, 4);
        let mut samples = colored(w, h, &pattern, 61);
        let defects = [21 * w + 21, 60 * w + 33, 70 * w + 80];
        for &i in &defects {
            samples[i] = 0.9;
        }
        for (y, x) in [(20, 60), (20, 61), (21, 60), (21, 61)] {
            samples[y * w + x] = 0.9;
        }
        for dy in 0..3 {
            for dx in 0..3 {
                samples[(44 + dy) * w + 40 + dx] = if (dy, dx) == (1, 1) { 0.95 } else { 0.5 };
            }
        }
        let shot = samples.clone();
        let stats = fix_on(&mut samples, w, h, &pattern);
        assert_eq!(stats, HotPixelStats { hot: 3, dead: 0 });
        let changed: Vec<usize> = (0..w * h).filter(|&i| samples[i] != shot[i]).collect();
        assert_eq!(changed, defects);
    }

    /// Texture at the scale of a 2x2 cell on X-Trans, over seeds and
    /// phases, against the same texture on Bayer: the same-color test
    /// alone takes hundreds of sites a frame, and the repair takes
    /// no more than it does on Bayer.
    ///
    /// With the red and blue sites' same-color test over their 5x5
    /// (five neighbors, to Bayer's eight) a speck of texture cleared
    /// them all often enough that over 300 frames (100 seeds, three
    /// phases) the repair took 1.95 sites a frame, against Bayer's
    /// 0.14, and in half the frames more than one. Over the 7x7 (eleven
    /// neighbors) it is 0.02.
    #[test]
    fn x_trans_texture_is_left_alone_as_on_bayer() {
        let (w, h) = (252, 252);
        let model = base_iso();
        let count = |patterns: &[CfaPattern], options: &HotPixelOptions| {
            let mut total = 0;
            for p in patterns {
                // Seed 0 is a dead frame: the xorshift stays at zero.
                for seed in 1..=10u64 {
                    let mut s = cell_texture(w, h, p, seed);
                    let shot = s.clone();
                    let stats = fix_hot_pixels(&mut s, w, h, p, &model, options).unwrap();
                    let changed = (0..w * h).filter(|&i| s[i] != shot[i]).count();
                    assert_eq!(changed, stats.hot + stats.dead);
                    total += changed;
                }
            }
            total
        };
        let xtrans = [
            CfaPattern::xtrans(),
            CfaPattern::xtrans().shifted(1, 4),
            CfaPattern::xtrans().shifted(3, 2),
        ];
        let bayer = [
            CfaPattern::rggb(),
            CfaPattern::rggb().shifted(1, 0),
            CfaPattern::rggb().shifted(1, 1),
        ];
        let shot = cell_texture(w, h, &xtrans[1], 78);
        let old = fix_hot_pixels(&mut shot.clone(), w, h, &xtrans[1], &model, &OLD_RULE).unwrap();
        assert!(
            old.hot + old.dead > 200,
            "the old rule takes texture: {old:?}"
        );
        // Each repair on its own: the aggressive one takes a speck of
        // this texture now and then that the normal one leaves.
        for options in [HotPixelOptions::default(), HotPixelOptions::aggressive()] {
            let (on_xtrans, on_bayer) = (count(&xtrans, &options), count(&bayer, &options));
            assert!(
                on_xtrans <= on_bayer.max(1),
                "{on_xtrans} against Bayer's {on_bayer}, {options:?}"
            );
        }
    }

    #[test]
    fn other_patterns_are_refused() {
        let all_green = CfaPattern::new(6, 6, vec![crate::raw::CfaColor::Green; 36]).unwrap();
        assert!(!repairs(&all_green));
        assert!(
            fix_hot_pixels(
                &mut [0.0; 64],
                8,
                8,
                &all_green,
                &base_iso(),
                &HotPixelOptions::default()
            )
            .is_err()
        );
    }
}
