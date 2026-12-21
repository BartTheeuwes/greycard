//! Local contrast: Texture, Clarity, and Structure, one op at three
//! scales.
//!
//! Each is a band of the log luminance, scaled by the slider and put
//! back as a single gain on all three channels, so a color keeps its
//! hue and its channel ratios the way the Light sliders do. Texture
//! is the fine band: the log less an edge-preserving base of it from
//! a guided filter (He, Sun and Tang, "Guided Image Filtering", ECCV
//! 2010, self-guided) at a few pixels of radius on a full-size
//! picture, grain included, taken through a soft knee so a glint is
//! not lifted as hard as it is bright. Clarity is the band between that radius
//! and a fraction of the long edge: the log low-passed at the fine
//! radius, less the guided filter of that at the coarse one. The
//! lower bound is a plain low-pass, a box twice, and not the fine
//! guided base, because a guided filter is an edge-keeper and not a
//! low-pass: at the fine radius it lets a fifth of a fine grating
//! and a twentieth of the grain through into its base, and Clarity
//! would lift them. So Clarity leaves the fine detail and the grain
//! alone, and it is weighted toward the mid-tones so a bright sky is
//! not pushed over the clip nor a shadow under the floor. Negative
//! amounts take the band away instead: Texture below zero smooths
//! skin, Clarity below zero softens the structure and keeps the
//! grain.
//!
//! The guided filter rather than a Gaussian or a bilateral: a Gaussian
//! base (an unsharp mask at a large radius) rings a strong edge with a
//! halo the width of the radius, the thing local contrast tools are
//! disliked for; a bilateral at these radii is either a grid
//! approximation or too slow; the guided filter is four box filters,
//! linear in the pixels whatever the radius, and where a window's
//! variance is well above its epsilon it passes the picture through,
//! so a hard edge comes out where it went in. Its own artifact, that
//! a window holding one strong edge protects the texture beside it
//! too, is the tradeoff taken.
//!
//! Structure is the band above Clarity's: Clarity's guided base less
//! a guided base of it at a radius a twelfth of the long edge, so the
//! three bands and the last base add up to the low-passed log and no
//! scale is lifted twice. Both ends of it are edge-keepers, so a
//! horizon or a hairline passes through both and leaves next to
//! nothing in the band; what is left are the wide, soft shapes of the
//! light, a cheek against the shadow side of a face, a field against
//! the hill behind it. The band is taken through a soft knee, a tanh
//! that is about the band itself under a tenth of a stop and never
//! more than [`STRUCTURE_KNEE`], so what an edge still leaks into it is
//! not pushed further the harder the edge, and the slider reads as a
//! quiet separation of the tones and never as the crunch of an HDR
//! tone map. It takes the mid-tone weight and the fade toward the
//! clip Clarity takes.

use crate::image::WorkingImage;
use rayon::prelude::*;

/// Luminance weights of the working space, Rec.2020.
pub const LUMA: [f32; 3] = [0.2627, 0.6780, 0.0593];

/// Mid grey, where the stops are counted from.
pub const MID_GREY: f32 = 0.18;

/// Below this a luminance is taken as this, so the log has a floor.
pub const FLOOR: f32 = 1e-6;

/// Texture's radius as a fraction of the long edge: three pixels on a
/// 6000-pixel picture, and never under [`MIN_TEXTURE_RADIUS`].
pub const TEXTURE_RADIUS_FRACTION: f32 = 1.0 / 2000.0;
pub const MIN_TEXTURE_RADIUS: usize = 2;
/// Clarity's radius as a fraction of the long edge: 150 pixels on a
/// 6000-pixel picture.
pub const CLARITY_RADIUS_FRACTION: f32 = 1.0 / 40.0;
pub const MIN_CLARITY_RADIUS: usize = 8;
/// Structure's radius as a fraction of the long edge: 500 pixels on a
/// 6000-pixel picture, three and a third times Clarity's.
pub const STRUCTURE_RADIUS_FRACTION: f32 = 1.0 / 12.0;
pub const MIN_STRUCTURE_RADIUS: usize = 24;
/// From this radius up, Structure's guided filter takes its grid at
/// [`STRUCTURE_COARSE_STEP`] rather than [`COARSE_STEP`], so that the
/// grid's radius stays under the 128 blocks the GPU's box passes hold
/// at any size a device takes: 85 at a 16384-pixel long edge, where
/// Clarity's step would make it 341.
pub const STRUCTURE_COARSE_FROM_RADIUS: usize = 256;
pub const STRUCTURE_COARSE_STEP: usize = 16;

/// From this radius up, Clarity's guided filter takes its coefficients
/// on a grid of blocks [`COARSE_STEP`] pixels on a side and applies
/// them at full size (He and Sun, "Fast Guided Filter", arXiv
/// 1505.00996): about a sixteenth of the filter's cost, which was half
/// the op's at Clarity alone. Under it, a long edge under 2540, the
/// filter is the exact one.
pub const COARSE_FROM_RADIUS: usize = 64;
pub const COARSE_STEP: usize = 4;

/// The guided filter's epsilon at each scale, in stops squared: the
/// window variance at which half the detail is protected as an edge.
/// Fine detail is a fraction of a stop, so Texture's is small and
/// protects any real edge. Clarity's is half a stop of standard
/// deviation, the middle of a tradeoff measured in the tests: the
/// halo a hard edge gets grows about in proportion to epsilon (a
/// third of a stop at a four-stop edge at this value, at the slider's
/// end), while the lift on a structure of a third of a stop hardly
/// depends on it (92 percent here); what a larger epsilon buys is
/// more lift on structures of a stop or two (71 and 40 percent here),
/// at the price of that halo.
///
/// Texture's was 0.05, a fifth of a stop of standard deviation, and
/// that held back the detail the slider is for: fur, feathers, grass,
/// and needles at 1:1 have a third of a stop of it in a window of the
/// fine radius, so the filter took them for edges and let a third of
/// them into the band, while flat grain went in whole. At 0.25 two
/// thirds go in, and the soft knee ([`TEXTURE_KNEE`]) holds what an
/// edge or a glint leaks into the band.
pub const TEXTURE_EPSILON: f32 = 0.25;
pub const CLARITY_EPSILON: f32 = 0.25;
/// Structure's epsilon, in stops squared, a fifth of Clarity's: at a
/// window this wide nearly every one that holds an edge holds a stop
/// or more of variance, and the halo a step gets grows about in
/// proportion to epsilon, while the wide, soft shapes the slider is
/// for have a few hundredths of a stop squared and are lifted the
/// more the smaller it is against them. Measured on a band alone, a
/// three-stop step's halo against a half-stop swell's lift: 0.19 to
/// 0.20 stops at 0.25, 0.10 to 0.18 at 0.1, 0.05 to 0.16 here, 0.02
/// to 0.12 at 0.02; under this the swell goes too.
pub const STRUCTURE_EPSILON: f32 = 0.05;

/// The band at an amount of one, as a multiple of itself: Texture at
/// +1 doubles the fine band; Clarity at +1 adds this much of the
/// middle one, which lost the fine energy the first cut let it keep,
/// so it is set above one to read about as it did.
pub const TEXTURE_GAIN: f32 = 1.0;
/// The soft knee Texture's band is taken through, in stops, as
/// Structure's is. At the wider epsilon an isolated point is fine
/// detail the filter no longer protects. A pixel three stops over its
/// field, at +1: at a radius of 2, 0.36 stops under the old epsilon,
/// 1.21 at this one without the knee, 0.49 with it; at a 45 MP frame's
/// radius of 4, 0.93, 2.06, and 0.50. Hard edges barely touch it.
pub const TEXTURE_KNEE: f32 = 0.5;
pub const CLARITY_GAIN: f32 = 1.5;
/// Structure at +1 adds this much of its band, after the knee: half
/// as much again, as Clarity's, for the band its small epsilon keeps
/// back.
pub const STRUCTURE_GAIN: f32 = 1.5;
/// The soft knee Structure's band is taken through, in stops: the
/// band is `knee * tanh(band / knee)`, itself while it is small and
/// never past the knee, so at +1 Structure moves a pixel by at most
/// `STRUCTURE_GAIN * STRUCTURE_KNEE` stops however hard the edge.
pub const STRUCTURE_KNEE: f32 = 0.3;

/// Where Clarity's weight fades out, in stops about mid grey: full
/// between the two inner values, nothing beyond the outer ones. Scene
/// white is 2.47 stops above mid grey, and the fade under it keeps
/// the op from pushing a near-white over the clip. The stops are the
/// scene's, before the look's exposure, so the shadow fade is set
/// deep: a candle-lit interior at base exposure lives four stops
/// under mid grey and is still detail, and what is left out is the
/// noise floor.
pub const CLARITY_SHADOW_FADE: (f32, f32) = (-8.0, -5.5);
pub const CLARITY_HIGHLIGHT_FADE: (f32, f32) = (1.5, 2.5);

/// The gain fades to nothing over the top of the scale, from this
/// fraction of the clip level (four tenths of a stop under it) to the
/// clip, on the pixel's brightest channel: a clipped plateau is not
/// detail, and the band would lift its inside edge past the clip and
/// darken the ring around it.
pub const CLIP_FADE: f32 = 0.75;

/// How much of each band to add: -1 to 1, zero for none.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct LocalContrastOptions {
    pub texture: f32,
    pub clarity: f32,
    pub structure: f32,
    /// Stops the file's samples sit under the scene's exposure: a
    /// merge's headroom, zero for any other file. Shifts Clarity's and
    /// Structure's shadow fade and the luminance floor down by the
    /// headroom so a merge's shadows match its reference frame, while
    /// keeping the highlight fade in file stops under the merge's clip.
    pub headroom: f32,
}

impl LocalContrastOptions {
    /// Whether the op would leave the picture as it is.
    pub fn is_identity(&self) -> bool {
        self.texture == 0.0 && self.clarity == 0.0 && self.structure == 0.0
    }

    /// These options on a file whose samples are `stops` under the
    /// scene's exposure: a merge's headroom, zero for any other file,
    /// which keeps the options as they are.
    pub fn at_headroom(self, stops: f32) -> Self {
        Self {
            headroom: clean_headroom(stops),
            ..self
        }
    }

    /// The luminance floor in the picture's own levels: [`FLOOR`] at
    /// the exposed scale. Shared.
    pub fn floor(&self) -> f32 {
        floor_at_headroom(self.headroom)
    }

    /// Clarity's and Structure's shadow fade in the picture's own
    /// stops: [`CLARITY_SHADOW_FADE`] shifted down by the headroom.
    /// Shared.
    pub fn shadow_fade(&self) -> (f32, f32) {
        shadow_fade_at_headroom(self.headroom)
    }
}

#[inline]
fn clean_headroom(headroom: f32) -> f32 {
    if headroom.is_finite() && headroom > 0.0 {
        headroom
    } else {
        0.0
    }
}

/// [`FLOOR`] in a file whose samples sit `headroom` stops under the
/// scene's exposure (`FLOOR` itself at zero headroom). Shared.
#[inline]
pub fn floor_at_headroom(headroom: f32) -> f32 {
    let h = clean_headroom(headroom);
    if h == 0.0 {
        FLOOR
    } else {
        (FLOOR / h.exp2()).max(f32::MIN_POSITIVE)
    }
}

/// [`CLARITY_SHADOW_FADE`] in a file whose samples sit `headroom` stops
/// under the scene's exposure (`CLARITY_SHADOW_FADE` itself at zero
/// headroom). Shared.
#[inline]
pub fn shadow_fade_at_headroom(headroom: f32) -> (f32, f32) {
    let h = clean_headroom(headroom);
    if h == 0.0 {
        CLARITY_SHADOW_FADE
    } else {
        (CLARITY_SHADOW_FADE.0 - h, CLARITY_SHADOW_FADE.1 - h)
    }
}

/// What a run did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LocalContrastStats {
    /// Texture's radius in pixels, for the picture's size.
    pub texture_radius: usize,
    /// Clarity's.
    pub clarity_radius: usize,
    /// Structure's.
    pub structure_radius: usize,
}

/// The radii for a picture of this size: the same fractions of the
/// long edge whatever the picture, so a preview and an export at
/// different sizes agree in what they show.
pub fn radii(width: usize, height: usize) -> (usize, usize) {
    let long = width.max(height) as f32;
    let texture = ((long * TEXTURE_RADIUS_FRACTION).round() as usize).max(MIN_TEXTURE_RADIUS);
    let clarity = ((long * CLARITY_RADIUS_FRACTION).round() as usize).max(MIN_CLARITY_RADIUS);
    (texture, clarity)
}

/// Structure's radius for a picture of this size, a fraction of the
/// long edge as the other two are.
pub fn structure_radius(width: usize, height: usize) -> usize {
    let long = width.max(height) as f32;
    ((long * STRUCTURE_RADIUS_FRACTION).round() as usize).max(MIN_STRUCTURE_RADIUS)
}

/// The step of the grid Structure's guided filter takes its
/// coefficients on, at its radius: the exact filter under
/// [`COARSE_FROM_RADIUS`], Clarity's step under
/// [`STRUCTURE_COARSE_FROM_RADIUS`], and the coarser one from it.
pub fn structure_step(structure_radius: usize) -> usize {
    if structure_radius >= STRUCTURE_COARSE_FROM_RADIUS {
        STRUCTURE_COARSE_STEP
    } else {
        clarity_step(structure_radius)
    }
}

/// The steps of the two coarse filters a picture of this size takes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Steps {
    pub clarity: usize,
    pub structure: usize,
}

impl Steps {
    /// As the radii choose them.
    pub fn of(width: usize, height: usize) -> Self {
        Self {
            clarity: clarity_step(radii(width, height).1),
            structure: structure_step(structure_radius(width, height)),
        }
    }
}

/// Which bands to make beside the op.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Wanted {
    pub texture: bool,
    pub clarity: bool,
    pub structure: bool,
}

impl Wanted {
    pub fn any(&self) -> bool {
        self.texture || self.clarity || self.structure
    }
}

/// Structure's band from its top, Clarity's guided base, and its own
/// base, in stops: the difference under the mid-tone weight of the
/// base, through the soft knee. The tanh's argument is held to nine,
/// where it is one to the float, as the shader holds it so that no
/// device's tanh overflows on a far one.
#[inline]
pub fn structure_band(top: f32, base: f32) -> f32 {
    structure_band_with(top, base, CLARITY_SHADOW_FADE)
}

#[inline]
fn structure_band_with(top: f32, base: f32, shadow_fade: (f32, f32)) -> f32 {
    let x = midtone_weight_with(base, shadow_fade) * (top - base);
    STRUCTURE_KNEE * (x / STRUCTURE_KNEE).clamp(-9.0, 9.0).tanh()
}

/// Texture's band from the log and its guided base, in stops, through
/// the soft knee; the tanh's argument held to nine as Structure's is.
#[inline]
pub fn texture_band(u: f32, base: f32) -> f32 {
    TEXTURE_KNEE * ((u - base) / TEXTURE_KNEE).clamp(-9.0, 9.0).tanh()
}

/// Apply the local contrast in place. `clip_level` is the value at
/// or above which a channel counts as clipped, the develop's, as the
/// sharpen takes it; the gain fades to nothing there. Infinite for a
/// picture with no clip.
pub fn local_contrast(
    image: &mut WorkingImage,
    options: &LocalContrastOptions,
    clip_level: f32,
) -> LocalContrastStats {
    let steps = Steps::of(image.width, image.height);
    local_contrast_with_steps(image, options, clip_level, steps)
}

/// The step of the grid Clarity's guided filter takes its
/// coefficients on, at its radius: one, the exact filter, under
/// [`COARSE_FROM_RADIUS`].
pub fn clarity_step(clarity_radius: usize) -> usize {
    if clarity_radius >= COARSE_FROM_RADIUS {
        COARSE_STEP
    } else {
        1
    }
}

/// [`local_contrast`] with Clarity's grid step given rather than
/// chosen by its radius, so the coarse filter can be had on a small
/// picture and the exact one on a large; Structure's as its radius
/// chooses.
#[cfg(test)]
pub(crate) fn local_contrast_with_step(
    image: &mut WorkingImage,
    options: &LocalContrastOptions,
    clip_level: f32,
    clarity_step: usize,
) -> LocalContrastStats {
    let steps = Steps {
        clarity: clarity_step,
        ..Steps::of(image.width, image.height)
    };
    local_contrast_with_steps(image, options, clip_level, steps)
}

/// [`local_contrast`] with both grid steps given.
pub(crate) fn local_contrast_with_steps(
    image: &mut WorkingImage,
    options: &LocalContrastOptions,
    clip_level: f32,
    steps: Steps,
) -> LocalContrastStats {
    with_bands_at_steps(image, options, clip_level, steps, Wanted::default()).0
}

/// The three bands of a picture, each in stops, one value a pixel:
/// what the op puts on as a gain at an amount, before the amount and
/// the fade toward the clip. A mask's Texture, Clarity, and Structure
/// are put on from these at the finish, by the mask's weight, where
/// the global's are put on here.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Bands {
    /// Texture's band: the log luminance less its guided base at the
    /// texture radius, through the soft knee ([`texture_band`]). The
    /// global puts on `k * texture` stops.
    pub texture: Option<Vec<f32>>,
    /// Clarity's band: the low-passed log less its guided base at the
    /// clarity radius, times the mid-tone weight of that base. The
    /// global puts on `k * clarity` stops.
    pub clarity: Option<Vec<f32>>,
    /// Structure's band: Clarity's guided base less its own guided
    /// base at the structure radius, under the mid-tone weight of that
    /// base and through the soft knee ([`structure_band`]). The global
    /// puts on `k * structure` stops.
    pub structure: Option<Vec<f32>>,
}

/// The bands of `image` that are asked for, and the op left undone.
pub fn bands(image: &WorkingImage, wanted: Wanted) -> Bands {
    bands_at_headroom(image, wanted, 0.0)
}

/// [`bands`] on a file whose samples sit `headroom` stops under the
/// scene's exposure: a merge's headroom, zero for any other file.
pub fn bands_at_headroom(image: &WorkingImage, wanted: Wanted, headroom: f32) -> Bands {
    let log = wanted
        .any()
        .then(|| log_of(image, floor_at_headroom(headroom)));
    run_bands(
        log,
        image.width,
        image.height,
        None,
        Steps::of(image.width, image.height),
        wanted,
        headroom,
    )
}

/// [`local_contrast`], and the bands asked for beside it, read off the
/// same filters the op ran: a band the op does not run for is made
/// all the same when it is asked for.
pub fn local_contrast_with_bands(
    image: &mut WorkingImage,
    options: &LocalContrastOptions,
    clip_level: f32,
    wanted: Wanted,
) -> (LocalContrastStats, Bands) {
    let steps = Steps::of(image.width, image.height);
    with_bands_at_steps(image, options, clip_level, steps, wanted)
}

fn with_bands_at_steps(
    image: &mut WorkingImage,
    options: &LocalContrastOptions,
    clip_level: f32,
    steps: Steps,
    wanted: Wanted,
) -> (LocalContrastStats, Bands) {
    let (w, h) = (image.width, image.height);
    let (texture_radius, clarity_radius) = radii(w, h);
    let stats = LocalContrastStats {
        texture_radius,
        clarity_radius,
        structure_radius: structure_radius(w, h),
    };
    let runs = !options.is_identity() || wanted.any();
    let log = runs.then(|| log_of(image, options.floor()));
    let bands = run_bands(
        log,
        w,
        h,
        Some((image, options, clip_level)),
        steps,
        wanted,
        options.headroom,
    );
    (stats, bands)
}

/// Log luminance in stops about mid grey.
fn log_of(image: &WorkingImage, floor: f32) -> Vec<f32> {
    let mut log: Vec<f32> = vec![0.0; image.width * image.height];
    log.par_iter_mut()
        .zip(image.data.par_chunks(3))
        .for_each(|(l, px)| {
            let y = LUMA[0] * px[0] + LUMA[1] * px[1] + LUMA[2] * px[2];
            *l = (y.max(floor) / MID_GREY).log2();
        });
    log
}

/// The filters on `log`, the picture's log luminance, for the op on
/// `apply`'s picture at its amounts when there is one, and for the
/// bands asked for.
fn run_bands(
    log: Option<Vec<f32>>,
    w: usize,
    h: usize,
    mut apply: Option<(&mut WorkingImage, &LocalContrastOptions, f32)>,
    steps: Steps,
    wanted: Wanted,
    headroom: f32,
) -> Bands {
    let mut bands = Bands::default();
    let (texture_radius, clarity_radius) = radii(w, h);
    let shadow_fade = shadow_fade_at_headroom(headroom);
    let amounts = apply
        .as_ref()
        .map_or(LocalContrastOptions::default(), |(_, o, _)| **o);
    let texture = amounts.texture != 0.0 || wanted.texture;
    let structure = amounts.structure != 0.0 || wanted.structure;
    // Structure's top is Clarity's base, so Clarity's filter runs for
    // either.
    let clarity = amounts.clarity != 0.0 || wanted.clarity || structure;
    let Some(mut log) = log.filter(|_| (texture || clarity) && w > 0 && h > 0) else {
        bands.texture = wanted.texture.then(|| vec![0.0; w * h]);
        bands.clarity = wanted.clarity.then(|| vec![0.0; w * h]);
        bands.structure = wanted.structure.then(|| vec![0.0; w * h]);
        return bands;
    };
    let n = w * h;

    // Each band is a shift in stops put on as a gain, a power of two
    // of it, on all three channels, and the gains compose. The op
    // holds the log and the three scratch planes, four in all.
    let mut scratch = Scratch::new(n);
    if texture {
        scratch.guided_filter(&log, w, h, texture_radius, TEXTURE_EPSILON);
        if let Some((image, _, clip_level)) = apply.as_mut()
            && amounts.texture != 0.0
        {
            let k = amounts.texture.clamp(-1.0, 1.0) * TEXTURE_GAIN;
            apply_shift(image, &log, &scratch.a, *clip_level, |clip, u, b| {
                clip * k * texture_band(u, b)
            });
        }
        if wanted.texture {
            bands.texture = Some(
                log.par_iter()
                    .zip(scratch.a.par_iter())
                    .map(|(&u, &b)| texture_band(u, b))
                    .collect(),
            );
        }
    }
    if clarity {
        // The log is done with: low-passed in place, it is the top
        // of Clarity's band, and the guided filter of it the bottom.
        for _ in 0..2 {
            box_mean(&mut log, &mut scratch.tmp, w, h, texture_radius);
        }
        scratch.filter(&log, w, h, clarity_radius, CLARITY_EPSILON, steps.clarity);
        if let Some((image, _, clip_level)) = apply.as_mut()
            && amounts.clarity != 0.0
        {
            let k = amounts.clarity.clamp(-1.0, 1.0) * CLARITY_GAIN;
            apply_shift(image, &log, &scratch.a, *clip_level, |clip, u, b| {
                clip * (k * midtone_weight_with(b, shadow_fade)) * (u - b)
            });
        }
        if wanted.clarity {
            bands.clarity = Some(
                log.par_iter()
                    .zip(scratch.a.par_iter())
                    .map(|(&u, &b)| midtone_weight_with(b, shadow_fade) * (u - b))
                    .collect(),
            );
        }
    }
    if structure {
        // The low-passed log is done with too: Clarity's base into it
        // is the top of Structure's band, and the guided filter of
        // that at the wide radius the bottom.
        log.par_iter_mut()
            .zip(scratch.a.par_iter())
            .for_each(|(l, &b)| *l = b);
        let radius = structure_radius(w, h);
        scratch.filter(&log, w, h, radius, STRUCTURE_EPSILON, steps.structure);
        if let Some((image, _, clip_level)) = apply.as_mut()
            && amounts.structure != 0.0
        {
            let k = amounts.structure.clamp(-1.0, 1.0) * STRUCTURE_GAIN;
            apply_shift(image, &log, &scratch.a, *clip_level, |clip, u, b| {
                clip * k * structure_band_with(u, b, shadow_fade)
            });
        }
        if wanted.structure {
            bands.structure = Some(
                log.par_iter()
                    .zip(scratch.a.par_iter())
                    .map(|(&u, &b)| structure_band_with(u, b, shadow_fade))
                    .collect(),
            );
        }
    }
    bands
}

/// The fade toward the clip the op puts its gain under, at a pixel
/// whose brightest channel is `brightest`: one well under the clip,
/// nothing at it. What a mask's bands are put on under at the finish.
#[inline]
pub fn clip_fade(brightest: f32, clip_level: f32) -> f32 {
    if clip_level.is_finite() {
        1.0 - smoothstep(clip_level * CLIP_FADE, clip_level, brightest)
    } else {
        1.0
    }
}

/// Put `shift(fade, upper, base)` stops on the picture as a gain,
/// `fade` the fade toward the clip at the pixel. The fade goes into
/// the shift so that each band keeps the order of its multiplies, the
/// shader's, to the bit: `fade * k * band`.
fn apply_shift(
    image: &mut WorkingImage,
    upper: &[f32],
    base: &[f32],
    clip_level: f32,
    shift: impl Fn(f32, f32, f32) -> f32 + Sync,
) {
    image
        .data
        .par_chunks_mut(3)
        .zip(upper.par_iter())
        .zip(base.par_iter())
        .for_each(|((px, &u), &b)| {
            let clip = clip_fade(px[0].max(px[1]).max(px[2]), clip_level);
            let gain = shift(clip, u, b).exp2();
            px[0] *= gain;
            px[1] *= gain;
            px[2] *= gain;
        });
}

/// Clarity's weight at a base luminance in stops about mid grey: one
/// through the mid-tones, fading to nothing at the ends of the
/// scale.
#[inline]
fn midtone_weight_with(stops: f32, shadow_fade: (f32, f32)) -> f32 {
    smoothstep(shadow_fade.0, shadow_fade.1, stops)
        * (1.0 - smoothstep(CLARITY_HIGHLIGHT_FADE.0, CLARITY_HIGHLIGHT_FADE.1, stops))
}

#[inline]
fn smoothstep(e0: f32, e1: f32, x: f32) -> f32 {
    let t = ((x - e0) / (e1 - e0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// The planes the guided filter works in, three of the picture's
/// size: the answer is left in `a`.
struct Scratch {
    a: Vec<f32>,
    b: Vec<f32>,
    tmp: Vec<f32>,
}

impl Scratch {
    fn new(n: usize) -> Self {
        Self {
            a: vec![0.0; n],
            b: vec![0.0; n],
            tmp: vec![0.0; n],
        }
    }

    /// The guided filter on the grid of `step`, the exact one at a
    /// step of one.
    fn filter(
        &mut self,
        input: &[f32],
        width: usize,
        height: usize,
        radius: usize,
        epsilon: f32,
        step: usize,
    ) {
        if step > 1 {
            self.coarse_guided_filter(input, width, height, radius, epsilon, step);
        } else {
            self.guided_filter(input, width, height, radius, epsilon);
        }
    }

    /// The guided filter of `input` by itself: in every window of
    /// radius `radius` the least-squares line `a * input + b`, `a`
    /// shrunk by `epsilon` against the window's variance, the two
    /// coefficients averaged over the windows a pixel is in. Where the
    /// variance is well above epsilon `a` is near one and the picture
    /// passes through; well below it, `a` is near zero and the
    /// window's mean comes out. The answer is left in `self.a` until
    /// the next call.
    fn guided_filter(
        &mut self,
        input: &[f32],
        width: usize,
        height: usize,
        radius: usize,
        epsilon: f32,
    ) {
        let Scratch { a, b, tmp } = self;
        // a: the mean; b: the mean of the squares.
        a.copy_from_slice(input);
        box_mean(a, tmp, width, height, radius);
        b.par_iter_mut()
            .zip(input.par_iter())
            .for_each(|(sq, &v)| *sq = v * v);
        box_mean(b, tmp, width, height, radius);
        // b: the slope; a: the intercept.
        b.par_iter_mut()
            .zip(a.par_iter_mut())
            .for_each(|(sq, mean)| {
                let var = (*sq - *mean * *mean).max(0.0);
                let slope = var / (var + epsilon);
                *sq = slope;
                *mean -= slope * *mean;
            });
        // Each averaged over the windows, then the answer.
        box_mean(b, tmp, width, height, radius);
        box_mean(a, tmp, width, height, radius);
        a.par_iter_mut()
            .zip(b.par_iter())
            .zip(input.par_iter())
            .for_each(|((o, &slope), &v)| *o += slope * v);
    }

    /// [`Scratch::guided_filter`] with its coefficients taken on a grid
    /// of `step` by `step` blocks: `input` and its square are each
    /// reduced to their block sums, and every window's mean and mean
    /// square are those sums over the pixels the window's blocks hold,
    /// so they are the full-size ones to within the window's edge
    /// snapped to the grid (squaring the reduced `input` instead would
    /// drop the variance finer than a block from every window, and a
    /// textured window would look flatter than it is). A last block
    /// cut short by the picture's edge counts for the pixels it holds,
    /// in the windows and in the averages of the slope and intercept
    /// over them alike. The windows are those of [`coarse_radius`]
    /// blocks; the averaged slope and intercept are taken back to full
    /// size bilinearly, each block's at its center, and put on the
    /// full-size `input`. The answer is left in `self.a`.
    fn coarse_guided_filter(
        &mut self,
        input: &[f32],
        width: usize,
        height: usize,
        radius: usize,
        epsilon: f32,
        step: usize,
    ) {
        let (cw, ch) = (width.div_ceil(step), height.div_ceil(step));
        let r = coarse_radius(radius, step);
        // Each block's sums and its share of a full block's pixels,
        // all over a full block's count: a full block's sums are its
        // means and its share one.
        let area = (step * step) as f32;
        let mut mean = vec![0.0f32; cw * ch];
        let mut sq = vec![0.0f32; cw * ch];
        let mut share = vec![0.0f32; cw * ch];
        mean.par_chunks_mut(cw)
            .zip(sq.par_chunks_mut(cw))
            .zip(share.par_chunks_mut(cw))
            .enumerate()
            .for_each(|(by, ((mean, sq), share))| {
                let (y0, y1) = (by * step, ((by + 1) * step).min(height));
                for row in input[y0 * width..y1 * width].chunks_exact(width) {
                    for ((m, q), block) in mean.iter_mut().zip(sq.iter_mut()).zip(row.chunks(step))
                    {
                        for &v in block {
                            *m += v;
                            *q += v * v;
                        }
                    }
                }
                for (bx, ((m, q), c)) in mean.iter_mut().zip(sq.iter_mut()).zip(share).enumerate() {
                    *m /= area;
                    *q /= area;
                    *c = ((y1 - y0) * step.min(width - bx * step)) as f32 / area;
                }
            });
        // A window's pixels as a share of its blocks: what each box
        // mean over the grid is divided by to be a mean over pixels.
        let mut tmp = vec![0.0f32; cw * ch];
        let mut held = share.clone();
        box_mean(&mut held, &mut tmp, cw, ch, r);
        // The filter's first stages on the grid, as the exact one has
        // them: sq the slope, mean the intercept, each averaged.
        box_mean(&mut mean, &mut tmp, cw, ch, r);
        box_mean(&mut sq, &mut tmp, cw, ch, r);
        sq.par_iter_mut()
            .zip(mean.par_iter_mut())
            .zip(held.par_iter().zip(share.par_iter()))
            .for_each(|((sq, mean), (&held, &share))| {
                let (m, q) = (*mean / held, *sq / held);
                let var = (q - m * m).max(0.0);
                let slope = var / (var + epsilon);
                *sq = slope * share;
                *mean = (m - slope * m) * share;
            });
        box_mean(&mut sq, &mut tmp, cw, ch, r);
        box_mean(&mut mean, &mut tmp, cw, ch, r);
        sq.par_iter_mut()
            .zip(mean.par_iter_mut())
            .zip(held.par_iter())
            .for_each(|((slope, intercept), &held)| {
                *slope /= held;
                *intercept /= held;
            });
        // Back to full size: each row's two grid rows blended down the
        // column, then each pixel's two blocks along the row.
        let across = bilinear_taps(width, step);
        let down = bilinear_taps(height, step);
        self.a
            .par_chunks_mut(width)
            .zip(input.par_chunks(width))
            .zip(down.par_iter())
            .for_each_init(
                || (vec![0.0f32; cw], vec![0.0f32; cw]),
                |(slope, intercept), ((out, row), &(j0, j1, t))| {
                    let lerp = |dst: &mut [f32], grid: &[f32]| {
                        let (g0, g1) =
                            (&grid[j0 * cw..(j0 + 1) * cw], &grid[j1 * cw..(j1 + 1) * cw]);
                        for ((d, &a), &b) in dst.iter_mut().zip(g0).zip(g1) {
                            *d = a + t * (b - a);
                        }
                    };
                    lerp(slope, &sq);
                    lerp(intercept, &mean);
                    for ((o, &v), &(i0, i1, t)) in out.iter_mut().zip(row).zip(&across) {
                        let a = slope[i0] + t * (slope[i1] - slope[i0]);
                        let b = intercept[i0] + t * (intercept[i1] - intercept[i0]);
                        *o = a * v + b;
                    }
                },
            );
    }
}

/// The radius in blocks of `step` whose window, `(2r + 1) * step`
/// pixels across, is nearest the full-size window of `2 * radius + 1`:
/// 37 blocks for 150 pixels at a step of four, 300 pixels against 301.
pub fn coarse_radius(radius: usize, step: usize) -> usize {
    (((2 * radius + 1) as f32 / step as f32 - 1.0) / 2.0)
        .max(0.0)
        .round() as usize
}

/// For each of `len` pixels along an axis, the two blocks of `step`
/// whose centers it lies between and how far it is from the first to
/// the second, clamped to the first and the last block's centers. A
/// last block cut short by the edge has its center in the middle of
/// what is inside.
fn bilinear_taps(len: usize, step: usize) -> Vec<(usize, usize, f32)> {
    let blocks = len.div_ceil(step);
    let center = |b: usize| (b * step) as f32 + (step.min(len - b * step) - 1) as f32 / 2.0;
    let mut b = 0;
    (0..len)
        .map(|x| {
            let x = x as f32;
            while b + 1 < blocks && center(b + 1) <= x {
                b += 1;
            }
            if b + 1 == blocks || x <= center(b) {
                (b, b, 0.0)
            } else {
                (b, b + 1, (x - center(b)) / (center(b + 1) - center(b)))
            }
        })
        .collect()
}

/// The mean over a window of `radius` each way, in place, the window
/// cut at the picture's edge and the mean taken over what is inside:
/// two passes of running sums, so the cost is the same at any radius.
/// The row pass reads `data` and writes `tmp`, the column pass reads
/// `tmp` and writes `data`, so no third plane is needed.
fn box_mean(data: &mut [f32], tmp: &mut [f32], w: usize, h: usize, r: usize) {
    // Along the rows.
    tmp.par_chunks_mut(w)
        .zip(data.par_chunks(w))
        .for_each(|(out, row)| {
            let r = r.min(w.saturating_sub(1));
            let mut sum: f32 = row[..=r].iter().sum();
            let mut count = r + 1;
            for x in 0..w {
                out[x] = sum / count as f32;
                if x + r + 1 < w {
                    sum += row[x + r + 1];
                    count += 1;
                }
                if x >= r {
                    sum -= row[x - r];
                    count -= 1;
                }
            }
        });
    // Down the columns, in bands of rows: each band sums its first
    // window whole, then slides. A band is as tall as the window at
    // least, so the first sum costs no more than the sliding does.
    let r = r.min(h.saturating_sub(1));
    let band = (2 * r + 1).max(64).min(h);
    data.par_chunks_mut(band * w)
        .enumerate()
        .for_each(|(i, out)| {
            let y0 = i * band;
            let rows = out.len() / w;
            let row = |y: usize| &tmp[y * w..(y + 1) * w];
            let mut sum = vec![0.0f32; w];
            let top = y0.saturating_sub(r);
            let bottom = (y0 + r).min(h - 1);
            for y in top..=bottom {
                for (s, v) in sum.iter_mut().zip(row(y)) {
                    *s += v;
                }
            }
            let mut count = bottom + 1 - top;
            for (j, out_row) in out.chunks_exact_mut(w).enumerate() {
                let y = y0 + j;
                let scale = 1.0 / count as f32;
                for (o, s) in out_row.iter_mut().zip(&sum) {
                    *o = s * scale;
                }
                if j + 1 == rows {
                    break;
                }
                if y + r + 1 < h {
                    for (s, v) in sum.iter_mut().zip(row(y + r + 1)) {
                        *s += v;
                    }
                    count += 1;
                }
                if y >= r {
                    for (s, v) in sum.iter_mut().zip(row(y - r)) {
                        *s -= v;
                    }
                    count -= 1;
                }
            }
        });
}

#[cfg(test)]
mod tests {
    use super::*;

    /// No clip: what the tests run under unless they say.
    const NO_CLIP: f32 = f32::INFINITY;

    /// Clarity's filter as the behaviors are tried through it: the
    /// exact one, and the coarse grid forced on a picture too small to
    /// choose it.
    const STEPS: [usize; 2] = [1, COARSE_STEP];

    /// The most a three-stop step's sides move under Structure at
    /// either end, in stops: measured 0.080 on the exact filter, 0.082
    /// on Clarity's grid and 0.085 on Structure's own.
    const STEP_BOUND: f32 = 0.09;
    /// The least a half-stop swell's spread is multiplied by at +1,
    /// and divided by at -1: measured 1.58 to 1.59 up, 1.91 to 1.96
    /// down.
    const SWELL_LIFT: f32 = 1.5;
    /// The most a one-stop hairline or the field beside it moves, in
    /// stops: measured 0.019 on the line and 0.019 beside it, the
    /// field lifted a little a hundred pixels each way as the line
    /// pulls the wide base down by its share of the window.
    const HAIRLINE_BOUND: f32 = 0.025;
    /// The most Structure on each grid is from the exact filter over a
    /// whole picture, its edges included, in stops: measured 0.0039 on
    /// Clarity's step and 0.0116 on Structure's own (0.0034 and 0.0090
    /// away from the edges, held to 0.01 there), the edges a little
    /// worse where the cut blocks' centers sit off the pixels'.
    const COARSE_WHOLE_BOUND: f32 = 0.005;
    const STRUCTURE_COARSE_WHOLE_BOUND: f32 = 0.015;

    /// Every band.
    const ALL: Wanted = Wanted {
        texture: true,
        clarity: true,
        structure: true,
    };

    /// Structure's filter the three ways it is had: exact, on
    /// Clarity's grid, and on its own coarser one.
    const STRUCTURE_STEPS: [usize; 3] = [1, COARSE_STEP, STRUCTURE_COARSE_STEP];

    fn structure(amount: f32) -> LocalContrastOptions {
        LocalContrastOptions {
            structure: amount,
            ..Default::default()
        }
    }

    /// Structure at `amount` with its filter on the grid of `step`.
    fn structure_at(image: &mut WorkingImage, amount: f32, clip: f32, step: usize) {
        let steps = Steps {
            structure: step,
            ..Steps::of(image.width, image.height)
        };
        local_contrast_with_steps(image, &structure(amount), clip, steps);
    }

    /// The log luminance of a row, in stops about mid grey.
    fn row_stops(image: &WorkingImage, y: usize) -> Vec<f32> {
        (0..image.width)
            .map(|x| (luminance(&image.data[(y * image.width + x) * 3..]) / MID_GREY).log2())
            .collect()
    }

    fn luminance(px: &[f32]) -> f32 {
        LUMA[0] * px[0] + LUMA[1] * px[1] + LUMA[2] * px[2]
    }

    fn texture(amount: f32) -> LocalContrastOptions {
        LocalContrastOptions {
            texture: amount,
            ..Default::default()
        }
    }

    fn clarity(amount: f32) -> LocalContrastOptions {
        LocalContrastOptions {
            clarity: amount,
            ..Default::default()
        }
    }

    /// A grey picture from a luminance at each pixel.
    fn grey(w: usize, h: usize, f: impl Fn(usize, usize) -> f32) -> WorkingImage {
        let mut image = WorkingImage::new(w, h);
        for y in 0..h {
            for x in 0..w {
                let v = f(x, y);
                let i = (y * w + x) * 3;
                image.data[i] = v;
                image.data[i + 1] = v;
                image.data[i + 2] = v;
            }
        }
        image
    }

    /// The spread of log luminance over a run of a row, peak to
    /// trough: what a local contrast slider moves.
    fn spread(image: &WorkingImage, y: usize, x0: usize, x1: usize) -> f32 {
        let l: Vec<f32> = (x0..x1)
            .map(|x| luminance(&image.data[(y * image.width + x) * 3..]).log2())
            .collect();
        l.iter().cloned().fold(f32::MIN, f32::max) - l.iter().cloned().fold(f32::MAX, f32::min)
    }

    /// A plain box mean, for the running sums to be checked against.
    fn naive_box_mean(src: &[f32], w: usize, h: usize, r: usize) -> Vec<f32> {
        let mut out = vec![0.0; w * h];
        for y in 0..h {
            for x in 0..w {
                let mut sum = 0.0;
                let mut n = 0;
                for yy in y.saturating_sub(r)..=(y + r).min(h - 1) {
                    for xx in x.saturating_sub(r)..=(x + r).min(w - 1) {
                        sum += src[yy * w + xx];
                        n += 1;
                    }
                }
                out[y * w + x] = sum / n as f32;
            }
        }
        out
    }

    /// The guided filter as the paper writes it: a least-squares line
    /// in every window, the coefficients averaged over the windows a
    /// pixel is in, every window cut at the picture's edge.
    fn naive_guided_filter(input: &[f32], w: usize, h: usize, r: usize, eps: f32) -> Vec<f32> {
        let window = |x: usize, y: usize| {
            (y.saturating_sub(r)..=(y + r).min(h - 1)).flat_map(move |yy| {
                (x.saturating_sub(r)..=(x + r).min(w - 1)).map(move |xx| (xx, yy))
            })
        };
        let mut a = vec![0.0f64; w * h];
        let mut b = vec![0.0f64; w * h];
        for y in 0..h {
            for x in 0..w {
                let values: Vec<f64> = window(x, y)
                    .map(|(xx, yy)| input[yy * w + xx] as f64)
                    .collect();
                let n = values.len() as f64;
                let mean = values.iter().sum::<f64>() / n;
                let var = values.iter().map(|v| (v - mean) * (v - mean)).sum::<f64>() / n;
                let slope = var / (var + eps as f64);
                a[y * w + x] = slope;
                b[y * w + x] = mean - slope * mean;
            }
        }
        let mut out = vec![0.0f32; w * h];
        for y in 0..h {
            for x in 0..w {
                let (mut sa, mut sb, mut n) = (0.0, 0.0, 0.0);
                for (xx, yy) in window(x, y) {
                    sa += a[yy * w + xx];
                    sb += b[yy * w + xx];
                    n += 1.0;
                }
                out[y * w + x] = ((sa / n) * input[y * w + x] as f64 + sb / n) as f32;
            }
        }
        out
    }

    #[test]
    fn the_box_mean_is_the_plain_one_at_every_size_and_radius() {
        // Sizes under, at and over the band, radii that reach past the
        // edges and ones that do not.
        for &(w, h) in &[(1usize, 1usize), (5, 3), (17, 9), (40, 70), (130, 65)] {
            let src: Vec<f32> = (0..w * h)
                .map(|i| ((i * 7919) % 101) as f32 / 101.0 - 0.3)
                .collect();
            for &r in &[0usize, 1, 2, 5, 33] {
                let want = naive_box_mean(&src, w, h, r);
                let mut got = src.clone();
                let mut tmp = vec![0.0; w * h];
                box_mean(&mut got, &mut tmp, w, h, r);
                for (i, (a, b)) in got.iter().zip(&want).enumerate() {
                    assert!((a - b).abs() < 1e-4, "{w}x{h} r={r} at {i}: {a} vs {b}");
                }
            }
        }
    }

    #[test]
    fn the_guided_filter_is_the_papers_and_passes_a_hard_edge_through() {
        // Against the plain per-window least squares on a small
        // picture with structure at every scale and a corner or two
        // of the windows cut.
        let (w, h) = (20, 20);
        let input: Vec<f32> = (0..w * h)
            .map(|i| {
                let (x, y) = ((i % w) as f32, (i / w) as f32);
                0.5 * (x * 0.7).sin() + 0.3 * (y * 0.4).cos() + ((i * 7919) % 101) as f32 / 300.0
            })
            .collect();
        let mut scratch = Scratch::new(w * h);
        for &(r, eps) in &[(2usize, 0.05f32), (3, 0.25), (7, 0.01)] {
            let want = naive_guided_filter(&input, w, h, r, eps);
            scratch.guided_filter(&input, w, h, r, eps);
            for (i, (a, b)) in scratch.a.iter().zip(&want).enumerate() {
                assert!((a - b).abs() < 1e-4, "r={r} eps={eps} at {i}: {a} vs {b}");
            }
        }
        // A four-stop step with the variance of any window across it
        // far above epsilon comes out where it went in, and a flat
        // side is exact.
        let (w, h) = (64, 8);
        let step: Vec<f32> = (0..w * h)
            .map(|i| if i % w < 32 { -2.0 } else { 2.0 })
            .collect();
        let mut scratch = Scratch::new(w * h);
        scratch.guided_filter(&step, w, h, 3, 1e-3);
        for (i, (a, b)) in scratch.a.iter().zip(&step).enumerate() {
            assert!((a - b).abs() < 1e-3, "at {i}: {a} vs {b}");
        }
    }

    #[test]
    fn zero_is_the_identity_and_a_flat_field_stays_flat() {
        let (w, h) = (64, 48);
        let mut image = grey(w, h, |x, y| 0.05 + 0.4 * (x * y % 7) as f32 / 7.0);
        let before = image.clone();
        let stats = local_contrast(&mut image, &LocalContrastOptions::default(), NO_CLIP);
        assert_eq!(image, before);
        assert_eq!(stats.texture_radius, MIN_TEXTURE_RADIUS);
        assert_eq!(stats.clarity_radius, MIN_CLARITY_RADIUS);

        let mut flat = grey(w, h, |_, _| 0.3);
        for options in [
            texture(1.0),
            clarity(-1.0),
            LocalContrastOptions {
                texture: -0.5,
                clarity: 0.7,
                ..Default::default()
            },
        ] {
            for step in STEPS {
                local_contrast_with_step(&mut flat, &options, NO_CLIP, step);
                for px in flat.pixels() {
                    for v in px {
                        assert!((v - 0.3).abs() < 1e-5, "{options:?} step {step}: {px:?}");
                    }
                }
            }
        }
    }

    /// A fine grating, a third of a stop peak to trough, period 6.
    fn grating(x: usize, _: usize) -> f32 {
        0.18 * (1.0 + 0.12 * (x as f32 * std::f32::consts::TAU / 6.0).sin())
    }

    #[test]
    fn texture_lifts_fine_detail_with_plus_and_smooths_it_with_minus() {
        let (w, h) = (96, 32);
        let mut image = grey(w, h, grating);
        let before = spread(&image, h / 2, 20, 76);
        local_contrast(&mut image, &texture(1.0), NO_CLIP);
        let up = spread(&image, h / 2, 20, 76);
        assert!(up > before * 1.5, "{before} -> {up}");

        let mut image = grey(w, h, grating);
        local_contrast(&mut image, &texture(-1.0), NO_CLIP);
        let down = spread(&image, h / 2, 20, 76);
        assert!(down < before * 0.5, "{before} -> {down}");
    }

    /// Fur and grass at 1:1: a grating of a stop and a half peak to
    /// trough, period 6, a third of a stop and more of standard
    /// deviation in a window of the fine radius. Texture +1 lifts it by
    /// over a third (it took 15 percent under the old epsilon), and -1
    /// takes detail away without turning the grating over.
    #[test]
    fn texture_lifts_strong_fine_detail_too() {
        let strong = |x: usize, _: usize| {
            0.18 * (0.75 * (x as f32 * std::f32::consts::TAU / 6.0).sin()).exp2()
        };
        let (w, h) = (96, 32);
        let row = |image: &WorkingImage| row_stops(image, h / 2)[20..76].to_vec();
        let image = grey(w, h, strong);
        let before = row(&image);
        let amplitude = |r: &[f32]| {
            let m = r.iter().sum::<f32>() / r.len() as f32;
            (r.iter().map(|v| (v - m) * (v - m)).sum::<f32>() / r.len() as f32).sqrt()
        };
        let mut up = image.clone();
        local_contrast(&mut up, &texture(1.0), NO_CLIP);
        let lifted = amplitude(&row(&up)) / amplitude(&before);
        assert!(lifted > 1.35, "lifted {lifted}");

        let mut down = image.clone();
        local_contrast(&mut down, &texture(-1.0), NO_CLIP);
        let d = row(&down);
        let kept = amplitude(&d) / amplitude(&before);
        assert!(kept < 0.8, "kept {kept}");
        // Still in phase with the grating where it peaks.
        let corr: f32 = d.iter().zip(&before).map(|(a, b)| a * b).sum();
        assert!(corr > 0.0, "turned over: {corr}");
    }

    /// A glint, one pixel three stops over a flat field, is lifted by no
    /// more than the knee lets it: 0.49 stops at +1 here (radius 2),
    /// where without the knee it gains 1.21 (and 0.36 under the old
    /// epsilon).
    #[test]
    fn texture_holds_a_glint_to_its_knee() {
        let (w, h) = (64, 32);
        let mut image = grey(w, h, |x, y| if (x, y) == (32, h / 2) { 1.44 } else { 0.18 });
        let before = row_stops(&image, h / 2)[32];
        local_contrast(&mut image, &texture(1.0), NO_CLIP);
        let after = row_stops(&image, h / 2);
        let lift = after[32] - before;
        assert!(lift > 0.2 && lift < 0.65, "lift {lift}");
        let ring = after[26..31].iter().cloned().fold(f32::INFINITY, f32::min);
        assert!(ring > -0.12, "ring {ring}");
    }

    #[test]
    fn clarity_leaves_the_fine_band_alone() {
        // The grating at Clarity ±1 keeps its spread within a few
        // percent: the band is between the two radii, and the grain
        // and the fine detail are Texture's alone. So both at +1
        // double the fine band, not quadruple it. A picture wide
        // enough for the radii to be a full-size frame's, three and
        // 125 pixels, since a box's leak depends on its width.
        let (w, h) = (5000, 8);
        assert_eq!(radii(w, h), (3, 125));
        let plain = grey(w, h, grating);
        let before = spread(&plain, h / 2, 2000, 3000);
        for (amount, step) in [1.0, -1.0].into_iter().flat_map(|a| STEPS.map(|s| (a, s))) {
            let mut image = plain.clone();
            local_contrast_with_step(&mut image, &clarity(amount), NO_CLIP, step);
            let after = spread(&image, h / 2, 2000, 3000);
            assert!(
                (after - before).abs() < before * 0.05,
                "clarity {amount} step {step}: {before} -> {after}"
            );
        }
        let mut image = plain.clone();
        local_contrast(&mut image, &texture(1.0), NO_CLIP);
        let texture_alone = spread(&image, h / 2, 2000, 3000);
        assert!(texture_alone > before * 1.5, "{before} -> {texture_alone}");
        for step in STEPS {
            let mut image = plain.clone();
            local_contrast_with_step(
                &mut image,
                &LocalContrastOptions {
                    texture: 1.0,
                    clarity: 1.0,
                    ..Default::default()
                },
                NO_CLIP,
                step,
            );
            let both = spread(&image, h / 2, 2000, 3000);
            assert!(
                (both - texture_alone).abs() < before * 0.05,
                "step {step}: texture alone {texture_alone}, both {both}"
            );
        }
    }

    #[test]
    fn clarity_lifts_a_soft_mid_tone_bump_and_the_edge_is_where_it_was() {
        // A picture wide enough for Clarity's radius to be sixteen
        // pixels; a soft bump a third of a stop high and six pixels
        // of sigma in the middle of a mid grey field, and a hard edge
        // of four stops at the left.
        let (w, h) = (640, 40);
        assert_eq!(radii(w, h).1, 16);
        let scene = |x: usize, _| {
            let d = (x as f32 - 400.0) / 6.0;
            let bump = 0.26 * (-d * d).exp();
            if x < 120 {
                0.18 / 16.0
            } else {
                0.18 * (1.0 + bump)
            }
        };
        for step in STEPS {
            let mut image = grey(w, h, scene);
            let before = spread(&image, h / 2, 360, 440);
            let edge_before = spread(&image, h / 2, 80, 160);
            local_contrast_with_step(&mut image, &clarity(1.0), NO_CLIP, step);
            let up = spread(&image, h / 2, 360, 440);
            assert!(up > before * 1.5, "step {step}: {before} -> {up}");
            // The hard edge is protected: neither side overshoots by
            // more than a third of a stop, where the halo a plain
            // unsharp mask at this radius would leave is two stops.
            let edge_after = spread(&image, h / 2, 80, 160);
            let at = |x: usize| luminance(&image.data[((h / 2) * w + x) * 3..]).log2();
            let bright = (120..160)
                .map(|x| at(x) - (0.18f32).log2())
                .fold(0.0, f32::max);
            let dark = (80..120)
                .map(|x| (0.18f32 / 16.0).log2() - at(x))
                .fold(0.0, f32::max);
            assert!(
                bright < 0.35 && dark < 0.35,
                "step {step}: halo {bright} stops bright, {dark} dark; \
                 edge {edge_before} -> {edge_after}"
            );

            let mut image = grey(w, h, scene);
            local_contrast_with_step(&mut image, &clarity(-1.0), NO_CLIP, step);
            let down = spread(&image, h / 2, 360, 440);
            assert!(down < before * 0.5, "step {step}: {before} -> {down}");
        }
    }

    #[test]
    fn clarity_leaves_the_ends_of_the_scale_alone() {
        // The same bump on a field near the clip, and one deep in the
        // shadows: neither moves much, so nothing is blown or crushed.
        let (w, h) = (640, 40);
        let bump = |x: usize| {
            let d = (x as f32 - 320.0) / 6.0;
            0.3 * (-d * d).exp()
        };
        for step in STEPS {
            let moved = |level: f32| {
                let mut image = grey(w, h, |x, _| level * (1.0 + bump(x)));
                let before = spread(&image, h / 2, 280, 360);
                local_contrast_with_step(&mut image, &clarity(1.0), NO_CLIP, step);
                spread(&image, h / 2, 280, 360) - before
            };
            let mid = moved(0.18);
            let bright = moved(0.9);
            let dark = moved(0.0005);
            assert!(mid > 0.15, "step {step}: mid {mid}");
            assert!(
                bright < mid * 0.2,
                "step {step}: bright {bright} against mid {mid}"
            );
            assert!(
                dark < mid * 0.2,
                "step {step}: dark {dark} against mid {mid}"
            );
        }
    }

    #[test]
    fn a_clipped_plateau_is_left_alone_and_nothing_is_pushed_over_the_clip() {
        // The grating across the picture, and a plateau at the clip
        // in the middle of it, as a blown window would be.
        let (w, h) = (192, 32);
        let clip = 1.0;
        let scene = |x: usize, y: usize| {
            if (80..112).contains(&x) {
                clip
            } else {
                grating(x, y)
            }
        };
        let plain = grey(w, h, scene);
        let mut image = plain.clone();
        local_contrast(&mut image, &texture(1.0), clip);
        for x in 80..112 {
            let (a, b) = (image.pixel(x, h / 2), plain.pixel(x, h / 2));
            assert_eq!(a, b, "at {x}: the plateau is not detail");
        }
        let brightest = image.data.iter().cloned().fold(0.0, f32::max);
        assert!(brightest <= clip, "pushed over the clip: {brightest}");
        // The grating away from it is lifted as before.
        let before = spread(&plain, h / 2, 10, 70);
        let after = spread(&image, h / 2, 10, 70);
        assert!(after > before * 1.5, "{before} -> {after}");
        // With no clip level given, the plateau's edge would move:
        // the guard is what held it.
        let mut unguarded = plain.clone();
        local_contrast(&mut unguarded, &texture(1.0), NO_CLIP);
        let brightest = unguarded.data.iter().cloned().fold(0.0, f32::max);
        assert!(
            brightest > clip,
            "the guard was not what held it: {brightest}"
        );

        // Clarity's the same, on either filter, with the clip in the
        // mid-tones where its weight is whole.
        let clip = 0.4;
        let scene = |x: usize, y: usize| {
            if (80..112).contains(&x) {
                clip
            } else {
                grating(x, y)
            }
        };
        let plain = grey(w, h, scene);
        for step in STEPS {
            let mut image = plain.clone();
            local_contrast_with_step(&mut image, &clarity(1.0), clip, step);
            for x in 80..112 {
                let (a, b) = (image.pixel(x, h / 2), plain.pixel(x, h / 2));
                assert_eq!(a, b, "step {step} at {x}: the plateau is not detail");
            }
            let brightest = image.data.iter().cloned().fold(0.0, f32::max);
            assert!(brightest <= clip, "step {step}: over the clip: {brightest}");
            let mut unguarded = plain.clone();
            local_contrast_with_step(&mut unguarded, &clarity(1.0), NO_CLIP, step);
            let brightest = unguarded.data.iter().cloned().fold(0.0, f32::max);
            assert!(brightest > clip, "step {step}: not the guard: {brightest}");
        }
    }

    #[test]
    fn the_gain_keeps_every_channel_ratio() {
        let (w, h) = (80, 40);
        let mut image = grey(w, h, |x, y| 0.1 + 0.3 * ((x / 3 + y / 5) % 4) as f32 / 4.0);
        for (i, px) in image.pixels_mut().enumerate() {
            px[0] *= 1.4 + (i % 3) as f32 * 0.1;
            px[2] *= 0.6;
        }
        let before = image.clone();
        for step in STEPS {
            let mut image = before.clone();
            local_contrast_with_step(
                &mut image,
                &LocalContrastOptions {
                    texture: 0.8,
                    clarity: 0.6,
                    ..Default::default()
                },
                NO_CLIP,
                step,
            );
            let mut changed = 0;
            for (a, b) in image.pixels().zip(before.pixels()) {
                assert!((a[0] / a[1] - b[0] / b[1]).abs() < 1e-4, "{a:?} vs {b:?}");
                assert!((a[2] / a[1] - b[2] / b[1]).abs() < 1e-4, "{a:?} vs {b:?}");
                if (a[1] - b[1]).abs() > 1e-4 {
                    changed += 1;
                }
            }
            assert!(
                changed > w * h / 4,
                "step {step}: only {changed} pixels moved"
            );
        }
    }

    #[test]
    fn the_coarse_grid_is_taken_from_a_radius_of_64_and_reports_the_full_one() {
        assert_eq!(clarity_step(MIN_CLARITY_RADIUS), 1);
        assert_eq!(clarity_step(63), 1);
        assert_eq!(clarity_step(64), COARSE_STEP);
        assert_eq!(radii(2540, 1440).1, 64);
        assert_eq!(radii(2539, 1440).1, 63);
        let mut tall = grey(8, 2540, |_, y| 0.18 + 0.05 * ((y / 40) % 2) as f32);
        assert_eq!(
            local_contrast(&mut tall, &clarity(0.5), NO_CLIP).clarity_radius,
            64
        );
        // The window on the grid is the nearest to the full-size one.
        assert_eq!(coarse_radius(150, 4), 37);
        assert_eq!(coarse_radius(205, 4), 51);
        assert_eq!(coarse_radius(64, 4), 16);
        assert_eq!(coarse_radius(16, 1), 16);
        // The status line keeps the radius of the full-size picture.
        let mut image = grey(2560, 8, |x, _| 0.18 + 0.05 * ((x / 40) % 2) as f32);
        let stats = local_contrast(&mut image, &clarity(0.5), NO_CLIP);
        assert_eq!((stats.texture_radius, stats.clarity_radius), (2, 64));
    }

    #[test]
    fn the_taps_put_each_block_at_its_center_and_clamp_at_the_edges() {
        // Ten pixels in blocks of four: centers at 1.5, 5.5 and 8.5,
        // the last block two pixels wide.
        let taps = bilinear_taps(10, 4);
        assert_eq!(taps[0], (0, 0, 0.0));
        assert_eq!(taps[1], (0, 0, 0.0));
        assert_eq!(taps[2], (0, 1, 0.125));
        assert_eq!(taps[5], (0, 1, 0.875));
        assert_eq!(taps[6], (1, 2, 0.5 / 3.0));
        assert_eq!(taps[8], (1, 2, 2.5 / 3.0));
        assert_eq!(taps[9], (2, 2, 0.0));
        assert_eq!(
            bilinear_taps(3, 1),
            vec![(0, 0, 0.0), (1, 1, 0.0), (2, 2, 0.0)]
        );
    }

    /// A plane of log luminance with structure at every scale: a fine
    /// grating, a soft bump, a long swell, a three-stop edge, a hash
    /// of grain.
    fn textured_log(w: usize, h: usize) -> Vec<f32> {
        (0..w * h)
            .map(|i| {
                let (x, y) = ((i % w) as f32, (i / w) as f32);
                let edge = if x > 1300.0 + 0.3 * y { 3.0 } else { 0.0 };
                let d = ((x - 700.0).powi(2) + (y - 250.0).powi(2)) / (40.0 * 40.0);
                0.15 * (x * std::f32::consts::TAU / 6.0).sin()
                    + 0.4 * (-d).exp()
                    + 0.8 * (x / 300.0).sin() * (y / 170.0).cos()
                    + edge
                    - 2.0
                    + ((i * 2654435761) % 1000) as f32 / 1000.0 * 0.1
            })
            .collect()
    }

    #[test]
    fn the_coarse_filter_is_the_exact_one_to_the_edges_at_any_size() {
        // Sides that are not multiples of the step, so the last row
        // and column of blocks are cut short, over the whole plane:
        // a short block counts for the pixels it holds, or the edges
        // are where it shows.
        for (w, h) in [(2601, 501), (2603, 1001)] {
            let r = radii(w, h).1;
            assert_eq!(clarity_step(r), COARSE_STEP);
            let input = textured_log(w, h);
            let mut exact = Scratch::new(w * h);
            exact.guided_filter(&input, w, h, r, CLARITY_EPSILON);
            let mut coarse = Scratch::new(w * h);
            coarse.coarse_guided_filter(&input, w, h, r, CLARITY_EPSILON, COARSE_STEP);
            let worst = coarse
                .a
                .iter()
                .zip(&exact.a)
                .map(|(a, b)| (a - b).abs())
                .fold(0.0f32, f32::max);
            assert!(worst < 0.006, "{w}x{h}: worst {worst} stops");
        }
    }

    #[test]
    fn the_coarse_filter_is_the_exact_one_away_from_the_edges() {
        // A picture large enough to take the grid, filtered at its
        // radius both ways.
        let (w, h) = (2600, 500);
        let r = radii(w, h).1;
        assert_eq!(clarity_step(r), COARSE_STEP);
        let input = textured_log(w, h);
        let mut exact = Scratch::new(w * h);
        exact.guided_filter(&input, w, h, r, CLARITY_EPSILON);
        let mut coarse = Scratch::new(w * h);
        coarse.coarse_guided_filter(&input, w, h, r, CLARITY_EPSILON, COARSE_STEP);
        let (mut worst, mut sum, mut n) = (0.0f32, 0.0f64, 0);
        for y in r..h - r {
            for x in r..w - r {
                let d = (coarse.a[y * w + x] - exact.a[y * w + x]).abs();
                worst = worst.max(d);
                sum += d as f64;
                n += 1;
            }
        }
        let mean = sum / n as f64;
        assert!(
            worst < 0.01 && mean < 0.001,
            "worst {worst} mean {mean} stops"
        );

        // And the picture: Clarity at either end, in stops of the
        // luminance it comes out with.
        let image = {
            let mut im = WorkingImage::new(w, h);
            for (px, &l) in im.pixels_mut().zip(&input) {
                *px = [MID_GREY * l.exp2(); 3];
            }
            im
        };
        for amount in [1.0, -1.0] {
            let mut exact = image.clone();
            local_contrast_with_step(&mut exact, &clarity(amount), NO_CLIP, 1);
            let mut coarse = image.clone();
            local_contrast(&mut coarse, &clarity(amount), NO_CLIP);
            let mut worst = 0.0f32;
            for y in r..h - r {
                for x in r..w - r {
                    let (a, b) = (exact.pixel(x, y), coarse.pixel(x, y));
                    worst = worst.max((luminance(&a) / luminance(&b)).log2().abs());
                }
            }
            assert!(worst < 0.01, "clarity {amount}: {worst} stops");
        }
    }

    /// A colored picture with texture at every scale and a few
    /// pixels past the clip.
    fn colored(w: usize, h: usize) -> WorkingImage {
        let mut image = WorkingImage::new(w, h);
        for y in 0..h {
            for x in 0..w {
                let fine = ((x * 7 + y * 13) % 5) as f32 / 5.0;
                let coarse = ((x as f32 / 23.0).sin() * (y as f32 / 17.0).cos() + 1.0) / 2.0;
                let v = 0.02 + 0.5 * coarse + 0.1 * fine;
                let i = (y * w + x) * 3;
                image.data[i] = v * 1.1;
                image.data[i + 1] = v;
                image.data[i + 2] = v * 0.8;
                if (x / 9 + y / 11) % 13 == 0 {
                    image.data[i] = 1.2;
                }
            }
        }
        image
    }

    /// The bands put on as the global puts them, one after the other
    /// with the clip read again before the second, are the op's own
    /// picture; the bands made on their own are the ones made with
    /// the op; and asking for them leaves the op's picture as it was.
    #[test]
    fn the_bands_put_on_by_hand_are_the_op() {
        let image = colored(160, 120);
        let clip = 1.0;
        for options in [
            texture(0.7),
            clarity(-0.6),
            LocalContrastOptions {
                texture: -0.5,
                clarity: 0.8,
                ..Default::default()
            },
            structure(0.9),
            LocalContrastOptions {
                texture: 0.3,
                clarity: -0.4,
                structure: -0.7,
                ..Default::default()
            },
        ] {
            let mut op = image.clone();
            local_contrast(&mut op, &options, clip);
            let mut with = image.clone();
            let (_, made) = local_contrast_with_bands(&mut with, &options, clip, ALL);
            assert_eq!(with.data, op.data, "asking for the bands moved the op");
            let alone = bands(&image, ALL);
            assert_eq!(alone, made);
            let (tb, cb, sb) = (
                made.texture.unwrap(),
                made.clarity.unwrap(),
                made.structure.unwrap(),
            );
            let mut by_hand = image.clone();
            for (((px, &t), &c), &s) in by_hand
                .data
                .as_chunks_mut::<3>()
                .0
                .iter_mut()
                .zip(&tb)
                .zip(&cb)
                .zip(&sb)
            {
                for (k, band) in [
                    (options.texture * TEXTURE_GAIN, t),
                    (options.clarity * CLARITY_GAIN, c),
                    (options.structure * STRUCTURE_GAIN, s),
                ] {
                    let fade = clip_fade(px[0].max(px[1]).max(px[2]), clip);
                    let gain = (fade * k * band).exp2();
                    px.iter_mut().for_each(|v| *v *= gain);
                }
            }
            for (a, b) in by_hand.data.iter().zip(&op.data) {
                assert!(
                    (a - b).abs() <= 1e-5 * b.abs().max(1.0),
                    "{a} {b} {options:?}"
                );
            }
        }
        // Only what is asked for.
        let only = bands(
            &image,
            Wanted {
                clarity: true,
                ..Default::default()
            },
        );
        assert!(only.texture.is_none() && only.clarity.is_some() && only.structure.is_none());
        assert_eq!(bands(&image, Wanted::default()), Bands::default());
    }

    #[test]
    fn structure_at_zero_is_the_identity_and_a_flat_field_stays_flat() {
        let (w, h) = (300, 40);
        let mut image = grey(w, h, |x, y| 0.05 + 0.4 * (x * y % 7) as f32 / 7.0);
        let before = image.clone();
        let stats = local_contrast(&mut image, &structure(0.0), NO_CLIP);
        assert_eq!(image, before);
        assert_eq!(stats.structure_radius, 25);
        assert_eq!(
            local_contrast(&mut image, &structure(1.0), NO_CLIP).structure_radius,
            25
        );
        for step in STRUCTURE_STEPS {
            for amount in [1.0, -1.0] {
                let mut flat = grey(w, h, |_, _| 0.3);
                structure_at(&mut flat, amount, NO_CLIP, step);
                for px in flat.pixels() {
                    for v in px {
                        assert!((v - 0.3).abs() < 1e-5, "{amount} step {step}: {px:?}");
                    }
                }
            }
        }
    }

    /// A wide picture: Structure's radius 100 pixels, Clarity's 30.
    const WIDE: (usize, usize) = (1200, 24);

    #[test]
    fn structure_puts_no_halo_on_a_step() {
        // Three stops, from a shadow to mid grey, across the middle;
        // at either end of the slider, on each filter.
        let (w, h) = WIDE;
        assert_eq!((radii(w, h).1, structure_radius(w, h)), (30, 100));
        let dark = MID_GREY / 8.0;
        let scene = |x: usize, _| if x < w / 2 { dark } else { MID_GREY };
        for step in STRUCTURE_STEPS {
            for amount in [1.0f32, -1.0] {
                let mut image = grey(w, h, scene);
                structure_at(&mut image, amount, NO_CLIP, step);
                let l = row_stops(&image, h / 2);
                // How far each side moved off where it was, the worst
                // pixel: a halo is the bright side lifted beside the
                // edge and the dark side pushed down.
                let bright = l[w / 2..].iter().map(|v| v.abs()).fold(0.0, f32::max);
                let shadow = l[..w / 2]
                    .iter()
                    .map(|v| (v + 3.0).abs())
                    .fold(0.0, f32::max);
                eprintln!("step {step} amount {amount}: bright {bright} dark {shadow}");
                assert!(
                    bright < STEP_BOUND && shadow < STEP_BOUND,
                    "step {step} amount {amount}: {bright} bright, {shadow} dark"
                );
            }
        }
    }

    #[test]
    fn structure_lifts_a_slow_swell() {
        // A swell of half a stop with a sigma of 40 pixels, under half
        // Structure's radius, on a mid grey field: lifted at +1 and
        // flattened at -1.
        let (w, h) = WIDE;
        let scene = |x: usize, _| {
            let d = (x as f32 - 600.0) / 40.0;
            MID_GREY * (0.5 * (-d * d / 2.0).exp()).exp2()
        };
        for step in STRUCTURE_STEPS {
            let plain = grey(w, h, scene);
            let before = spread(&plain, h / 2, 400, 800);
            let mut up = plain.clone();
            structure_at(&mut up, 1.0, NO_CLIP, step);
            let mut down = plain.clone();
            structure_at(&mut down, -1.0, NO_CLIP, step);
            let (up, down) = (spread(&up, h / 2, 400, 800), spread(&down, h / 2, 400, 800));
            eprintln!("step {step}: swell {before} -> {up} and {down}");
            assert!(up > before * SWELL_LIFT, "step {step}: {before} -> {up}");
            assert!(
                down < before / SWELL_LIFT,
                "step {step}: {before} -> {down}"
            );
        }
    }

    #[test]
    fn structure_leaves_a_straight_ramp_and_clarity_s_scale_alone() {
        // A ramp of two stops across the picture: every window's line
        // fits it, so the base is the ramp and there is nothing to
        // lift but at the ends, where the window is cut.
        let (w, h) = WIDE;
        let ramp = |x: usize, _| MID_GREY * (2.0 * x as f32 / w as f32 - 1.0).exp2();
        let plain = grey(w, h, ramp);
        let mut image = plain.clone();
        local_contrast(&mut image, &structure(1.0), NO_CLIP);
        let (a, b) = (row_stops(&plain, h / 2), row_stops(&image, h / 2));
        // Inside twice the radius of the ends, where no window
        // averaged reaches past them.
        let r = 2 * structure_radius(w, h);
        let inside = (r..w - r).map(|x| (a[x] - b[x]).abs()).fold(0.0, f32::max);
        eprintln!("ramp: {inside} stops inside");
        assert!(inside < 0.01, "{inside} stops");

        // Clarity's soft bump, six pixels of sigma, is Clarity's and
        // not Structure's: its spread moves a fifth as much at most
        // (measured 0.15 of it), the part of the bump Clarity's base
        // keeps where its window's variance protects it.
        let bump = |x: usize, _| {
            let d = (x as f32 - 600.0) / 6.0;
            MID_GREY * (1.0 + 0.26 * (-d * d).exp())
        };
        let plain = grey(w, h, bump);
        let before = spread(&plain, h / 2, 560, 640);
        let moved = |options: &LocalContrastOptions| {
            let mut image = plain.clone();
            local_contrast(&mut image, options, NO_CLIP);
            spread(&image, h / 2, 560, 640) - before
        };
        let (by_clarity, by_structure) = (moved(&clarity(1.0)), moved(&structure(1.0)));
        eprintln!("bump: clarity {by_clarity}, structure {by_structure}");
        assert!(by_structure.abs() < by_clarity * 0.2);
    }

    #[test]
    fn structure_puts_no_rim_on_a_hairline() {
        // A dark hairline a pixel wide, a stop under a mid grey field,
        // and a bright one a stop over: neither gets a rim, and the
        // line itself stays where it was.
        let (w, h) = WIDE;
        for (line, name) in [(0.5f32, "dark"), (2.0, "bright")] {
            let scene = |x: usize, _| if x == 600 { MID_GREY * line } else { MID_GREY };
            for step in STRUCTURE_STEPS {
                for amount in [1.0f32, -1.0] {
                    let mut image = grey(w, h, scene);
                    structure_at(&mut image, amount, NO_CLIP, step);
                    let l = row_stops(&image, h / 2);
                    let rim = (0..w)
                        .filter(|&x| x != 600)
                        .map(|x| l[x].abs())
                        .fold(0.0, f32::max);
                    let on = (l[600] - line.log2()).abs();
                    eprintln!("{name} step {step} amount {amount}: rim {rim} line {on}");
                    assert!(
                        rim < HAIRLINE_BOUND && on < HAIRLINE_BOUND,
                        "{name} step {step} amount {amount}: rim {rim}, line {on}"
                    );
                }
            }
        }
    }

    #[test]
    fn structure_s_band_is_bounded_by_its_knee() {
        // A picture with everything in it, hard edges of three stops
        // included: the band never passes the knee, nor the shift at
        // either end of the slider the gain times it.
        let (w, h) = (1200, 300);
        let log = textured_log(w, h);
        let mut image = WorkingImage::new(w, h);
        for (px, &l) in image.pixels_mut().zip(&log) {
            *px = [MID_GREY * l.exp2(); 3];
        }
        let made = bands(
            &image,
            Wanted {
                structure: true,
                ..Default::default()
            },
        );
        let band = made.structure.unwrap();
        let worst = band.iter().map(|v| v.abs()).fold(0.0, f32::max);
        eprintln!("band at most {worst} stops");
        assert!(worst <= STRUCTURE_KNEE, "{worst}");
        assert!(worst > STRUCTURE_KNEE * 0.25, "a band of nothing: {worst}");
        for amount in [1.0f32, -1.0] {
            let mut out = image.clone();
            local_contrast(&mut out, &structure(amount), NO_CLIP);
            let moved = out
                .pixels()
                .zip(image.pixels())
                .map(|(a, b)| (luminance(a) / luminance(b)).log2().abs())
                .fold(0.0, f32::max);
            assert!(
                moved <= STRUCTURE_GAIN * STRUCTURE_KNEE + 1e-4,
                "{amount}: {moved}"
            );
        }
        // The knee: the band itself while it is small, never past it.
        assert!((structure_band(0.05, 0.0) - 0.05).abs() < 0.002);
        assert!((structure_band(5.0, 0.0) - STRUCTURE_KNEE).abs() < 1e-4);
        assert_eq!(structure_band(-5.0, 0.0), -structure_band(5.0, 0.0));
    }

    #[test]
    fn structure_leaves_the_clipped_and_the_ends_of_the_scale_alone() {
        let (w, h) = WIDE;
        let swell = |x: usize| {
            let d = (x as f32 - 600.0) / 40.0;
            0.5 * (-d * d / 2.0).exp()
        };
        let moved = |level: f32| {
            let mut image = grey(w, h, |x, _| level * swell(x).exp2());
            let before = spread(&image, h / 2, 400, 800);
            local_contrast(&mut image, &structure(1.0), NO_CLIP);
            spread(&image, h / 2, 400, 800) - before
        };
        let (mid, bright, dark) = (moved(MID_GREY), moved(0.9), moved(0.0005));
        assert!(
            bright < mid * 0.2 && dark < mid * 0.2,
            "{mid} {bright} {dark}"
        );
        // Nothing over the clip, and a plateau at it left as it was.
        let clip = 0.4;
        let scene = |x: usize, _| {
            if (560..640).contains(&x) {
                clip
            } else {
                MID_GREY * swell(x).exp2()
            }
        };
        let plain = grey(w, h, scene);
        let mut image = plain.clone();
        local_contrast(&mut image, &structure(1.0), clip);
        for x in 560..640 {
            assert_eq!(image.pixel(x, h / 2), plain.pixel(x, h / 2), "at {x}");
        }
        let brightest = image.data.iter().cloned().fold(0.0, f32::max);
        assert!(brightest <= clip, "{brightest}");
    }

    #[test]
    fn structure_s_coarse_filters_are_the_exact_one() {
        // Structure at either end on each grid against the exact
        // filter, in stops of the luminance, over the whole picture,
        // its edges included, and away from them. Sides that are not
        // multiples of either step, so the last blocks are cut short.
        let (w, h) = (1203, 601);
        let log = textured_log(w, h);
        let mut image = WorkingImage::new(w, h);
        for (px, &l) in image.pixels_mut().zip(&log) {
            *px = [MID_GREY * l.exp2(); 3];
        }
        let r = structure_radius(w, h);
        for amount in [1.0, -1.0] {
            let mut exact = image.clone();
            structure_at(&mut exact, amount, NO_CLIP, 1);
            for (step, whole_bound) in [
                (COARSE_STEP, COARSE_WHOLE_BOUND),
                (STRUCTURE_COARSE_STEP, STRUCTURE_COARSE_WHOLE_BOUND),
            ] {
                let mut coarse = image.clone();
                structure_at(&mut coarse, amount, NO_CLIP, step);
                let (mut whole, mut inside) = (0.0f32, 0.0f32);
                for y in 0..h {
                    for x in 0..w {
                        let (a, b) = (exact.pixel(x, y), coarse.pixel(x, y));
                        let d = (luminance(&a) / luminance(&b)).log2().abs();
                        whole = whole.max(d);
                        if (r..w - r).contains(&x) && (r..h - r).contains(&y) {
                            inside = inside.max(d);
                        }
                    }
                }
                eprintln!("structure {amount} step {step}: {whole} stops, {inside} inside");
                assert!(
                    inside < 0.01,
                    "structure {amount} step {step}: {inside} inside"
                );
                assert!(
                    whole < whole_bound,
                    "structure {amount} step {step}: {whole}"
                );
            }
        }
    }

    #[test]
    fn structure_s_steps_follow_its_radius() {
        assert_eq!(structure_radius(6000, 4000), 500);
        assert_eq!(structure_radius(8256, 5504), 688);
        assert_eq!(structure_radius(100, 100), MIN_STRUCTURE_RADIUS);
        assert_eq!(structure_step(63), 1);
        assert_eq!(structure_step(64), COARSE_STEP);
        assert_eq!(structure_step(255), COARSE_STEP);
        assert_eq!(structure_step(256), STRUCTURE_COARSE_STEP);
        // The grid's radius on the largest frame a device takes.
        assert!(coarse_radius(structure_radius(16384, 16384), STRUCTURE_COARSE_STEP) < 128);
        assert!(coarse_radius(255, COARSE_STEP) < 128);
    }

    #[test]
    fn the_radii_follow_the_long_edge() {
        assert_eq!(radii(6000, 4000), (3, 150));
        assert_eq!(radii(4000, 6000), (3, 150));
        assert_eq!(radii(2000, 1333), (2, 50));
        assert_eq!(radii(100, 100), (MIN_TEXTURE_RADIUS, MIN_CLARITY_RADIUS));
    }

    #[test]
    fn a_merge_with_headroom_matches_its_reference_in_the_shadows() {
        // Zero, negative, and non-finite headroom keep the exact
        // default floor and shadow fade; extreme finite headroom keeps
        // the floor strictly positive.
        for h in [0.0, -0.0, -2.0, f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            assert_eq!(floor_at_headroom(h).to_bits(), FLOOR.to_bits());
            assert_eq!(shadow_fade_at_headroom(h), CLARITY_SHADOW_FADE);
        }
        assert!(floor_at_headroom(200.0) > 0.0);
        assert!(floor_at_headroom(200.0).is_finite());

        // Five stops under mid grey: a single frame sits at full
        // weight (1.0), whereas on a merge with headroom the unshifted
        // shadow fade starts early (0.62 at 1.55 stops, 0.0 at 3.0).
        let (w, h) = (128, 64);
        let period = 16.0;
        let shadow_ref = grey(w, h, |x, _| {
            let s = -5.0 + 0.25 * (2.0 * std::f32::consts::PI * x as f32 / period).sin();
            MID_GREY * s.exp2()
        });
        let mid_range = (w / 4, 3 * w / 4);
        let base_spread = spread(&shadow_ref, h / 2, mid_range.0, mid_range.1);

        for headroom in [1.55f32, 3.0] {
            let scale = headroom.exp2();
            let mut merged = shadow_ref.clone();
            for v in &mut merged.data {
                *v /= scale;
            }

            // Clarity: unshifted loses shadow lift; shifted matches the
            // reference frame.
            let mut ref_clarity = shadow_ref.clone();
            local_contrast(&mut ref_clarity, &clarity(1.0), NO_CLIP);
            let ref_lift = spread(&ref_clarity, h / 2, mid_range.0, mid_range.1) - base_spread;

            let mut unshifted = merged.clone();
            local_contrast(&mut unshifted, &clarity(1.0), NO_CLIP);
            let unshifted_lift = spread(&unshifted, h / 2, mid_range.0, mid_range.1) - base_spread;

            let mut shifted = merged.clone();
            local_contrast(&mut shifted, &clarity(1.0).at_headroom(headroom), NO_CLIP);
            let shifted_lift = spread(&shifted, h / 2, mid_range.0, mid_range.1) - base_spread;

            assert!(
                unshifted_lift < ref_lift * 0.7,
                "headroom {headroom}: expected unshifted shadow lift {unshifted_lift} < 70% of ref {ref_lift}"
            );
            assert!(
                (shifted_lift - ref_lift).abs() < 5e-4,
                "headroom {headroom}: shifted clarity lift {shifted_lift} vs ref {ref_lift}"
            );

            // Structure: same shadow fade shift.
            let mut ref_struct = shadow_ref.clone();
            local_contrast(&mut ref_struct, &structure(1.0), NO_CLIP);
            let ref_s_lift = spread(&ref_struct, h / 2, mid_range.0, mid_range.1) - base_spread;

            let mut unshifted_struct = merged.clone();
            local_contrast(&mut unshifted_struct, &structure(1.0), NO_CLIP);
            let unshifted_s_lift =
                spread(&unshifted_struct, h / 2, mid_range.0, mid_range.1) - base_spread;

            let mut shifted_struct = merged.clone();
            local_contrast(
                &mut shifted_struct,
                &structure(1.0).at_headroom(headroom),
                NO_CLIP,
            );
            let shifted_s_lift =
                spread(&shifted_struct, h / 2, mid_range.0, mid_range.1) - base_spread;
            assert!(
                unshifted_s_lift < ref_s_lift * 0.7,
                "headroom {headroom}: expected unshifted structure lift {unshifted_s_lift} < 70% of ref {ref_s_lift}"
            );
            assert!(
                (shifted_s_lift - ref_s_lift).abs() < 5e-4,
                "headroom {headroom}: shifted structure lift {shifted_s_lift} vs ref {ref_s_lift}"
            );

            // Coarse grid path matches the reference frame's coarse
            // grid in the shadows too.
            let coarse = Steps {
                clarity: COARSE_STEP,
                structure: COARSE_STEP,
            };
            let mut ref_coarse = shadow_ref.clone();
            local_contrast_with_steps(&mut ref_coarse, &clarity(1.0), NO_CLIP, coarse);
            let mut merged_coarse = merged.clone();
            local_contrast_with_steps(
                &mut merged_coarse,
                &clarity(1.0).at_headroom(headroom),
                NO_CLIP,
                coarse,
            );
            let ref_c_lift = spread(&ref_coarse, h / 2, mid_range.0, mid_range.1) - base_spread;
            let merged_c_lift =
                spread(&merged_coarse, h / 2, mid_range.0, mid_range.1) - base_spread;
            assert!(
                (merged_c_lift - ref_c_lift).abs() < 5e-4,
                "headroom {headroom}: coarse clarity lift {merged_c_lift} vs ref {ref_c_lift}"
            );

            // Mask bands match the reference frame's bands in the
            // shadows too.
            let ref_bands = bands(&shadow_ref, ALL);
            let merged_bands = bands_at_headroom(&merged, ALL, headroom);
            for (&a, &b) in ref_bands
                .clarity
                .as_ref()
                .unwrap()
                .iter()
                .zip(merged_bands.clarity.as_ref().unwrap())
            {
                assert!(
                    (a - b).abs() < 5e-4,
                    "headroom {headroom}: clarity band {b} vs ref {a}"
                );
            }
            for (&a, &b) in ref_bands
                .structure
                .as_ref()
                .unwrap()
                .iter()
                .zip(merged_bands.structure.as_ref().unwrap())
            {
                assert!(
                    (a - b).abs() < 5e-4,
                    "headroom {headroom}: structure band {b} vs ref {a}"
                );
            }
        }

        // Recovered HDR highlights (above reference white 1.0, yet
        // still below the merge's clip at 1.0 in file stops): keep full
        // weight when CLARITY_HIGHLIGHT_FADE stays in file stops, and
        // fade out approaching the merge's clip.
        let headroom = 3.0;
        let recovered = grey(w, h, |x, _| {
            // +0.5 file stops = +3.5 stops over reference mid grey
            // (well above reference white, still 2 stops under the
            // merge's clip).
            let s = 0.5 + 0.25 * (2.0 * std::f32::consts::PI * x as f32 / period).sin();
            MID_GREY * s.exp2()
        });
        let rec_base = spread(&recovered, h / 2, mid_range.0, mid_range.1);
        let mut rec_out = recovered.clone();
        local_contrast(&mut rec_out, &clarity(1.0).at_headroom(headroom), 1.0);
        let rec_lift = spread(&rec_out, h / 2, mid_range.0, mid_range.1) - rec_base;
        assert!(
            rec_lift > 0.15,
            "recovered HDR highlights should keep Clarity lift: {rec_lift}"
        );

        // Deep shadows near FLOOR (around -16 reference stops ≈ 2.75e-6):
        // at 3 stops of headroom the merge's luminance (~3.4e-7) falls
        // below FLOOR (1e-6) but stays above FLOOR / 8 (1.25e-7).
        // Texture has no shadow fade, so unshifted flattens to FLOOR
        // while at_headroom matches the reference frame.
        let deep_ref = grey(w, h, |x, _| {
            let s = -16.0 + 0.5 * (2.0 * std::f32::consts::PI * x as f32 / 6.0).sin();
            MID_GREY * s.exp2()
        });
        let deep_base = spread(&deep_ref, h / 2, mid_range.0, mid_range.1);
        let mut deep_merged = deep_ref.clone();
        for v in &mut deep_merged.data {
            *v /= headroom.exp2();
        }
        let mut ref_tex = deep_ref.clone();
        local_contrast(&mut ref_tex, &texture(1.0), NO_CLIP);
        let ref_tex_lift = spread(&ref_tex, h / 2, mid_range.0, mid_range.1) - deep_base;

        let mut unshifted_tex = deep_merged.clone();
        local_contrast(&mut unshifted_tex, &texture(1.0), NO_CLIP);
        let unshifted_tex_lift =
            spread(&unshifted_tex, h / 2, mid_range.0, mid_range.1) - deep_base;

        let mut shifted_tex = deep_merged.clone();
        local_contrast(
            &mut shifted_tex,
            &texture(1.0).at_headroom(headroom),
            NO_CLIP,
        );
        let shifted_tex_lift = spread(&shifted_tex, h / 2, mid_range.0, mid_range.1) - deep_base;

        assert!(
            unshifted_tex_lift < 1e-4,
            "unshifted deep shadow should flatten against FLOOR: {unshifted_tex_lift}"
        );
        assert!(
            (shifted_tex_lift - ref_tex_lift).abs() < 5e-4,
            "shifted deep shadow texture lift {shifted_tex_lift} vs ref {ref_tex_lift}"
        );
    }
}
