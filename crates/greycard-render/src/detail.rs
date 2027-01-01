//! Detail in a mask: the bands the develop keeps beside the picture so
//! that a mask's Texture, Clarity, Structure, Dehaze, and Sharpen can
//! be put on at the finish, by the mask's weight, where every other
//! part of its look is.
//!
//! The develop's Texture, Clarity, and Structure are bands of the log
//! luminance put on as a gain, and its Dehaze a transmission from a
//! model fitted on a reduced copy; what is costly in each (the
//! filters, the fit) does not depend on the amount, and the amount
//! enters per pixel at the end.
//! So the develop makes the bands once, at the picture's size, when a
//! mask asks for one, and the finish reads them at the pixel and puts
//! on what the masks' amounts there say, as the global op would.
//!
//! The capture sharpen is no band of an amount: it is a deconvolution
//! at the global's radius. What it did to a pixel is kept instead, its
//! delta in stops (`greycard_core::develop::sharpen::delta`), made
//! where the develop sharpens, and a mask's Sharpen puts that on again
//! or takes it off by its weight.
//!
//! Beside them goes the picture the range masks read when the global
//! Detail section is on: the one it ran on, so a Dehaze or a Clarity
//! does not move what a Luminance or Color window takes in.

use greycard_core::develop::dehaze::{self, Reduced};
use greycard_core::develop::local_contrast::{
    self, CLARITY_GAIN, LocalContrastOptions, STRUCTURE_GAIN, TEXTURE_GAIN, Wanted, clip_fade,
    local_contrast_with_bands,
};
use greycard_core::develop::sharpen::{BLACK_PEDESTAL, apply_delta};
use greycard_core::image::WorkingImage;
use greycard_edit::DetailWants;
use half::f16;
use rayon::prelude::*;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

/// What goes with the planes, one value for the picture.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DetailMeta {
    /// The airlight the dehaze's model read off the reduced copy, the
    /// one the global's would read.
    pub airlight: [f32; 3],
    /// The develop's clip level, which the bands' gain fades out at.
    pub clip_level: f32,
    /// Whether the picture beside the planes was sharpened. A mask's
    /// Sharpen is a share of the sharpen, never less than none: over a
    /// picture never sharpened, its summed share is held at zero from
    /// below, so a negative one does nothing.
    pub sharpened: bool,
    /// The pedestal the sharpen's delta was made on and is put on
    /// about, in the picture's levels (`SharpenOptions::pedestal`): a
    /// merge's is under the others' by its headroom.
    pub pedestal: f32,
}

/// The bands of a developed picture, at its size: Texture's band,
/// Clarity's (its mid-tone weight in it), and Structure's (its weight
/// and its knee in it), in stops, and the haze, what a transmission at
/// a strength `s` is `1 - s * haze` of. A band no mask asked for is
/// zero. And the sharpen's delta, when a mask asked for it.
#[derive(Debug, Clone, PartialEq)]
pub struct DetailPlanes {
    pub width: usize,
    pub height: usize,
    /// The texture, clarity, haze, and structure of each pixel, as the
    /// viewport's `Rgba16Float` texture holds them: half floats, since
    /// a band is a few stops at most and its thousandth of one is below
    /// what a gain can show. Empty when no mask asks for any of the
    /// four. Shared, so planes given another delta copy none of it.
    pub data: Arc<[f16]>,
    /// The sharpen's delta at each pixel, in stops, as the viewport's
    /// `R16Float` texture holds it: made where the develop sharpens,
    /// from the picture the sharpen saw.
    pub sharpen: Option<Arc<[f16]>>,
    /// The picture from before the Detail section, which the range
    /// masks read when that section is on
    /// (`Edit::samples_before_detail`): the one the bands are made of,
    /// shared, not copied.
    pub sample: Option<Arc<WorkingImage>>,
    pub meta: DetailMeta,
    /// The bands asked for when these were made.
    pub wants: DetailWants,
}

/// The sharpen's delta, made of `deltas` in stops, as the planes hold
/// it.
pub fn sharpen_delta(deltas: &[f32]) -> Arc<[f16]> {
    deltas
        .par_iter()
        .map(|&d| f16::from_f32(d))
        .collect::<Vec<_>>()
        .into()
}

/// Whether planes of `planes` size fit a picture of `width` by
/// `height`; said in the log, and held in a debug build, when they do
/// not: the masks' Detail is then left off the picture, where it was
/// asked for, so a mismatch is a bug in whoever carried them.
pub fn fits(planes: (usize, usize), width: usize, height: usize, whose: &str) -> bool {
    let fits = planes == (width, height);
    if !fits {
        tracing::warn!(
            "{whose}: the masks' detail planes are {}x{}, the picture {width}x{height}; \
             the masks' Detail is left off",
            planes.0,
            planes.1
        );
        debug_assert!(fits, "detail planes of another size in {whose}");
    }
    fits
}

impl DetailPlanes {
    /// The planes the masks of an edit ask for, of `patched`, the
    /// developed picture with its retouch, before its own Detail: the
    /// bands of it, and the haze of it after the global's local
    /// contrast `global` (none when the global's Texture and Clarity
    /// rest), which is the picture the global's dehaze is fitted on, so
    /// a mask's Dehaze over a global Texture or Clarity clears what the
    /// global's would. None when no mask asks.
    pub fn make(
        patched: &WorkingImage,
        global: Option<LocalContrastOptions>,
        clip_level: f32,
        wants: DetailWants,
    ) -> Option<Self> {
        Self::make_at_scale(patched, global, clip_level, 1.0, wants)
    }

    /// [`Self::make`] on a picture whose samples are `level_scale`
    /// under the scene's exposure (a merge's `headroom.exp2()`, one for
    /// any other file).
    pub fn make_at_scale(
        patched: &WorkingImage,
        global: Option<LocalContrastOptions>,
        clip_level: f32,
        level_scale: f32,
        wants: DetailWants,
    ) -> Option<Self> {
        Self::make_with(
            patched,
            global,
            clip_level,
            level_scale,
            wants,
            None,
            &AtomicBool::new(false),
        )
    }

    /// [`Self::make_at_scale`], taking the texture and clarity bands
    /// from `reuse` where it holds them (planes of the same picture at
    /// the same level scale whose haze was read after another global
    /// local contrast), and giving up, with none, once `cancel` is set:
    /// checked between the bands and the haze, the two costly halves.
    pub fn make_with(
        patched: &WorkingImage,
        global: Option<LocalContrastOptions>,
        clip_level: f32,
        level_scale: f32,
        wants: DetailWants,
        reuse: Option<&DetailPlanes>,
        cancel: &AtomicBool,
    ) -> Option<Self> {
        // The sharpen's delta is not made here, from the picture before
        // the local contrast, but where the develop sharpens.
        let wants = DetailWants {
            sharpen: false,
            sample: false,
            ..wants
        };
        if !wants.bands() {
            return None;
        }
        let (w, h) = (patched.width, patched.height);
        let reuse = reuse.filter(|r| (r.width, r.height) == (w, h));
        let kept = |lane: usize, had: bool| reuse.filter(|_| had).map(|r| (r, lane));
        let reused = [
            kept(0, reuse.is_some_and(|r| r.wants.texture)).filter(|_| wants.texture),
            kept(1, reuse.is_some_and(|r| r.wants.clarity)).filter(|_| wants.clarity),
            kept(3, reuse.is_some_and(|r| r.wants.structure)).filter(|_| wants.structure),
        ];
        let wanted = Wanted {
            texture: wants.texture && reused[0].is_none(),
            clarity: wants.clarity && reused[1].is_none(),
            structure: wants.structure && reused[2].is_none(),
        };
        let global = global.filter(|_| wants.haze);
        let headroom = if level_scale.is_finite() && level_scale > 1.0 {
            level_scale.log2()
        } else {
            0.0
        };
        // With the global's local contrast to read the haze after, the
        // bands still to make come off the same filters it runs.
        let (bands, contrasted) = match global {
            Some(options) => {
                let mut contrasted = patched.clone();
                let (_, bands) = local_contrast_with_bands(
                    &mut contrasted,
                    &options.at_headroom(headroom),
                    clip_level,
                    wanted,
                );
                (bands, Some(contrasted))
            }
            None => (
                local_contrast::bands_at_headroom(patched, wanted, headroom),
                None,
            ),
        };
        if cancel.load(Ordering::Relaxed) {
            return None;
        }
        let (haze, airlight) = if wants.haze {
            haze_of(contrasted.as_ref().unwrap_or(patched), level_scale)
        } else {
            (None, [1.0; 3])
        };
        drop(contrasted);
        if cancel.load(Ordering::Relaxed) {
            return None;
        }
        let mut data = vec![f16::ZERO; w * h * 4];
        let lanes = [bands.texture, bands.clarity, haze, bands.structure];
        for (k, lane) in lanes.iter().enumerate() {
            if let Some(lane) = lane {
                for (px, &v) in data.as_chunks_mut::<4>().0.iter_mut().zip(lane) {
                    px[k] = f16::from_f32(v);
                }
            }
        }
        for (r, k) in reused.into_iter().flatten() {
            for (px, from) in data
                .as_chunks_mut::<4>()
                .0
                .iter_mut()
                .zip(r.data.as_chunks::<4>().0)
            {
                px[k] = from[k];
            }
        }
        Some(Self {
            width: w,
            height: h,
            data: data.into(),
            sharpen: None,
            sample: None,
            meta: DetailMeta {
                airlight,
                clip_level,
                sharpened: true,
                pedestal: BLACK_PEDESTAL,
            },
            wants,
        })
    }

    /// Planes of the sharpen's delta alone, `width` by `height`: what a
    /// mask that asks for its Sharpen and no band is handed.
    pub fn sharpen_only(width: usize, height: usize, clip_level: f32, delta: Arc<[f16]>) -> Self {
        debug_assert_eq!(delta.len(), width * height);
        Self {
            width,
            height,
            data: Arc::from(Vec::new()),
            sharpen: Some(delta),
            sample: None,
            meta: DetailMeta {
                airlight: [1.0; 3],
                clip_level,
                sharpened: true,
                pedestal: BLACK_PEDESTAL,
            },
            wants: DetailWants {
                sharpen: true,
                ..Default::default()
            },
        }
    }

    /// These planes with the sharpen's `delta` beside them, the bands
    /// shared and not copied.
    pub fn with_sharpen(&self, delta: Arc<[f16]>) -> Self {
        debug_assert_eq!(delta.len(), self.width * self.height);
        Self {
            sharpen: Some(delta),
            wants: DetailWants {
                sharpen: true,
                ..self.wants
            },
            ..self.clone()
        }
    }

    /// `planes` with the range masks' `sample` beside them, or the
    /// sample alone when there are none; as they were without one, or
    /// with one of another size than theirs.
    pub fn with_sample(
        planes: Option<Arc<Self>>,
        sample: Option<Arc<WorkingImage>>,
        clip_level: f32,
    ) -> Option<Arc<Self>> {
        let Some(sample) = sample else {
            return planes;
        };
        let (w, h) = (sample.width, sample.height);
        let wants = |wants| DetailWants {
            sample: true,
            ..wants
        };
        Some(Arc::new(match planes {
            Some(p) if (p.width, p.height) == (w, h) => Self {
                sample: Some(sample),
                wants: wants(p.wants),
                ..(*p).clone()
            },
            Some(p) => {
                fits((p.width, p.height), w, h, "the range masks' sample");
                return Some(p);
            }
            None => Self {
                width: w,
                height: h,
                data: Arc::from(Vec::new()),
                sharpen: None,
                sample: Some(sample),
                meta: DetailMeta {
                    airlight: [1.0; 3],
                    clip_level,
                    sharpened: true,
                    pedestal: BLACK_PEDESTAL,
                },
                wants: wants(DetailWants::default()),
            },
        }))
    }

    /// These planes beside a picture that was never sharpened: the
    /// delta is what the sharpen would have done ([`DetailMeta::sharpened`]).
    pub fn unsharpened(mut self) -> Self {
        self.meta.sharpened = false;
        self
    }

    /// The five bands at a pixel, in the planes' order: texture,
    /// clarity, haze, structure, and the sharpen's delta; zero for one
    /// not held.
    #[inline]
    pub fn at(&self, x: usize, y: usize) -> [f32; 5] {
        let i = y * self.width + x;
        let [t, c, h, s] = match self.data.get(i * 4..i * 4 + 4) {
            Some(px) => [px[0], px[1], px[2], px[3]].map(f16::to_f32),
            None => [0.0; 4],
        };
        let delta = self.sharpen.as_ref().map_or(0.0, |d| d[i].to_f32());
        [t, c, h, s, delta]
    }

    /// Whether the four bands' lanes are held: some band was asked for.
    pub fn has_bands(&self) -> bool {
        !self.data.is_empty()
    }

    /// The planes as pictures, for the geometry and the resize to take
    /// as they take the picture ([`BandImages`]).
    pub fn to_image(&self) -> BandImages {
        self.to_image_reduced(1)
    }

    /// [`Self::to_image`] box-averaged by `factor` each way, as
    /// `reduce::reduce` averages the picture, without the full-size
    /// copy in between.
    pub fn to_image_reduced(&self, factor: usize) -> BandImages {
        let factor = factor.max(1);
        let size = if factor == 1 {
            (self.width, self.height)
        } else {
            ((self.width / factor).max(1), (self.height / factor).max(1))
        };
        let bands = self.has_bands();
        BandImages {
            size,
            lanes: bands.then(|| {
                let (data, width, height) = self.lanes_of(factor, [0, 1, 2]);
                WorkingImage {
                    width,
                    height,
                    data,
                }
            }),
            structure: (bands && self.wants.structure).then(|| {
                let (data, width, height) = self.lanes_of(factor, [3]);
                Plane {
                    width,
                    height,
                    data,
                }
            }),
            sharpen: self.sharpen.as_ref().map(|d| {
                let (data, width, height) = reduce_plane(d, self.width, self.height, factor);
                Plane {
                    width,
                    height,
                    data,
                }
            }),
            sample: self.sample.as_ref().map(|s| {
                if factor == 1 {
                    s.clone()
                } else {
                    Arc::new(crate::reduce::reduce(s, factor))
                }
            }),
        }
    }

    /// `N` of the four lanes interleaved, box-averaged by `factor`, and
    /// the size they come to.
    fn lanes_of<const N: usize>(
        &self,
        factor: usize,
        lanes: [usize; N],
    ) -> (Vec<f32>, usize, usize) {
        let factor = factor.max(1);
        if factor == 1 {
            let data = self
                .data
                .as_chunks::<4>()
                .0
                .iter()
                .flat_map(|px| lanes.map(|k| px[k].to_f32()))
                .collect();
            return (data, self.width, self.height);
        }
        let (w, h) = ((self.width / factor).max(1), (self.height / factor).max(1));
        let mut data = vec![0.0f32; w * h * N];
        let n = (factor * factor) as f32;
        data.par_chunks_mut(w * N).enumerate().for_each(|(y, out)| {
            for (x, px) in out.as_chunks_mut::<N>().0.iter_mut().enumerate() {
                let mut sum = [0.0f32; N];
                for sy in y * factor..((y + 1) * factor).min(self.height) {
                    let row = &self.data[sy * self.width * 4..][..self.width * 4];
                    for sx in x * factor..((x + 1) * factor).min(self.width) {
                        let px = &row[sx * 4..sx * 4 + 4];
                        for (s, &k) in sum.iter_mut().zip(&lanes) {
                            *s += px[k].to_f32();
                        }
                    }
                }
                *px = sum.map(|s| s / n);
            }
        });
        (data, w, h)
    }
}

/// A plane of half floats `width` by `height` box-averaged by
/// `factor` each way, as the picture is, and the size it comes to.
fn reduce_plane(
    plane: &[f16],
    width: usize,
    height: usize,
    factor: usize,
) -> (Vec<f32>, usize, usize) {
    if factor <= 1 {
        return (plane.iter().map(|v| v.to_f32()).collect(), width, height);
    }
    let (w, h) = ((width / factor).max(1), (height / factor).max(1));
    let mut data = vec![0.0f32; w * h];
    let n = (factor * factor) as f32;
    data.par_chunks_mut(w).enumerate().for_each(|(y, out)| {
        for (x, o) in out.iter_mut().enumerate() {
            let mut sum = 0.0f32;
            for sy in y * factor..((y + 1) * factor).min(height) {
                let row = &plane[sy * width..][..width];
                for v in &row[x * factor..((x + 1) * factor).min(width)] {
                    sum += v.to_f32();
                }
            }
            *o = sum / n;
        }
    });
    (data, w, h)
}

/// One band as a plane of its own, a value a pixel.
#[derive(Debug, Clone, PartialEq)]
pub struct Plane {
    pub width: usize,
    pub height: usize,
    pub data: Vec<f32>,
}

/// The planes brought into a frame by the steps the picture takes:
/// texture, clarity, and haze in the three channels of `lanes`, when a
/// mask asked for any band, and Structure's band and the sharpen's
/// delta, when a mask asked for them, each in a plane of its own, so
/// that a mask without one costs the geometry and the resize nothing
/// more than it did, and one with it a channel more.
#[derive(Debug, Clone, PartialEq)]
pub struct BandImages {
    /// The size they are all of.
    pub size: (usize, usize),
    pub lanes: Option<WorkingImage>,
    pub structure: Option<Plane>,
    pub sharpen: Option<Plane>,
    /// The range masks' picture ([`DetailPlanes::sample`]), taken
    /// through the same steps.
    pub sample: Option<Arc<WorkingImage>>,
}

impl Plane {
    /// The frame of `geometry` cut from it, as from a channel of the
    /// picture.
    /// At `at` when given, as [`crate::geometry::apply_plane_at`] cuts.
    fn framed(
        &self,
        geometry: &greycard_edit::geometry::Geometry,
        at: Option<(usize, usize)>,
    ) -> Result<Self, crate::geometry::TooLarge> {
        let (data, width, height) = match at {
            Some(size) => crate::geometry::apply_plane_at(
                &self.data,
                self.width,
                self.height,
                geometry,
                size,
            )?,
            None => crate::geometry::apply_plane(&self.data, self.width, self.height, geometry)?,
        };
        Ok(Plane {
            width,
            height,
            data,
        })
    }

    /// Resampled to `w` by `h` as a channel of the picture is.
    fn fit_exact(&self, w: u32, h: u32) -> Self {
        Plane {
            width: w as usize,
            height: h as usize,
            data: crate::export::fit_exact_plane(&self.data, self.width, self.height, w, h)
                .unwrap_or_else(|| self.data.clone()),
        }
    }
}

impl BandImages {
    pub fn width(&self) -> usize {
        self.size.0
    }

    pub fn height(&self) -> usize {
        self.size.1
    }

    /// The five bands at a pixel, in the planes' order: texture,
    /// clarity, haze, structure, and the sharpen's delta.
    #[inline]
    pub fn at(&self, x: usize, y: usize) -> [f32; 5] {
        let [t, c, h] = self.lanes.as_ref().map_or([0.0; 3], |l| l.pixel(x, y));
        let one = |p: &Option<Plane>| p.as_ref().map_or(0.0, |p| p.data[y * p.width + x]);
        [t, c, h, one(&self.structure), one(&self.sharpen)]
    }

    /// The frame of `geometry` cut from each, as from the picture, or
    /// none of it when the frame is too large to hold.
    pub fn framed(
        &self,
        geometry: &greycard_edit::geometry::Geometry,
    ) -> Result<Self, crate::geometry::TooLarge> {
        self.framed_with(geometry, None)
    }

    /// [`Self::framed`] with the frame cut at `size`, as
    /// [`crate::geometry::apply_at`] cuts the picture.
    pub fn framed_at(
        &self,
        geometry: &greycard_edit::geometry::Geometry,
        size: (usize, usize),
    ) -> Result<Self, crate::geometry::TooLarge> {
        self.framed_with(geometry, Some(size))
    }

    fn framed_with(
        &self,
        geometry: &greycard_edit::geometry::Geometry,
        at: Option<(usize, usize)>,
    ) -> Result<Self, crate::geometry::TooLarge> {
        let cut = |i: &WorkingImage| match at {
            Some(size) => crate::geometry::apply_at(i, geometry, size),
            None => crate::geometry::apply(i, geometry),
        };
        let lanes = self.lanes.as_ref().map(cut).transpose()?;
        let structure = self
            .structure
            .as_ref()
            .map(|s| s.framed(geometry, at))
            .transpose()?;
        let sharpen = self
            .sharpen
            .as_ref()
            .map(|s| s.framed(geometry, at))
            .transpose()?;
        let sample = self
            .sample
            .as_ref()
            .map(|s| cut(s.as_ref()).map(Arc::new))
            .transpose()?;
        let size = lanes
            .as_ref()
            .map(|l| (l.width, l.height))
            .or_else(|| structure.as_ref().map(|s| (s.width, s.height)))
            .or_else(|| sharpen.as_ref().map(|s| (s.width, s.height)))
            .or_else(|| sample.as_ref().map(|s| (s.width, s.height)))
            .unwrap_or(self.size);
        Ok(Self {
            size,
            lanes,
            structure,
            sharpen,
            sample,
        })
    }

    /// Each resampled to `w` by `h` as the picture is, or none when
    /// they are that size already. The sharpen's delta is resampled as a
    /// channel is; [`Self::fit_exact_beside`] makes it from the picture.
    pub fn fit_exact(&self, w: u32, h: u32) -> Option<Self> {
        self.fit_exact_with(w, h, true, true)
    }

    /// [`Self::fit_exact`], the range masks' picture resampled too
    /// only `with_sample` and the sharpen's delta only `with_sharpen`,
    /// each left out otherwise.
    fn fit_exact_with(
        &self,
        w: u32,
        h: u32,
        with_sample: bool,
        with_sharpen: bool,
    ) -> Option<Self> {
        if self.size == (w as usize, h as usize) {
            return None;
        }
        Some(Self {
            size: (w as usize, h as usize),
            lanes: self
                .lanes
                .as_ref()
                .map(|l| crate::export::fit_exact(l, w, h).unwrap_or_else(|| l.clone())),
            structure: self.structure.as_ref().map(|s| s.fit_exact(w, h)),
            sharpen: self
                .sharpen
                .as_ref()
                .filter(|_| with_sharpen)
                .map(|s| s.fit_exact(w, h)),
            sample: self
                .sample
                .as_ref()
                .filter(|_| with_sample)
                .map(|s| crate::export::fit_exact(s, w, h).map_or_else(|| s.clone(), Arc::new)),
        })
    }

    /// [`Self::fit_exact`] beside `picture`, these planes' picture
    /// (`sharpened` or not, about `pedestal`), the range masks' picture only
    /// `with_sample`: the sharpen's delta is the one between the
    /// picture and the picture on the sharpen's other side, both
    /// resampled ([`fitted_delta`]), and is not resampled itself. A
    /// picture of another size than the planes' takes the delta
    /// resampled.
    pub fn fit_exact_beside(
        &self,
        w: u32,
        h: u32,
        with_sample: bool,
        picture: &WorkingImage,
        sharpened: bool,
        pedestal: f32,
    ) -> Option<Self> {
        let beside = (picture.width, picture.height) == self.size;
        let mut fitted = self.fit_exact_with(w, h, with_sample, !beside)?;
        if let Some(delta) = self.sharpen.as_ref().filter(|_| beside) {
            fitted.sharpen = Some(fitted_delta(picture, delta, sharpened, pedestal, w, h));
        }
        Some(fitted)
    }

    /// Each at the `size` the export resizes the picture to
    /// ([`crate::export::Settings::resized`]), the range masks' picture
    /// only `with_sample`; none when it is not resized.
    /// [`Self::fit_exact_beside`].
    pub(crate) fn fit(
        &self,
        size: Option<(u32, u32)>,
        with_sample: bool,
        picture: &WorkingImage,
        sharpened: bool,
        pedestal: f32,
    ) -> Option<Self> {
        let (w, h) = size?;
        self.fit_exact_beside(w, h, with_sample, picture, sharpened, pedestal)
    }
}

/// The sharpen's delta for `picture` resized to `w` by `h`: not
/// `delta` resized, but the delta between the two pictures resized,
/// this one and the one on the sharpen's other side (the picture
/// before the sharpen when this one is `sharpened`, the sharpened one
/// otherwise), each pixel's luminance on the pedestal. A delta resized
/// is a mean of stops: the sharpen moves a pixel up and its neighbor
/// down by about as much, and the mean of the two is near none where
/// the sharpen's mark on the resized picture is not. This one takes the
/// resized picture to the other resized picture, in luminance, at a
/// share of one: -1 over a sharpened picture is the unsharpened export
/// at that size, and +1 over one never sharpened the sharpened.
///
/// Both resized luminances are held at the pedestal from below, as the
/// sharpen holds the luminance it reads: dark noise and the filter's
/// lobes take a sum of them toward zero, where a ratio would run away
/// and the delta put on every channel would make a dark pixel a bright
/// colored dot. Exact in luminance only: one gain a pixel, as the
/// sharpen's own, where the resized pictures differ by a color too at a
/// saturated edge. Each luminance is resized as soon as it is made, so
/// one plane of the picture's size is held at a time.
fn fitted_delta(
    picture: &WorkingImage,
    delta: &Plane,
    sharpened: bool,
    pedestal: f32,
    w: u32,
    h: u32,
) -> Plane {
    let side = side(sharpened);
    let fit = |p: Vec<f32>| {
        crate::export::fit_exact_plane(&p, picture.width, picture.height, w, h).unwrap_or(p)
    };
    let pixels = picture.data.as_chunks::<3>().0;
    let there = fit(pixels
        .par_iter()
        .zip(delta.data.par_iter())
        .map(|(p, &d)| on_pedestal(p, pedestal) * (side * d).exp2())
        .collect());
    let here = fit(pixels
        .par_iter()
        .map(|p| on_pedestal(p, pedestal))
        .collect());
    Plane {
        width: w as usize,
        height: h as usize,
        data: here
            .par_iter()
            .zip(there.par_iter())
            .map(|(&a, &b)| stops_between(a, b, side, pedestal))
            .collect(),
    }
}

/// The way from a picture to the one on the sharpen's other side: back
/// over a picture `sharpened`, on over one that is not.
fn side(sharpened: bool) -> f32 {
    if sharpened { -1.0 } else { 1.0 }
}

/// A pixel's luminance on the sharpen's `pedestal`, which a delta
/// scales.
fn on_pedestal(p: &[f32], pedestal: f32) -> f32 {
    use greycard_core::develop::sharpen::LUMA;
    LUMA[0] * p[0] + LUMA[1] * p[1] + LUMA[2] * p[2] + pedestal
}

/// The delta from luminance `here` to `there`, both on the pedestal
/// and held at it from below, in stops the way [`side`] goes.
fn stops_between(here: f32, there: f32, side: f32, pedestal: f32) -> f32 {
    side * (there.max(pedestal) / here.max(pedestal)).log2()
}

/// `picture` taken to the sharpen's other side by `delta` about
/// `pedestal`, at its size: the picture a mask's Sharpen of one
/// reaches.
pub(crate) fn other_side(
    picture: &WorkingImage,
    delta: &Plane,
    sharpened: bool,
    pedestal: f32,
) -> WorkingImage {
    let side = side(sharpened);
    let mut other = picture.clone();
    other
        .data
        .par_chunks_mut(3)
        .zip(delta.data.par_iter())
        .for_each(|(p, &d)| {
            p.copy_from_slice(&apply_delta([p[0], p[1], p[2]], side * d, pedestal))
        });
    other
}

/// The sharpen's delta between `picture` and `other`, the picture on
/// its other side, both at one size: what each became after a step
/// both took (the export's output sharpen), so a mask's Sharpen of one
/// still reaches the other.
pub(crate) fn delta_between(
    picture: &WorkingImage,
    other: &WorkingImage,
    sharpened: bool,
    pedestal: f32,
) -> Plane {
    let side = side(sharpened);
    Plane {
        width: picture.width,
        height: picture.height,
        data: picture
            .data
            .par_chunks(3)
            .zip(other.data.par_chunks(3))
            .map(|(a, b)| {
                stops_between(
                    on_pedestal(a, pedestal),
                    on_pedestal(b, pedestal),
                    side,
                    pedestal,
                )
            })
            .collect(),
    }
}

/// The haze of a picture and the airlight it was read with: the
/// dehaze's model fitted at a strength of one, on the reduced copy the
/// global's would be fitted on, at `level_scale`.
fn haze_of(image: &WorkingImage, level_scale: f32) -> (Option<Vec<f32>>, [f32; 3]) {
    let reduced = Reduced::new(image);
    match reduced.fit_at_scale(1.0, level_scale) {
        Some(model) => (Some(model.haze(image)), model.airlight()),
        None => (None, [1.0; 3]),
    }
}

/// A summed amount under which the masks' Detail at a pixel is
/// nothing: a thousandth of a slider's travel, below anything a
/// picture shows. A mask's weight where it has all but faded out is
/// read a millionth apart on the GPU and the CPU, and a Dehaze that
/// puts haze in lifts a black pixel by it, where everything else a
/// look does leaves black as it is; the shader holds to the same
/// ([`soft`]).
pub const NEGLIGIBLE: f32 = 1e-3;

/// A summed amount through the threshold: nothing under
/// [`NEGLIGIBLE`], itself from twice that up, and a straight ramp
/// between, so the amount rises from nothing without a step (a step
/// would be a contour along a feather: a Dehaze putting haze in over
/// near black lifts it by a few levels at once) and every amount a
/// slider is set to is put on as it is.
#[inline]
pub fn soft(k: f32) -> f32 {
    let a = k.abs();
    if a < NEGLIGIBLE {
        0.0
    } else if a < 2.0 * NEGLIGIBLE {
        k.signum() * 2.0 * (a - NEGLIGIBLE)
    } else {
        k
    }
}

/// The masks' Detail at a pixel, summed by their weights: Texture's,
/// Clarity's, and Structure's stops a band, Dehaze's amount, and the
/// share of the sharpen's delta, each as the global op takes it (the
/// gain on the band, the strength on the haze), in the planes' order:
/// texture, clarity, dehaze, structure, sharpen. Two masks over one
/// pixel add their stops, and a Dehaze's amount and a Sharpen's share
/// are held to the slider's ends. None when every sum is
/// [`NEGLIGIBLE`].
#[inline]
pub fn amounts(locals: &[(&crate::finish::Baked, f32)]) -> Option<[f32; 5]> {
    let mut k = [0.0f32; 5];
    for (b, w) in locals {
        if b.detail != [0.0; 5] {
            for (k, d) in k.iter_mut().zip(b.detail) {
                *k += w * d;
            }
        }
    }
    let k = k.map(soft);
    (k != [0.0; 5]).then(|| {
        [
            k[0] * TEXTURE_GAIN,
            k[1] * CLARITY_GAIN,
            k[2].clamp(-1.0, 1.0) * dehaze::FULL_STRENGTH,
            k[3] * STRUCTURE_GAIN,
            k[4].clamp(-1.0, 1.0),
        ]
    })
}

/// A pixel with the masks' Detail put on: first the sharpen's delta at
/// the masks' share, the last thing the develop did undone or done
/// again first; then Texture's band as a gain under the fade toward
/// the clip, then Clarity's and Structure's with the fade read again
/// before each, as the global op puts them on, then the haze cleared
/// by the transmission at the strength, bounded as the global's apply
/// bounds it. `k` is what [`amounts`] makes and `bands` the planes at
/// the pixel. The shader's `detail_at` is the same arithmetic.
#[inline]
pub fn apply(px: [f32; 3], bands: [f32; 5], k: [f32; 5], meta: &DetailMeta) -> [f32; 3] {
    let mut px = px;
    let share = if meta.sharpened { k[4] } else { k[4].max(0.0) };
    if share != 0.0 && bands[4] != 0.0 {
        px = apply_delta(px, share * bands[4], meta.pedestal);
    }
    for (gain, band) in [(k[0], bands[0]), (k[1], bands[1]), (k[3], bands[3])] {
        if gain != 0.0 {
            let fade = clip_fade(px[0].max(px[1]).max(px[2]), meta.clip_level);
            let g = (fade * gain * band).exp2();
            px = px.map(|v| v * g);
        }
    }
    if k[2] != 0.0 {
        let a = meta.airlight;
        let u = dehaze::local_clearing(bands[2], k[2], &px, &a);
        px = [0, 1, 2].map(|c| (px[c] - a[c] * u) / (1.0 - u));
    }
    px
}

#[cfg(test)]
mod tests;
