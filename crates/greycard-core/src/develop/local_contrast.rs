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
mod tests;
