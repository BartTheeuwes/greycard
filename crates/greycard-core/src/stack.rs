//! Focus stacking: a sharpness map per frame, a Laplacian pyramid blend.
//!
//! A focus stack is a sequence of frames of one still scene, each
//! focused at a different distance, and the picture wanted is the one
//! that is sharp everywhere. This takes those frames, puts them on top
//! of one another with [`crate::register`], measures how sharp each is
//! at every pixel, and merges them band by band so that each band
//! comes from whichever frame holds it sharpest.
//!
//! Written from two papers, nothing ported. The pyramid is Burt and
//! Adelson, "The Laplacian Pyramid as a Compact Image Code" (IEEE
//! Trans. Communications 31(4), 1983): the same binomial `[1 4 6 4
//! 1]/16` reduce the registration pyramid uses, and the matching
//! expand, so that a frame taken apart and put back together is
//! itself. The weighting is Mertens, Kautz and Van Reeth, "Exposure
//! Fusion" (Pacific Graphics 2007): the per-frame weights are carried
//! down a Gaussian pyramid of their own and applied level by level,
//! which is what makes a seam invisible — a weight map that switches
//! over one pixel at full resolution has switched over half the frame
//! by the coarsest level, so the low frequencies cross fade over a
//! distance and the high ones do not have to.
//!
//! **The reference.** Every frame is registered onto one of them with
//! a similarity — shift, rotation and one scale — because focus
//! breathing changes the magnification, so even a stack from a tripod
//! is not a stack of frames of one size. The default reference is the
//! middle frame ([`Reference::Middle`]) and not the sharpest. A focus
//! stack is ordered by focus distance and the breathing is monotonic
//! in it, so the middle frame is the one nearest in magnification to
//! all the others, and the registration's reach is spent on the
//! smallest transforms it can be. The sharpest frame is an arbitrary
//! point in that sequence and is as likely as not to be at one end of
//! it. [`Reference::Sharpest`] is there for a caller who wants the
//! output's geometry to be the sharpest frame's, and
//! [`Reference::Index`] for one who knows.
//!
//! **Neighbor to neighbor, not each to the reference.** The fits are
//! chained outward from the reference: frame `r+2` is fitted against
//! frame `r+1`, and its transform onto the reference is the
//! composition. That is not a saving, it is the only thing that works.
//! A focus stack's frames differ by defocus, and defocus is a real
//! difference in the picture and not a difference in where it is: the
//! ends of a stack have next to no structure in common, one being
//! sharp exactly where the other is a smear, and a gradient fit
//! between them has little to hold on to. Measured on the synthetic
//! stack the tests build, five frames fitted straight onto the middle
//! one come back with the scale wrong in sign on two of them, at
//! residuals of 0.36 to 0.58; fitted to their neighbors the same
//! five links are 0.18 to 0.21 and every magnification comes back
//! within 0.004 of the truth, in the right direction. It is not
//! exact: the frames are built a step of 0.4% apart and the fits
//! recover between three fifths and three quarters of that, the rest
//! being the defocus pulling on a gradient fit that has no robust
//! weighting. The cost of the chain is that a link's error
//! accumulates down it,
//! which for the tens of frames a focus stack has is a small price,
//! and it is the trade every focus stacker makes.
//!
//! A frame whose link fails is dropped, and the chain carries on from
//! the last frame that held rather than stopping: the next frame is
//! fitted against that one, two focus steps away instead of one.
//!
//! **What counts as a failed link.** Not
//! [`crate::register::Fit::aligned`], which is calibrated for a frame
//! against a warped copy of itself and wants a residual under a
//! twentieth. Two frames of a focus stack never reach that, because
//! the defocus between them is a difference no transform takes out
//! and the residual counts it. The gate here is
//! [`Options::max_residual`], which the links of a real stack sit
//! well under and two pictures of different scenes — about 1.4, §119
//! — sit well over.
//!
//! **The sharpness map.** The local energy of the Laplacian, smoothed
//! over a small window. It is taken on the *log* of the luminance, as
//! the registration's fit is and for the same reason: there the
//! Laplacian is a relative contrast rather than an absolute one, so a
//! sharp edge in the shadows counts as much as a sharp edge in the
//! light, and a frame's own exposure cannot tilt the comparison. The
//! floor under the log is [`crate::register`]'s, taken from the
//! frame's median, which keeps one dead photosite from becoming the
//! sharpest thing in the picture.
//!
//! **Halos**, which §71 named as the quality problem: where a sharp
//! near edge sits over a blurred far one, the frames focused far hold
//! the near object's out-of-focus disc, a wide soft glow spread over
//! the background. A merge that switches from the near frame to the
//! far frame across the silhouette pulls that glow in beside the
//! sharp edge, and it reads as a halo following the outline.
//!
//! The pyramid is what is done about it, and on the measure the tests
//! take it is most of the answer. A frame's weight map says "this
//! frame, here" at full resolution; carried down a Gaussian pyramid it
//! says it less and less sharply, so a coarse band — which is where
//! the glow is — is never selected from one frame over a small region.
//! The fixture is a sharp bar over a background defocused by eight
//! pixels, the far-focused frame carrying the bar's own out-of-focus
//! disc over the background at the coverage a Gaussian gives it, and
//! the halo is the background's local mean in the thirty pixels beyond
//! the silhouette over its level further out, as a fraction of the
//! step across the silhouette. Merged with the same weights and no
//! pyramid at all it is +13.3%. With the pyramid it is +3.4%, and the
//! depth is what does it: one level 13.3%, two 7.9%, three 3.4%, four
//! 3.4%. It stops improving once the pyramid is deeper than the blur.
//!
//! [`Options::selectivity`] does not touch the halo — across
//! exponents from 0 to 8 it moves it by two tenths of a percent, and
//! it should not, since the glow is low frequency and lives in the top
//! of the pyramid, which is not a band and has no contrast to select
//! on. What it does is keep the detail, which is the other half of the
//! quality problem and the reason it is on by default. See its own
//! note.
//!
//! **Faint texture.** The weights come from the full-resolution
//! Laplacian, and where the picture has only a faint, fine texture
//! that measure is the sensor noise's, the same in every frame: the
//! weights spread over the whole stack and the merge averages frames
//! focused at other depths over the texture. On the bed's eleven
//! frames at base ISO it kept a quarter of a 1.5% texture, where the
//! frame focused there keeps three quarters. So the placing pass also
//! gathers, per 16 px block and counted across the stack, each frame's
//! energy a level and two down the pyramid, where the texture stands
//! clear of the noise; and the blend weighs each frame's three finest
//! bands by how near that frame comes to the block's sharpest, where
//! the sharpest stands far enough above the block's median, measured
//! against each frame's own finest band, to be believed against pure
//! noise. The same bed keeps 0.57 of the texture now; a flat field, where no block is believed, is averaged
//! as it was. See `prior`. The coarser bands and the top keep the
//! frames' own weights, so the seams and the halo are the pyramid's as
//! below. Stacks of fewer than eight frames, and a selectivity of 0,
//! merge as they did.
//!
//! **A bright edge's spill.** A frame focused away from a blown
//! highlight holds its blur disc, whose rim is a hard edge in that frame
//! wherever the disc is clipped, and the weights took it for detail: a
//! blown specular came out ringed with the defocused frames' rims and a
//! dark ring between them. Once a placed frame has a clip, the placing
//! pass also keeps, at quarter size, the darkest frame's level at each
//! place and the brightest that frame holds within reach; in the blend,
//! a frame much brighter than the darkest, its excess joined to such a
//! source and itself at the clip where the darkest is not, is spilling,
//! and its weights are held down there at every level. Only at the
//! clip: a glow under it, or a dark object with a bright ground leaking
//! in, is left as it was. See `spill`. At any count over one; at a
//! selectivity of 0 neither this nor the prior is heard, and a stack
//! with no clip merges as it did.
//!
//! What was considered and is not here: shrinking each frame's weight
//! map by a morphological erosion the width of the blur, so that a
//! frame is never trusted right up to the edge of where it is sharp.
//! It would take the halo further down and it would eat real detail
//! at every edge narrower than the erosion, and the width it wants is
//! the blur radius, which is not known — so it was not written. The
//! honest version of it is a depth map, which is its own project.
//!
//! Tried and measured: an
//! exponent on the sharpness map itself, to make the full-resolution
//! weights pick a frame more decisively. At 1.5 it is a rounding error
//! better and at 2 and above the merge falls apart, one frame winning
//! whole regions it should be sharing; the error against an all-sharp
//! frame goes from 0.011 to 0.030 to 0.049. The map is already a
//! squared quantity — it is the energy of a Laplacian, not its
//! magnitude — which is most of why another power is too much.
//!
//! **Coverage.** A frame warped onto the reference does not cover all
//! of it; the shift and the scale leave a margin. The result says how
//! many frames covered each pixel ([`StackReport::coverage`]), so a
//! caller can crop to where the whole stack was rather than to where
//! only the reference was. The reference covers everything, so the
//! count is never zero and the merge never has a hole.
//!
//! Everything here is CPU. A stack is a one-off, as §71 said. On this
//! machine it costs 0.55 to 0.7 s a frame at 24 megapixels, run to
//! run, and about 1.5 s at 45: five frames of 6000x4000 in 2.7 to
//! 3.9 s, ten in 5.4 to 7.0, roughly linear in the count with a
//! fraction of a second of fixed cost for the accumulators. Not a
//! viewport concern, and no case yet for a GPU version.
//!
//! **Memory.** The merge's own share is the three accumulator pyramids
//! — the weighted bands, the weights and the unweighted bands the
//! flat-region fallback needs — and one frame's pyramid at a time,
//! with the prior's block counts beside them (about 1.6 bytes a pixel,
//! whatever the count) and, in a stack with a clip, the spill's six
//! quarter-size planes (about 1.5 bytes).
//! Nothing else is held across frames: the luminance planes are taken
//! and dropped as they are used, three at a time in the chain and one
//! at a time everywhere else, and the Laplacian pyramid takes the
//! warped frame rather than copying it. [`stack`] and [`stack_camera`]
//! are handed every frame and so hold them all, 12 bytes a pixel a
//! frame; [`stack_camera_from`] reads them, once to score and place
//! them and once to blend them, and holds none, so a stack of a
//! hundred frames needs what a stack of two does.

use rayon::prelude::*;

use crate::error::{Error, Result};
use crate::image::{CameraImage, WorkingImage};
use crate::register::{self, Edge, Fit, Kernel, Transform};
use crate::sharpness;

#[cfg(test)]
mod bed;
#[cfg(test)]
mod breathing;
#[cfg(test)]
mod halo_bed;
#[cfg(test)]
mod in_memory;
mod prior;
#[cfg(test)]
mod scene_bed;
mod spill;

/// Which frame the others are put onto.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Reference {
    /// The middle of the sequence: the frame nearest in magnification
    /// to all the others, since focus breathing runs one way through
    /// a stack. The default.
    #[default]
    Middle,
    /// The frame with the most Laplacian contrast over the whole
    /// picture.
    Sharpest,
    /// This frame, by its position in the slice.
    Index(usize),
}

/// How a stack is merged.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Options {
    pub reference: Reference,
    /// How each frame is put onto the reference. A similarity by
    /// default: focus breathing is a change of scale, so a
    /// translation is not enough. Each link refined by the phase of
    /// small patches ([`register::Refine::Phase`]), which a difference
    /// in defocus does not move: the gradient fit alone reads part of
    /// one as motion, the same way at every link, and down a chain it
    /// adds up.
    pub register: register::Options,
    /// Radius, in pixels, of the window the Laplacian energy is
    /// averaged over to make the sharpness map. Small enough to follow
    /// a subject's outline, large enough that noise does not decide.
    pub sharpness_radius: usize,
    /// Most pyramid levels.
    pub max_levels: usize,
    /// The coarsest level keeps at least this many pixels on its short
    /// side.
    pub min_side: usize,
    /// The residual a link between two frames may have and still be
    /// believed. It is not [`crate::register::ALIGNED_RESIDUAL`]:
    /// that threshold is for two frames of one picture, and two
    /// frames of a focus stack differ by a defocus no transform takes
    /// out. See the module's note.
    pub max_residual: f32,
    /// How far a link may move a frame's corners, as a fraction of
    /// the frame's diagonal, before it is refused however good its
    /// residual. A focus stack is one camera that did not go
    /// anywhere; a fit that says otherwise found something else.
    pub max_motion: f64,
    /// How much a frame's contrast *in a band* adds to its weight in
    /// that band: 0 is Mertens's weighted average of the bands, and
    /// larger leans toward taking each band from the frame with the
    /// most to say in it, in the manner of Burt and Kolczynski.
    ///
    /// It is what keeps the detail. At 0 the weights come from the
    /// full-resolution map alone, and a frame that is merely blurred
    /// rather than featureless still holds a fifth of the weight where
    /// another frame is sharp, so the merged band is a fifth of the
    /// way back toward blurred: measured on the synthetic stack, the
    /// merge reaches 83% to 90% of the best frame's sharpness in that
    /// frame's own band. At 2 it reaches 92% to 95%, at 4, 94% to 97%.
    ///
    /// What it costs is the averaging. Where every frame is equally
    /// sharp — most of a stack, most of the time — a weight that
    /// follows the band's contrast follows the noise in it, and the
    /// merge stops being an average of `n` frames. With white noise a
    /// three-hundredth of the range on every frame, the merged frame's
    /// own Laplacian energy goes from 0.0156 at 0 to 0.0200 at 2 and
    /// 0.0243 at 8, against 0.0319 for a single frame: at 2 the stack
    /// is still worth two and a half frames of averaging, at 8 barely
    /// one. Two is the default for that reason.
    ///
    /// At 0 the stack's prior (see the module's note on faint texture)
    /// stands down too, so 0 stays the plain weighted average of the
    /// full-resolution map; above 0 the prior weighs the finest bands
    /// beside it.
    pub selectivity: f32,
    /// Radius the band contrast is smoothed over before the
    /// selectivity exponent, in that level's own pixels, so the
    /// selection within a band is not made pixel by pixel. Between 0
    /// and 4 it changes nothing measurable; 2 is a middle.
    pub band_radius: usize,
    /// Added to the band contrast before the exponent, in the samples'
    /// own units: where every frame is flat it is what makes them
    /// weigh the same rather than divide by nothing.
    pub band_floor: f32,
    /// The weight a frame keeps where it has no sharpness at all, as a
    /// fraction of that frame's mean sharpness. It is what makes a
    /// flat sky the average of the stack — which is also its
    /// noise divided by the root of the count — rather than a coin
    /// toss between frames.
    pub weight_floor: f32,
    /// Whether a frame's weights are held down where it holds the
    /// clipped spill of a blown highlight another frame keeps in place
    /// (the module's note on a bright edge's spill). On by default;
    /// heard only above a selectivity of 0. Off, a stack of fewer than
    /// eight frames merges as it did before it.
    pub spill: bool,
    /// Whether the report keeps the blend's weights
    /// ([`StackReport::weights`]): each level's winning frame and its
    /// share at every pixel, and each frame's share of the weight. Off
    /// by default, and then nothing is held for it; a diagnostic, about
    /// 8 bytes a pixel more while the blend runs. The picture is the
    /// same either way.
    pub keep_weights: bool,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            reference: Reference::Middle,
            register: register::Options {
                model: register::Model::Similarity,
                refine: register::Refine::Phase,
                ..Default::default()
            },
            sharpness_radius: 4,
            max_levels: 12,
            min_side: 32,
            max_residual: 0.6,
            max_motion: 0.05,
            selectivity: 2.0,
            band_radius: 2,
            band_floor: 1e-4,
            weight_floor: 0.01,
            spill: true,
            keep_weights: false,
        }
    }
}

/// Why a frame is not in the merge.
#[derive(Debug, Clone, PartialEq)]
pub enum Dropped {
    /// The fit could not be made at all: no structure, no overlap, a
    /// singular step.
    NoFit(String),
    /// A fit was made and is not to be believed: its residual is over
    /// [`Options::max_residual`].
    NotAligned {
        residual: f32,
        overlap: f32,
        threshold: f32,
    },
    /// A fit was made and moves the frame further than a stack's
    /// frames move: over [`Options::max_motion`] of the diagonal.
    TooFar { pixels: f64, limit: f64 },
}

impl std::fmt::Display for Dropped {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Dropped::NoFit(why) => write!(f, "no fit: {why}"),
            Dropped::NotAligned {
                residual,
                overlap,
                threshold,
            } => write!(
                f,
                "not aligned: residual {residual:.4} over {:.1}% of the frame, \
                 against a threshold of {threshold:.2}",
                overlap * 100.0,
            ),
            Dropped::TooFar { pixels, limit } => write!(
                f,
                "the fit moves the frame {pixels:.0} px, past the {limit:.0} px \
                 a stack's frames move"
            ),
        }
    }
}

/// What became of one frame of the stack.
#[derive(Debug, Clone, PartialEq)]
pub struct FrameReport {
    /// Its position in the slice handed to [`stack`].
    pub index: usize,
    /// Whether it is the frame the others were put onto.
    pub reference: bool,
    /// The root-mean-square Laplacian of its log luminance: contrast
    /// per pixel, in stops, over the whole frame. Higher is sharper,
    /// and it is what [`Reference::Sharpest`] compares.
    pub sharpness: f32,
    /// The frame this one was fitted against: its neighbor toward
    /// the reference, or the nearest frame that way whose own link
    /// held. None for the reference.
    pub against: Option<usize>,
    /// That fit. Its residual is the number that says whether to
    /// believe the link; its transform is onto `against`, not onto
    /// the reference.
    pub fit: Option<Fit>,
    /// Onto the reference: this frame's links composed down the
    /// chain. The identity for the reference, and for a frame that
    /// was dropped.
    pub transform: Transform,
    /// Why it is not in the merge; none when it is.
    pub dropped: Option<Dropped>,
}

impl FrameReport {
    /// Whether this frame is in the merged picture.
    pub fn used(&self) -> bool {
        self.dropped.is_none()
    }
}

/// What a merge did, beside the picture.
#[derive(Debug, Clone, PartialEq)]
pub struct StackReport {
    pub width: usize,
    pub height: usize,
    /// Which frame the others were put onto.
    pub reference: usize,
    /// One per frame handed in, in that order.
    pub frames: Vec<FrameReport>,
    /// Pyramid levels the blend used.
    pub levels: usize,
    /// How many frames covered each pixel of the result, row-major.
    /// Never zero: the reference covers all of itself.
    pub coverage: Vec<u16>,
    /// Whether the placing pass heard a placed frame at its clip, and
    /// gathered the spill ([`Options::spill`]): what a stack made again
    /// is told, so that one without is not read for it.
    pub clipped: bool,
    /// The blend's weights, when [`Options::keep_weights`] asked: one
    /// entry a pyramid level, full resolution first.
    pub weights: Option<Vec<LevelWeights>>,
}

/// One pyramid level's weights as the blend took them: a diagnostic.
#[derive(Debug, Clone, PartialEq)]
pub struct LevelWeights {
    pub width: usize,
    pub height: usize,
    /// At each pixel, the frame (its index in the stack) with the
    /// largest weight; `u16::MAX` where no frame had any.
    pub winner: Vec<u16>,
    /// At each pixel, that frame's share of the weight, 0 to 1: near 1
    /// where one frame decides, near one over the count where the
    /// stack is averaged.
    pub share: Vec<f32>,
    /// Each frame's share of the level's weight, over the whole level,
    /// by index; 0 for a frame not blended.
    pub frame_share: Vec<f64>,
}

impl StackReport {
    /// How many frames are in the merge.
    pub fn used(&self) -> usize {
        self.frames.iter().filter(|f| f.used()).count()
    }

    /// Where every frame in the merge landed: the region a caller
    /// should crop to if it wants no pixel that only some of the stack
    /// saw.
    pub fn fully_covered(&self) -> Vec<bool> {
        let all = self.used() as u16;
        self.coverage.iter().map(|&c| c >= all).collect()
    }

    /// The fraction of the frame every frame in the merge covered.
    pub fn full_coverage_fraction(&self) -> f32 {
        if self.coverage.is_empty() {
            return 0.0;
        }
        let all = self.used() as u16;
        let n = self.coverage.iter().filter(|&&c| c >= all).count();
        n as f32 / self.coverage.len() as f32
    }
}

/// Merge developed working-space frames of one scene into the picture
/// that is sharp everywhere.
///
/// The frames must all be the same size — one camera, one crop — and
/// there must be at least one. The result is in the reference frame's
/// geometry.
pub fn stack(frames: &[WorkingImage], options: &Options) -> Result<(WorkingImage, StackReport)> {
    let (width, height) = one_size(frames.iter().map(|f| (f.width, f.height)))?;
    let samples: Vec<&[f32]> = frames.iter().map(|f| f.data.as_slice()).collect();
    let (data, report) = merge(&samples, width, height, WORKING_LUMA, options)?;
    Ok((WorkingImage::from_data(width, height, data)?, report))
}

/// [`stack`] one step earlier in the pipeline: camera-space frames,
/// straight from [`crate::demosaic`], merged in the space a linear DNG
/// stores, so the result can be written as one.
///
/// The merge is the same. What differs is the weighting the luminance
/// is taken with, everywhere it is taken — the registration's planes,
/// the frame scores and the sharpness maps alike: the mosaic's own,
/// green counted twice, since camera RGB has no colorimetry on it yet
/// and the three channels are not balanced against each other.
pub fn stack_camera(
    frames: &[CameraImage],
    options: &Options,
) -> Result<(CameraImage, StackReport)> {
    let (width, height) = one_size(frames.iter().map(|f| (f.width, f.height)))?;
    let samples: Vec<&[f32]> = frames.iter().map(|f| f.data.as_slice()).collect();
    let (data, report) = merge(&samples, width, height, CAMERA_LUMA, options)?;
    Ok((CameraImage::from_data(width, height, data)?, report))
}

/// Where a merge read from its frames ([`stack_camera_from`]) is, for
/// a caller to say. Said before the frame it names is read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    /// The `index`th frame read of `of` (from 1), in the first pass:
    /// scored, and placed against its neighbor unless the reference is
    /// [`Reference::Sharpest`], which wants every score first.
    Reading { index: usize, of: usize },
    /// The frames read are being placed onto the reference: at once
    /// for most references, a second pass for the sharpest.
    Placing,
    /// The `index`th frame of the `of` the merge uses is being read
    /// again and blended in.
    Blending { index: usize, of: usize },
}

/// [`stack_camera`] with the frames read as the merge wants them rather
/// than held: `count` frames, frame `k` given by `read(k)` as often as
/// the merge asks for it, the same samples each time. What it holds
/// does not grow with the count: one frame's working set and the
/// accumulators, and of each frame no pixel, only its score, its fit,
/// and its transform.
///
/// Each frame is read twice: once to score it and place it, once to
/// blend it, in its own order, so that the sums come out as
/// [`stack_camera`]'s do, bit for bit. With [`Reference::Sharpest`] it
/// is read three times, since the reference is not known until every
/// frame is scored. `step` is told each read before it is made.
pub fn stack_camera_from<E: From<Error>>(
    count: usize,
    mut read: impl FnMut(usize) -> std::result::Result<CameraImage, E>,
    mut step: impl FnMut(Step),
    options: &Options,
) -> std::result::Result<(CameraImage, StackReport), E> {
    let mut read = |k: usize| read(k).map(|f| (f.width, f.height, f.data));
    let (width, height, data, report) =
        merge_from(count, CAMERA_LUMA, options, &mut read, &mut step)?;
    Ok((CameraImage::from_data(width, height, data)?, report))
}

/// [`stack_camera_from`] with every frame's place given rather than
/// found: `placed[k]` is frame `k`'s transform onto frame `reference`,
/// none for a frame left out. Nothing is scored or fitted; each frame
/// the merge uses is blended where it is put, so the picture is the one
/// [`stack_camera_from`] made, to the bit, when the places are the ones
/// it found. For a stack made again from what it kept.
///
/// Above a selectivity of 0 (with [`Options::spill`] on and `clipped`,
/// what [`StackReport::clipped`] said of the first merge, or at least
/// `prior::MIN_FRAMES`, 8, frames placed, where the stack's prior has a
/// say) what the placing pass gathered is gathered again as it gathered
/// it: each frame the merge uses read in the chain's order, each read
/// said as [`Step::Reading`] of the frames used, then
/// [`Step::Placing`], then the blends. Such a frame is read twice, and
/// its first read should be what the placing pass read. Otherwise each
/// is read once, to be blended. The report's
/// scores and fits are left empty; a frame left out is
/// [`Dropped::NoFit`].
pub fn stack_camera_placed<E: From<Error>>(
    reference: usize,
    placed: &[Option<Transform>],
    clipped: bool,
    mut read: impl FnMut(usize) -> std::result::Result<CameraImage, E>,
    mut step: impl FnMut(Step),
    options: &Options,
) -> std::result::Result<(CameraImage, StackReport), E> {
    let n = placed.len();
    if placed.get(reference).is_none_or(Option::is_none) {
        return Err(Error::Unsupported(format!(
            "frame {reference} is no placed frame of a stack of {n}"
        ))
        .into());
    }
    let mut read = |k: usize| read(k).map(|f| (f.width, f.height, f.data));
    let mut frames = Frames {
        read: &mut read,
        first: None,
    };
    let used: Vec<(usize, Transform)> = placed
        .iter()
        .enumerate()
        .filter_map(|(k, t)| Some((k, (*t)?)))
        .collect();
    // What the placing pass heard, as it heard it: the same frames in
    // the same order, the reference and then the chain's, each measured
    // as read and put by its transform. Only the placing pass's read
    // tells a clip, and the blend's may be another picture (a caller's
    // highlights rebuilt over the clip), so a stack whose first merge
    // heard none (`clipped`) is not read for the spill.
    let mut listen = Listen::of(options, used.len());
    listen.spill &= clipped;
    let (heard, clipped) = if listen.any() {
        gather_placed(&mut frames, reference, placed, options, listen, &mut step)?
    } else {
        (Heard::default(), false)
    };
    let mut blend: Option<Blend> = None;
    for (i, &(k, transform)) in used.iter().enumerate() {
        step(Step::Blending {
            index: i + 1,
            of: used.len(),
        });
        let (w, h, frame) = frames.get(k)?;
        blend
            .get_or_insert_with(|| Blend::new(w, h, n, options))
            .add_measured(k, frame, transform, CAMERA_LUMA, options, &heard);
    }
    let blend = blend.expect("the reference is placed");
    let (width, height, levels) = (blend.width, blend.height, blend.sizes.len());
    let (out, coverage, weights) = blend.finish();
    let report = StackReport {
        weights,
        clipped,
        width,
        height,
        reference,
        frames: placed
            .iter()
            .enumerate()
            .map(|(index, t)| FrameReport {
                index,
                reference: index == reference,
                sharpness: 0.0,
                against: None,
                fit: None,
                transform: t.unwrap_or(Transform::IDENTITY),
                dropped: t
                    .is_none()
                    .then(|| Dropped::NoFit("left out when it was first stacked".into())),
            })
            .collect(),
        levels,
        coverage,
    };
    Ok((CameraImage::from_data(width, height, out)?, report))
}

/// The working space's luminance weights, as
/// [`crate::register::luminance`] has them.
const WORKING_LUMA: [f32; 3] = [0.2627, 0.6780, 0.0593];

/// A mosaic's own weighting, as [`crate::register::camera_luminance`]
/// has it: green twice, since camera RGB has no colorimetry yet.
const CAMERA_LUMA: [f32; 3] = [0.25, 0.5, 0.25];

/// One plane from interleaved RGB.
fn luminance_of(samples: &[f32], luma: [f32; 3]) -> Vec<f32> {
    samples
        .par_chunks(CHANNELS)
        .map(|px| luma[0] * px[0] + luma[1] * px[1] + luma[2] * px[2])
        .collect()
}

fn one_size(sizes: impl Iterator<Item = (usize, usize)>) -> Result<(usize, usize)> {
    let mut first = None;
    for (n, size) in sizes.enumerate() {
        match first {
            None => first = Some(size),
            Some(one) if one == size => {}
            Some((w, h)) => {
                return Err(Error::Unsupported(format!(
                    "a stack wants frames of one size: frame 0 is {w}x{h} and frame {n} is {}x{}",
                    size.0, size.1
                )));
            }
        }
    }
    let (w, h) = first.ok_or_else(|| Error::Unsupported("a stack of no frames".into()))?;
    if w < 3 || h < 3 {
        return Err(Error::Unsupported(format!("{w}x{h} is too small to stack")));
    }
    Ok((w, h))
}

const CHANNELS: usize = 3;

/// A merge of frames held by the caller: [`merge_from`] reading each
/// from the slice, a copy at a time.
fn merge(
    frames: &[&[f32]],
    width: usize,
    height: usize,
    luma: [f32; 3],
    options: &Options,
) -> Result<(Vec<f32>, StackReport)> {
    for (n, f) in frames.iter().enumerate() {
        if f.len() != width * height * CHANNELS {
            return Err(Error::Unsupported(format!(
                "frame {n} has {} samples, not the {} a {width}x{height} RGB frame has",
                f.len(),
                width * height * CHANNELS
            )));
        }
    }
    let mut read = |k: usize| Ok::<_, Error>((width, height, frames[k].to_vec()));
    let (_, _, data, report) = merge_from(frames.len(), luma, options, &mut read, &mut |_| {})?;
    Ok((data, report))
}

/// A frame as read: its width, its height, and its interleaved RGB.
type Read = (usize, usize, Vec<f32>);

/// The frames as the merge reads them, each checked against the first
/// read for its size.
struct Frames<'a, E> {
    read: &'a mut dyn FnMut(usize) -> std::result::Result<Read, E>,
    /// The first frame read, and its size.
    first: Option<(usize, usize, usize)>,
}

impl<E: From<Error>> Frames<'_, E> {
    fn get(&mut self, index: usize) -> std::result::Result<(usize, usize, Vec<f32>), E> {
        let (w, h, data) = (self.read)(index)?;
        match self.first {
            None => {
                if w < 3 || h < 3 {
                    return Err(Error::Unsupported(format!("{w}x{h} is too small to stack")).into());
                }
                self.first = Some((index, w, h));
            }
            Some((_, fw, fh)) if (fw, fh) == (w, h) => {}
            Some((first, fw, fh)) => {
                return Err(Error::Unsupported(format!(
                    "a stack wants frames of one size: frame {first} is {fw}x{fh} and frame \
                     {index} is {w}x{h}"
                ))
                .into());
            }
        }
        if data.len() != w * h * CHANNELS {
            return Err(Error::Unsupported(format!(
                "frame {index} has {} samples, not the {} a {w}x{h} RGB frame has",
                data.len(),
                w * h * CHANNELS
            ))
            .into());
        }
        Ok((w, h, data))
    }
}

/// Which of the placing pass's words on the frames a merge gathers: the
/// prior's ([`prior`]) and the spill's ([`spill`]).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct Listen {
    prior: bool,
    spill: bool,
}

impl Listen {
    /// What a merge of `placed` frames under `options` gathers. Neither
    /// at a selectivity of 0, the plain weighted average that setting
    /// promises; the prior only in a stack long enough for a median.
    fn of(options: &Options, placed: usize) -> Self {
        let selective = options.selectivity > 0.0;
        Self {
            prior: selective && placed >= prior::MIN_FRAMES,
            spill: selective && options.spill && placed >= 2,
        }
    }

    fn any(self) -> bool {
        self.prior || self.spill
    }
}

/// What the placing pass took of one frame for the blend.
#[derive(Default)]
struct Taken {
    /// The frame's index in the stack.
    index: usize,
    blocks: Option<Vec<prior::Blocks>>,
    /// Whether the frame is at its own clip anywhere.
    clips: bool,
    coarse: Option<spill::Coarse>,
}

/// The spill's part of the gathering. Only a frame at the clip is held
/// ([`spill`]), so its planes are gathered only once one is read: until
/// then the frames are listed, and the first at the clip has those
/// before it read again, in their order, for the spill alone. What is
/// gathered is what gathering every frame would gather, whichever frame
/// clips first: the same frames in the same order, and the prior's
/// skips the same, since a frame without a clip has none.
enum Spilling {
    /// Not listened for.
    Deaf,
    /// No frame at the clip yet: those gathered, by index and place.
    Waiting(Vec<(usize, Transform)>),
    Heard(spill::Gathered),
}

/// The placing pass's words, gathered a frame at a time.
struct Gathering {
    width: usize,
    height: usize,
    prior: Option<prior::Gathered>,
    spill: Spilling,
}

impl Gathering {
    fn new(width: usize, height: usize, listen: Listen) -> Self {
        Self {
            width,
            height,
            prior: listen.prior.then(|| prior::Gathered::new(width, height)),
            spill: if listen.spill {
                Spilling::Waiting(Vec::new())
            } else {
                Spilling::Deaf
            },
        }
    }

    /// Whether the spill is being gathered: every frame's planes wanted.
    fn hearing(&self) -> bool {
        matches!(self.spill, Spilling::Heard(_))
    }

    /// A frame at the clip is read: the spill gathered from here on, and
    /// the frames gathered before it, by index and place, to be read
    /// again for it ([`Gathering::again`]) before the frame is added.
    fn wake(&mut self) -> Vec<(usize, Transform)> {
        match &mut self.spill {
            Spilling::Waiting(seen) => {
                let seen = std::mem::take(seen);
                self.spill = Spilling::Heard(spill::Gathered::new(self.width, self.height));
                seen
            }
            _ => Vec::new(),
        }
    }

    /// A frame gathered before the spill woke, read again: the spill's
    /// part of it, the prior's having been taken (with no skips, since
    /// a frame without a clip has none).
    fn again(&mut self, coarse: &spill::Coarse, onto: &Transform) {
        if let Spilling::Heard(s) = &mut self.spill {
            let _ = s.add(coarse, onto);
        }
    }

    /// Frame `index`, taken, put by `onto`.
    fn add(&mut self, index: usize, taken: Taken, onto: &Transform) {
        // The spill first: it says which of the frame's blocks the
        // prior is to believe.
        let roles = match (&mut self.spill, &taken.coarse) {
            (Spilling::Heard(s), Some(d)) => Some(s.add(d, onto)),
            (Spilling::Waiting(seen), _) => {
                seen.push((index, *onto));
                None
            }
            _ => None,
        };
        if let Some(p) = &mut self.prior {
            p.add(&taken.blocks.unwrap_or_default(), onto, roles.as_deref());
        }
    }

    /// What was heard, once `placed` frames are placed: no spill where
    /// no frame was at the clip.
    fn finish(self, placed: usize) -> Heard {
        Heard {
            prior: found(self.prior, placed),
            spill: match self.spill {
                Spilling::Heard(s) if placed >= 2 => Some(s.finish()),
                _ => None,
            },
        }
    }
}

/// The frames placed since a placed frame woke the spill, added: the
/// frames placed before it read again for the spill first.
fn settle<E: From<Error>>(
    frames: &mut Frames<'_, E>,
    gathering: &std::cell::RefCell<Option<Gathering>>,
    pending: &std::cell::RefCell<Vec<(Taken, Transform)>>,
    luma: [f32; 3],
    options: &Options,
) -> std::result::Result<(), E> {
    let pending = pending.take();
    let mut gathering = gathering.borrow_mut();
    let Some(g) = gathering.as_mut() else {
        return Ok(());
    };
    for (taken, onto) in pending {
        if taken.clips {
            for (j, before) in g.wake() {
                let (w, h, frame) = frames.get(j)?;
                let lum = luminance_of(&frame, luma);
                drop(frame);
                g.again(&coarse_of(&lum, w, h, options), &before);
            }
        }
        g.add(taken.index, taken, &onto);
    }
    Ok(())
}

/// The placing pass gathered again for frames put by `placed` onto
/// `reference`: each read in the chain's order, said as
/// [`Step::Reading`], measured, and added; the first frame at its clip
/// has those before it read again for the spill, unsaid.
fn gather_placed<E: From<Error>>(
    frames: &mut Frames<'_, E>,
    reference: usize,
    placed: &[Option<Transform>],
    options: &Options,
    listen: Listen,
    step: &mut dyn FnMut(Step),
) -> std::result::Result<(Heard, bool), E> {
    let n = placed.len();
    let used = placed.iter().filter(|p| p.is_some()).count();
    let mut gathering: Option<Gathering> = None;
    let order = std::iter::once(reference).chain(chain_orders(n, reference).into_iter().flatten());
    let order = order.filter_map(|k| Some((k, placed[k]?)));
    for (i, (k, transform)) in order.enumerate() {
        step(Step::Reading {
            index: i + 1,
            of: used,
        });
        let (w, h, frame) = frames.get(k)?;
        let lum = luminance_of(&frame, CAMERA_LUMA);
        drop(frame);
        let g = gathering.get_or_insert_with(|| Gathering::new(w, h, listen));
        let (_, taken) = measure(&lum, w, h, options, listen, g.hearing());
        drop(lum);
        if taken.clips {
            for (j, onto) in g.wake() {
                let (w, h, frame) = frames.get(j)?;
                let lum = luminance_of(&frame, CAMERA_LUMA);
                drop(frame);
                g.again(&coarse_of(&lum, w, h, options), &onto);
            }
        }
        g.add(k, taken, &transform);
    }
    step(Step::Placing);
    let clipped = gathering.as_ref().is_some_and(Gathering::hearing);
    Ok((
        gathering.map(|g| g.finish(used)).unwrap_or_default(),
        clipped,
    ))
}

/// What the blend is told of the stack.
#[derive(Default)]
struct Heard {
    prior: Option<prior::Prior>,
    spill: Option<spill::Spill>,
}

/// The frame's score (the RMS Laplacian of its log luminance, which
/// every frame gets whatever else happens: it picks the reference, and
/// a caller is shown it), and what the placing pass takes of it for
/// `listen`; the spill's planes only where the frame is at its clip or
/// `hearing`, the spill being gathered already.
fn measure(
    lum: &[f32],
    width: usize,
    height: usize,
    options: &Options,
    listen: Listen,
    hearing: bool,
) -> (f32, Taken) {
    let log = register::log_plane(lum, options.register.floor_stops);
    let energy = sharpness::laplacian_energy(&log, width, height);
    let score = (energy.iter().map(|&e| e as f64).sum::<f64>() / energy.len() as f64).sqrt() as f32;
    let clips = listen.spill && spill::clips(&log, width, height);
    let taken = Taken {
        blocks: listen
            .prior
            .then(|| prior::blocks(&log, &energy, width, height)),
        clips,
        coarse: (listen.spill && (hearing || clips))
            .then(|| spill::coarse(&log, &energy, width, height, None, clips)),
        ..Taken::default()
    };
    (score, taken)
}

/// A frame read again for the spill alone: its coarse planes as
/// [`measure`] takes them.
fn coarse_of(lum: &[f32], width: usize, height: usize, options: &Options) -> spill::Coarse {
    let log = register::log_plane(lum, options.register.floor_stops);
    let energy = sharpness::laplacian_energy(&log, width, height);
    spill::coarse(
        &log,
        &energy,
        width,
        height,
        None,
        spill::clips(&log, width, height),
    )
}

/// The merge, its frames read rather than held.
///
/// The first pass reads every frame in the chain's order — the
/// reference, then outward from it one way and then the other — scoring
/// each and fitting it against the last frame that held, so no more
/// than three luminance planes are live: the reference's, kept for the
/// second direction, the anchor's, and the frame's being fitted. The
/// second pass reads the frames the merge uses in their own order and
/// blends each into the accumulators as it comes, which is the order
/// the sums were always taken in. Nothing of a frame survives its read
/// but its score and its link.
fn merge_from<E: From<Error>>(
    count: usize,
    luma: [f32; 3],
    options: &Options,
    read: &mut dyn FnMut(usize) -> std::result::Result<Read, E>,
    step: &mut dyn FnMut(Step),
) -> std::result::Result<Merged, E> {
    if count == 0 {
        return Err(Error::Unsupported("a stack of no frames".into()).into());
    }
    let mut frames = Frames { read, first: None };
    let n = count;
    let mut sharpness = vec![0.0f32; n];
    let mut reads = 0usize;

    let sharpest = options.reference == Reference::Sharpest;
    // What the placing pass gathers; at a selectivity of 0 the merge is
    // the plain weighted average that setting promises, and nothing is
    // gathered or used.
    let gathering: std::cell::RefCell<Option<Gathering>> = std::cell::RefCell::new(None);
    // The placing pass's words, only where they can be used: above a
    // selectivity of 0, and the prior in a stack long enough for a
    // median.
    let listen = Listen::of(options, n);
    let reference = match options.reference {
        Reference::Middle => n / 2,
        Reference::Index(i) => {
            if i >= n {
                return Err(Error::Unsupported(format!(
                    "frame {i} asked for as the reference of a stack of {n}"
                ))
                .into());
            }
            i
        }
        Reference::Sharpest => {
            // A pass of its own: the chain starts from the reference,
            // and the reference is the best score.
            for (i, s) in sharpness.iter_mut().enumerate() {
                reads += 1;
                step(Step::Reading {
                    index: reads,
                    of: n,
                });
                let (w, h, frame) = frames.get(i)?;
                let lum = luminance_of(&frame, luma);
                drop(frame);
                *s = measure(&lum, w, h, options, Listen::default(), false).0;
            }
            sharpness
                .iter()
                .enumerate()
                .max_by(|a, b| a.1.total_cmp(b.1))
                .map(|(i, _)| i)
                .unwrap_or(0)
        }
    };
    if sharpest {
        step(Step::Placing);
    }

    // A placed frame at its clip wakes the spill, and the frames placed
    // before it are read again for it, which the fit's reads cannot
    // wait on: it is held here, with any placed after it, until the
    // next read or the fit's end. Only a placed frame wakes it, as in a
    // stack made again, which reads only those.
    let pending: std::cell::RefCell<Vec<(Taken, Transform)>> = std::cell::RefCell::new(Vec::new());
    let place = |taken: Taken, onto: &Transform| {
        if let Some(g) = gathering.borrow_mut().as_mut() {
            let mut pending = pending.borrow_mut();
            if !pending.is_empty() || (taken.clips && !g.hearing()) {
                pending.push((taken, *onto));
            } else {
                g.add(taken.index, taken, onto);
            }
        }
    };
    // Each frame's luminance as the chain reaches it, scored on the way
    // unless the scoring pass has been.
    type Measured = (usize, usize, Vec<f32>, Taken);
    let mut lum_of = |i: usize| -> std::result::Result<Measured, E> {
        settle(&mut frames, &gathering, &pending, luma, options)?;
        if !sharpest {
            reads += 1;
            step(Step::Reading {
                index: reads,
                of: n,
            });
        }
        let (w, h, frame) = frames.get(i)?;
        let lum = luminance_of(&frame, luma);
        drop(frame);
        let hearing = gathering.borrow().as_ref().is_some_and(Gathering::hearing);
        let (s, mut taken) = measure(&lum, w, h, options, listen, hearing);
        taken.index = i;
        if !sharpest {
            sharpness[i] = s;
        }
        Ok((w, h, lum, taken))
    };
    let (width, height, reference_lum, reference_taken) = lum_of(reference)?;
    if listen.any() {
        gathering.replace(Some(Gathering::new(width, height, listen)));
        place(reference_taken, &Transform::IDENTITY);
    }
    let chain = fit_chain(
        n,
        width,
        height,
        reference,
        &reference_lum,
        options,
        |i| lum_of(i).map(|(_, _, lum, taken)| (lum, taken)),
        place,
    )?;
    drop(reference_lum);
    settle(&mut frames, &gathering, &pending, luma, options)?;
    let placed = chain.dropped.iter().filter(|d| d.is_none()).count();
    let gathering = gathering.into_inner();
    let clipped = gathering.as_ref().is_some_and(Gathering::hearing);
    let heard = gathering.map(|g| g.finish(placed)).unwrap_or_default();
    if !sharpest {
        step(Step::Placing);
    }

    let reports: Vec<FrameReport> = (0..n)
        .map(|index| FrameReport {
            index,
            reference: index == reference,
            sharpness: sharpness[index],
            against: chain.against[index],
            fit: chain.fits[index],
            transform: chain.onto[index],
            dropped: chain.dropped[index].clone(),
        })
        .collect();

    let mut blend = Blend::new(width, height, n, options);
    let used = reports.iter().filter(|r| r.used()).count();
    for (k, report) in reports.iter().filter(|r| r.used()).enumerate() {
        step(Step::Blending {
            index: k + 1,
            of: used,
        });
        let (_, _, frame) = frames.get(report.index)?;
        blend.add_measured(report.index, frame, report.transform, luma, options, &heard);
    }
    let levels = blend.sizes.len();
    let (out, coverage, weights) = blend.finish();

    Ok((
        width,
        height,
        out,
        StackReport {
            width,
            height,
            reference,
            frames: reports,
            levels,
            coverage,
            clipped,
            weights,
        },
    ))
}

/// What [`merge_from`] gives: the size, the merged samples, and the
/// report.
type Merged = (usize, usize, Vec<f32>, StackReport);

/// The prior from the evidence gathered, when `placed` frames are
/// enough for a median.
fn found(evidence: Option<prior::Gathered>, placed: usize) -> Option<prior::Prior> {
    let prior = evidence
        .filter(|_| placed >= prior::MIN_FRAMES)
        .map(prior::Gathered::finish);
    if let Some(p) = &prior {
        log::debug!(
            "stack: the stack's prior has a say in {:.1}% of the picture",
            p.trusted() * 100.0
        );
    }
    prior
}

/// The blend's accumulators, one frame added at a time.
///
/// Unnormalized weights, renormalized level by level against the
/// weight that actually landed there. Each frame's full-resolution
/// weight map is carried down its own Gaussian pyramid and used as it
/// comes, and the sum of the weights is accumulated beside the sum of
/// the weighted bands; the division happens once, at the end.
///
/// This is *not* Mertens's order, which normalizes the maps against
/// each other at full resolution and then builds the pyramids, so that
/// every level's weights already sum to one. The two are not the same
/// thing: the effective weight here is `G(w_i) / sum_j G(w_j)` where
/// Mertens's is `G(w_i / sum_j w_j)`, and a blur of a ratio is not the
/// ratio of blurs. Measured on the synthetic stack, the effective
/// per-frame weights part company by up to 0.18 at levels 1 to 3.
///
/// It is kept because what the seam argument needs is true of both and
/// the differences do not matter. At level 0 they are identical, the
/// pyramid being the identity there, so the detail is selected exactly
/// as Mertens selects it. At every level the result is a convex
/// combination of the frames' own bands — nonnegative weights over
/// their own sum — so nothing can overshoot and the brightness is a
/// weighted mean of the frames' and not a scaling of it. Both carry the
/// weight map down a pyramid, which is the whole of why a seam is soft.
/// And once `selectivity` is on, the per-level weights are not the
/// pyramid of any full-resolution map at all, so normalizing first is
/// not even defined for them.
///
/// What it buys is one pass over the frames and one accumulator,
/// instead of every frame's weight map held at once to normalize them
/// against each other — which is also what lets the frames be read one
/// at a time.
struct Blend {
    width: usize,
    height: usize,
    sizes: Vec<(usize, usize)>,
    bands: Vec<Vec<f32>>,
    weights: Vec<Vec<f32>>,
    /// The same bands with no weights on them, for the pixels where
    /// every frame's weight is zero. That happens: the weight floor is
    /// a fraction of the frame's own mean sharpness, and a region that
    /// is flat in every frame has no sharpness for the floor to be a
    /// fraction of. Without this, such a region divides zero by nothing
    /// and comes out black.
    plain: Vec<Vec<f32>>,
    merged: usize,
    coverage: Vec<u16>,
    ones: Vec<f32>,
    /// The weights kept for the report ([`Options::keep_weights`]).
    kept: Option<Kept>,
}

/// The weights a blend keeps for its report, a level at a time: the
/// winning frame and its weight at each pixel, and each frame's weight
/// over the level.
struct Kept {
    frames: usize,
    winner: Vec<Vec<u16>>,
    best: Vec<Vec<f32>>,
    sums: Vec<Vec<f64>>,
}

impl Blend {
    /// The accumulators for a stack of `frames`.
    fn new(width: usize, height: usize, frames: usize, options: &Options) -> Self {
        let sizes = pyramid_sizes(width, height, options);
        let kept = options.keep_weights.then(|| Kept {
            frames,
            winner: sizes.iter().map(|&(w, h)| vec![u16::MAX; w * h]).collect(),
            best: sizes.iter().map(|&(w, h)| vec![0.0; w * h]).collect(),
            sums: sizes.iter().map(|_| vec![0.0; frames]).collect(),
        });
        Self {
            kept,
            width,
            height,
            bands: sizes
                .iter()
                .map(|&(w, h)| vec![0.0; w * h * CHANNELS])
                .collect(),
            weights: sizes.iter().map(|&(w, h)| vec![0.0; w * h]).collect(),
            plain: sizes
                .iter()
                .map(|&(w, h)| vec![0.0; w * h * CHANNELS])
                .collect(),
            sizes,
            merged: 0,
            coverage: vec![0u16; width * height],
            ones: vec![1.0f32; width * height],
        }
    }

    /// [`Blend::add`] with the frame's multiplier under `prior`, its
    /// blocks taken as the placing pass took them: on the frame as read
    /// and placed by its transform, since a warped frame's finest band
    /// is softened by the warp, which would tilt the ratio.
    fn add_measured(
        &mut self,
        index: usize,
        frame: Vec<f32>,
        transform: Transform,
        luma: [f32; 3],
        options: &Options,
        heard: &Heard,
    ) {
        let (w, h) = (self.width, self.height);
        // The spill's word only on a frame it can hold: most frames of
        // most stacks have no clip, and are spared its measuring.
        let spill = heard.spill.as_ref().filter(|s| {
            let from = s.held_from();
            frame
                .par_chunks(CHANNELS)
                .any(|px| luma[0] * px[0] + luma[1] * px[1] + luma[2] * px[2] >= from)
        });
        let (multiplier, damping) = if heard.prior.is_some() || spill.is_some() {
            let log =
                register::log_plane(&luminance_of(&frame, luma), options.register.floor_stops);
            let energy = sharpness::laplacian_energy(&log, w, h);
            let multiplier = heard
                .prior
                .as_ref()
                .map(|p| p.multiplier(&prior::blocks(&log, &energy, w, h), &transform));
            // Held under the brightest the placing pass saw, which may
            // have read the frame clipped where this read rebuilt it.
            let damping = spill.and_then(|s| {
                let coarse = spill::coarse(&log, &energy, w, h, Some(s.ceiling()), true);
                s.multiplier(&coarse, &transform)
            });
            (multiplier, damping)
        } else {
            (None, None)
        };
        self.add(
            index,
            frame,
            transform,
            luma,
            options,
            heard.prior.as_ref().zip(multiplier.as_deref()),
            heard.spill.as_ref().zip(damping.as_deref()),
        );
    }

    /// One frame, frame `index` of the stack, taken, in the reference's
    /// geometry by `transform`.
    #[allow(clippy::too_many_arguments)]
    fn add(
        &mut self,
        index: usize,
        frame: Vec<f32>,
        transform: Transform,
        luma: [f32; 3],
        options: &Options,
        prior: Option<(&prior::Prior, &[f32])>,
        spill: Option<(&spill::Spill, &[f32])>,
    ) {
        let (width, height) = (self.width, self.height);
        let sizes = &self.sizes;
        let levels = sizes.len();
        let identity = transform == Transform::IDENTITY;

        // The frame in the reference's geometry, and where it reached.
        // The picture is warped with the edge held rather than filled,
        // so that what hangs over the side is a continuation and not a
        // black cliff the pyramid would spread down every level; the
        // mask is what actually keeps it out of the merge.
        // Taken, and the Laplacian pyramid takes the warped frame as
        // its base rather than copying it: at 45 megapixels a copy is
        // half a gigabyte live beside the pyramid it is being copied
        // into. A frame that moved is let go once it is warped.
        // Lanczos-3, which keeps the detail a stack is for; its ring at
        // a hard edge is held to the frame's own range.
        let warped: Vec<f32> = if identity {
            frame
        } else {
            let mut warped = register::warp_samples(
                &frame,
                width,
                height,
                CHANNELS,
                &transform,
                Edge::Clamp,
                Kernel::Lanczos3,
            );
            register::clamp_samples(&mut warped, register::sample_range(&frame));
            drop(frame);
            warped
        };
        let mask = if identity {
            vec![1.0f32; width * height]
        } else {
            register::warp_plane(
                &self.ones,
                width,
                height,
                width,
                height,
                &transform,
                Edge::Fill(0.0),
                Kernel::Bilinear,
            )
        };
        // A frame covers a pixel when it contributes to it at all,
        // which is the same test its weight makes: the mask multiplies
        // the weight, so anything above zero is in the merge. The
        // bilinear ramp means the outermost row or column of a warped
        // frame counts as covered on a fraction of a sample.
        for (c, m) in self.coverage.iter_mut().zip(&mask) {
            if *m > 0.0 {
                *c += 1;
            }
        }

        // The same weighting the registration and the frame scores
        // used, so a camera-space stack is measured in camera-space
        // luminance throughout and a working-space one in the working
        // space's.
        let lum = luminance_of(&warped, luma);
        let log = register::log_plane(&lum, options.register.floor_stops);
        drop(lum);
        let map = sharpness::of_plane(&log, width, height, options.sharpness_radius);

        let mean = (map.iter().map(|&v| v as f64).sum::<f64>() / map.len().max(1) as f64) as f32;
        let floor = mean * options.weight_floor.max(0.0);
        let weight: Vec<f32> = map
            .par_iter()
            .zip(mask.par_iter())
            .map(|(&s, &m)| (s + floor) * m)
            .collect();
        drop(map);
        drop(mask);
        drop(log);

        let laplacian = laplacian_pyramid(warped, sizes, CHANNELS);
        // (`warped` is gone: it is the pyramid's base now.)
        let mut gaussian = gaussian_pyramid(weight, sizes);
        // The stack's word on this frame, at the levels where the
        // frame's own fine energy is the noise's (see `prior`).
        if let Some((prior, multiplier)) = prior {
            for (k, level) in gaussian
                .iter_mut()
                .enumerate()
                .take(levels - 1)
                .take(prior::BANDS)
            {
                prior.apply(multiplier, level, sizes[k].0, k);
            }
        }
        if let Some((spill, damping)) = spill {
            for (k, level) in gaussian.iter_mut().enumerate() {
                spill.apply(damping, level, sizes[k].0, k);
            }
        }

        for k in 0..levels {
            let (lw, lh) = sizes[k];
            // The top of the pyramid is not a band, it is the
            // picture's own low frequency: nothing to select on, so it
            // is the plain weighted average and the merge keeps its
            // brightness.
            let level_weight: Vec<f32> = if k + 1 == levels || options.selectivity <= 0.0 {
                gaussian[k].clone()
            } else {
                let magnitude: Vec<f32> = laplacian[k]
                    .par_chunks(CHANNELS)
                    .map(|px| px.iter().map(|v| v.abs()).sum::<f32>() / CHANNELS as f32)
                    .collect();
                let contrast = sharpness::box_blur(&magnitude, lw, lh, options.band_radius);
                let floor = options.band_floor;
                // Squaring is the default and `powf` is not cheap over
                // a pyramid a frame.
                let square = options.selectivity == 2.0;
                let exponent = options.selectivity;
                gaussian[k]
                    .par_iter()
                    .zip(contrast.par_iter())
                    .map(|(&g, &c)| {
                        let t = c + floor;
                        g * if square { t * t } else { t.powf(exponent) }
                    })
                    .collect()
            };
            if let Some(kept) = &mut self.kept {
                kept.add(k, index, &level_weight);
            }
            self.bands[k]
                .par_chunks_mut(CHANNELS)
                .zip(laplacian[k].par_chunks(CHANNELS))
                .zip(level_weight.par_iter())
                .for_each(|((acc, band), &w)| {
                    for (a, b) in acc.iter_mut().zip(band) {
                        *a += w * b;
                    }
                });
            self.weights[k]
                .par_iter_mut()
                .zip(level_weight.par_iter())
                .for_each(|(s, &w)| *s += w);
            self.plain[k]
                .par_iter_mut()
                .zip(laplacian[k].par_iter())
                .for_each(|(a, b)| *a += b);
        }
        self.merged += 1;
    }

    /// The merged samples and the coverage count.
    ///
    /// Each band normalized by the weight that went into it, then
    /// collapsed from the top. Where no weight went into it at all —
    /// every frame flat there — the plain mean of the frames' own bands
    /// stands in, which is what a merge with nothing to choose between
    /// should give and what dividing by nothing would not.
    fn finish(self) -> (Vec<f32>, Vec<u16>, Option<Vec<LevelWeights>>) {
        let Self {
            sizes,
            mut bands,
            weights,
            plain,
            merged,
            coverage,
            ones,
            kept,
            ..
        } = self;
        drop(ones);
        let levels = sizes.len();
        let kept = kept.map(|k| k.finish(&sizes, &weights));
        let share = 1.0 / merged.max(1) as f32;
        for k in 0..levels {
            bands[k]
                .par_chunks_mut(CHANNELS)
                .zip(weights[k].par_iter())
                .zip(plain[k].par_chunks(CHANNELS))
                .for_each(|((px, &w), flat)| {
                    // Below the smallest normal float the ratio is not
                    // a ratio any more: the numerator has underflowed
                    // with the denominator.
                    if w > f32::MIN_POSITIVE {
                        let inv = 1.0 / w;
                        for v in px.iter_mut() {
                            *v *= inv;
                        }
                    } else {
                        for (v, f) in px.iter_mut().zip(flat) {
                            *v = f * share;
                        }
                    }
                });
        }
        drop(plain);
        drop(weights);
        let mut out = bands.pop().expect("a pyramid has a top");
        for k in (0..levels - 1).rev() {
            let mut band = bands.pop().expect("one band a level");
            expand_onto(&out, sizes[k + 1], sizes[k], CHANNELS, &mut band, |b, u| {
                *b += u
            });
            out = band;
        }
        (out, coverage, kept)
    }
}

impl Kept {
    /// Frame `index`'s weights at level `k`, as the blend took them.
    fn add(&mut self, k: usize, index: usize, weights: &[f32]) {
        let sum = weights
            .par_iter()
            .map(|&w| f64::from(w.max(0.0)))
            .sum::<f64>();
        self.sums[k][index] += sum;
        self.winner[k]
            .par_iter_mut()
            .zip(self.best[k].par_iter_mut())
            .zip(weights.par_iter())
            .for_each(|((winner, best), &w)| {
                if w > *best {
                    *best = w;
                    *winner = index as u16;
                }
            });
    }

    /// The report's weights, from the blend's sums of weight a level
    /// (`weights`).
    fn finish(self, sizes: &[(usize, usize)], weights: &[Vec<f32>]) -> Vec<LevelWeights> {
        let Self {
            frames,
            winner,
            best,
            sums,
        } = self;
        winner
            .into_iter()
            .zip(best)
            .zip(sums)
            .enumerate()
            .map(|(k, ((winner, best), sums))| {
                let share = weights[k]
                    .par_iter()
                    .zip(best.par_iter())
                    .map(|(&sum, &b)| {
                        if sum > f32::MIN_POSITIVE && b > 0.0 {
                            (b / sum).min(1.0)
                        } else {
                            0.0
                        }
                    })
                    .collect();
                let total: f64 = sums.iter().sum();
                let frame_share = (0..frames)
                    .map(|i| if total > 0.0 { sums[i] / total } else { 0.0 })
                    .collect();
                LevelWeights {
                    width: sizes[k].0,
                    height: sizes[k].1,
                    winner,
                    share,
                    frame_share,
                }
            })
            .collect()
    }
}

/// Every frame's link to its neighbor, chained outward from the
/// reference, and those links composed onto the reference.
struct Chain {
    against: Vec<Option<usize>>,
    fits: Vec<Option<Fit>>,
    onto: Vec<Transform>,
    dropped: Vec<Option<Dropped>>,
}

/// The chain over `n` frames, each frame's luminance asked of `lum` as
/// the chain reaches it: up from the reference, then down. Two planes
/// are held at a time beside the reference's, which both directions
/// start from: the frame the chain has reached and the one being
/// fitted to it.
#[allow(clippy::too_many_arguments)]
fn fit_chain<E, T>(
    n: usize,
    width: usize,
    height: usize,
    reference: usize,
    reference_lum: &[f32],
    options: &Options,
    mut lum: impl FnMut(usize) -> std::result::Result<(Vec<f32>, T), E>,
    mut placed: impl FnMut(T, &Transform),
) -> std::result::Result<Chain, E> {
    let mut chain = Chain {
        against: vec![None; n],
        fits: vec![None; n],
        onto: vec![Transform::IDENTITY; n],
        dropped: vec![None; n],
    };
    let limit = options.max_motion * (width as f64).hypot(height as f64);
    for order in chain_orders(n, reference) {
        // The last frame this way whose link held, and the link that
        // got there: one focus step looks much like the next, so the
        // previous answer is most of the next one's. No plane of its
        // own while it is the reference.
        let mut anchor = reference;
        let mut anchor_lum: Option<Vec<f32>> = None;
        let mut seed = Transform::IDENTITY;
        for i in order {
            chain.against[i] = Some(anchor);
            let (moving, extra) = lum(i)?;
            match register::fit_from(
                anchor_lum.as_deref().unwrap_or(reference_lum),
                &moving,
                width,
                height,
                &options.register,
                &seed,
            ) {
                Ok(fit) => {
                    let moved = fit
                        .transform
                        .corner_distance(&Transform::IDENTITY, width, height);
                    chain.fits[i] = Some(fit);
                    if fit.residual > options.max_residual {
                        chain.dropped[i] = Some(Dropped::NotAligned {
                            residual: fit.residual,
                            overlap: fit.overlap,
                            threshold: options.max_residual,
                        });
                    } else if moved > limit {
                        chain.dropped[i] = Some(Dropped::TooFar {
                            pixels: moved,
                            limit,
                        });
                    } else {
                        chain.onto[i] = fit.transform.compose(&chain.onto[anchor]);
                        placed(extra, &chain.onto[i]);
                        seed = fit.transform;
                        anchor = i;
                        anchor_lum = Some(moving);
                    }
                }
                Err(e) => chain.dropped[i] = Some(Dropped::NoFit(e.to_string())),
            }
        }
    }
    Ok(chain)
}

/// The order the chain reaches the frames of `n` from `reference` in:
/// up from it, then down.
fn chain_orders(n: usize, reference: usize) -> [Vec<usize>; 2] {
    [(reference + 1..n).collect(), (0..reference).rev().collect()]
}

/// The level sizes, full resolution first.
fn pyramid_sizes(width: usize, height: usize, options: &Options) -> Vec<(usize, usize)> {
    let mut sizes = vec![(width, height)];
    while sizes.len() < options.max_levels.max(1) {
        let (w, h) = *sizes.last().expect("a pyramid has a base");
        let (nw, nh) = (w.div_ceil(2), h.div_ceil(2));
        if nw.min(nh) < options.min_side.max(3) || (nw, nh) == (w, h) {
            break;
        }
        sizes.push((nw, nh));
    }
    sizes
}

/// Gaussian pyramid of a one-channel plane; the base is taken, not
/// copied.
fn gaussian_pyramid(base: Vec<f32>, sizes: &[(usize, usize)]) -> Vec<Vec<f32>> {
    let mut levels = vec![base];
    for k in 1..sizes.len() {
        let (w, h) = sizes[k - 1];
        levels.push(reduce(levels.last().expect("a base"), w, h, 1));
    }
    levels
}

/// Laplacian pyramid of an interleaved image: each level the
/// difference between that Gaussian level and the expansion of the
/// next, and the top the Gaussian top itself. The base is taken, not
/// copied.
fn laplacian_pyramid(base: Vec<f32>, sizes: &[(usize, usize)], channels: usize) -> Vec<Vec<f32>> {
    let mut gaussian: Vec<Vec<f32>> = Vec::with_capacity(sizes.len());
    gaussian.push(base);
    for k in 1..sizes.len() {
        let (w, h) = sizes[k - 1];
        gaussian.push(reduce(gaussian.last().expect("a base"), w, h, channels));
    }
    let top = gaussian.len() - 1;
    for k in 0..top {
        let (fine, coarse) = gaussian.split_at_mut(k + 1);
        expand_onto(
            &coarse[0],
            sizes[k + 1],
            sizes[k],
            channels,
            &mut fine[k],
            |g, u| *g -= u,
        );
    }
    gaussian
}

/// Blur by the binomial `[1 4 6 4 1]/16` and keep every other sample,
/// separably, the taps clamped at the border. The kernel is the
/// registration pyramid's; this one carries any number of interleaved
/// channels.
pub(crate) fn reduce(src: &[f32], width: usize, height: usize, channels: usize) -> Vec<f32> {
    const TAPS: [f32; 5] = [1.0 / 16.0, 4.0 / 16.0, 6.0 / 16.0, 4.0 / 16.0, 1.0 / 16.0];
    let ow = width.div_ceil(2);
    let oh = height.div_ceil(2);
    let mut rows = vec![0.0f32; ow * height * channels];
    rows.par_chunks_mut(ow * channels)
        .zip(src.par_chunks(width * channels))
        .for_each(|(out, row)| {
            for x in 0..ow {
                let c = 2 * x;
                for (k, tap) in TAPS.iter().enumerate() {
                    let i = (c + k).saturating_sub(2).min(width - 1);
                    for p in 0..channels {
                        out[x * channels + p] += tap * row[i * channels + p];
                    }
                }
            }
        });
    let mut out = vec![0.0f32; ow * oh * channels];
    out.par_chunks_mut(ow * channels)
        .enumerate()
        .for_each(|(y, line)| {
            let c = 2 * y;
            for (k, tap) in TAPS.iter().enumerate() {
                let j = (c + k).saturating_sub(2).min(height - 1);
                let row = &rows[j * ow * channels..(j + 1) * ow * channels];
                for (o, s) in line.iter_mut().zip(row) {
                    *o += tap * s;
                }
            }
        });
    out
}

/// The matching expansion: samples doubled and filled in with the same
/// binomial, to exactly the parent's size, so that a level minus the
/// expansion of the one above it and back again is itself.
pub(crate) fn expand(
    src: &[f32],
    width: usize,
    height: usize,
    out_width: usize,
    out_height: usize,
    channels: usize,
) -> Vec<f32> {
    let mut out = vec![0.0f32; out_width * out_height * channels];
    expand_onto(
        src,
        (width, height),
        (out_width, out_height),
        channels,
        &mut out,
        |o, e| *o = e,
    );
    out
}

/// [`expand`] put straight onto `onto`, a plane of the parent's size,
/// each expanded sample handed to `apply` with the one it lands on: a
/// pyramid subtracts the expansion from its level and a collapse adds
/// it to its band without a plane of its own for the expansion, which
/// at a 45-megapixel base is half a gigabyte written and read again.
pub(crate) fn expand_onto(
    src: &[f32],
    (width, height): (usize, usize),
    (out_width, out_height): (usize, usize),
    channels: usize,
    onto: &mut [f32],
    apply: impl Fn(&mut f32, f32) + Sync,
) {
    debug_assert_eq!(onto.len(), out_width * out_height * channels);
    let mut rows = vec![0.0f32; out_width * height * channels];
    rows.par_chunks_mut(out_width * channels)
        .zip(src.par_chunks(width * channels))
        .for_each(|(out, row)| {
            for x in 0..out_width {
                let c = x / 2;
                let at = |i: usize| {
                    let i = i.min(width - 1) * channels;
                    &row[i..i + channels]
                };
                if x % 2 == 0 {
                    let (a, b, d) = (at(c.saturating_sub(1)), at(c), at(c + 1));
                    for p in 0..channels {
                        out[x * channels + p] = (a[p] + 6.0 * b[p] + d[p]) / 8.0;
                    }
                } else {
                    let (a, b) = (at(c), at(c + 1));
                    for p in 0..channels {
                        out[x * channels + p] = 0.5 * (a[p] + b[p]);
                    }
                }
            }
        });
    let span = out_width * channels;
    onto.par_chunks_mut(span).enumerate().for_each(|(y, line)| {
        let c = y / 2;
        let at = |j: usize| {
            let j = j.min(height - 1) * span;
            &rows[j..j + span]
        };
        if y % 2 == 0 {
            let (a, b, d) = (at(c.saturating_sub(1)), at(c), at(c + 1));
            for i in 0..span {
                apply(&mut line[i], (a[i] + 6.0 * b[i] + d[i]) / 8.0);
            }
        } else {
            let (a, b) = (at(c), at(c + 1));
            for i in 0..span {
                apply(&mut line[i], 0.5 * (a[i] + b[i]));
            }
        }
    });
}

#[cfg(test)]
mod tests;
