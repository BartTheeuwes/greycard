//! A whole frame through the film: the per-pixel model's stages with
//! upstream's spatial and random passes between them, in upstream's
//! order.
//!
//! 1. Filming: the scene's linear exposure on the film, then the
//!    in-emulsion scatter and the halation on that linear light,
//!    then its log (`FilmingStage.expose`).
//! 2. Developing: the couplers' inhibition, spread by their diffusion,
//!    taken from the log exposure, and the density developed there
//!    (`develop`, `apply_density_correction_dir_couplers`); then the
//!    grain, layer by layer (`apply_grain`).
//! 3. Printing: the enlarger and the paper, per pixel.
//! 4. Scanning: the print's XYZ, the viewing glare added, to the output
//!    space, compressed, the scanner's unsharp mask, and the encoding
//!    (`ScanningStage.scan`).
//!
//! Sizes are microns on the film, from the frame's pixel pitch, except
//! where upstream gives them in pixels (the grain's last blur, the
//! glare's blur, the unsharp mask), which act at the scan's own
//! resolution.
//!
//! A frame can be rendered whole or a rectangle at a time: each stage
//! is computed over its rectangle grown by the reach of every pass
//! after it, every random number is a hash of the seed and the pixel's
//! place in the frame, and every pass's value at a pixel depends on
//! nothing but its sources, so a rectangle is bit for bit that part of
//! the whole frame, for any thread count.
//!
//! Ported from spektrafilm (https://github.com/andreavolpato/spektrafilm),
//! `src/spektrafilm/model/diffusion.py` (`apply_halation_um`,
//! `apply_unsharp_mask`), `model/couplers.py`
//! (`compute_exposure_correction_dir_couplers`, its diffusion),
//! `model/glare.py` (`add_glare`), `runtime/stages/filming.py`,
//! `runtime/stages/scanning.py` (`scan`, `_apply_blur_and_unsharp`),
//! `runtime/services/resize.py` (the pixel pitch), and
//! `runtime/params_schema.py` and `runtime/params_builder.py`
//! (`HalationParams`, `DirCouplersParams`, `ScannerParams`,
//! `_HALATION_PRESETS`), copyright 2026 Andrea Volpato,
//! GPL-3.0-or-later as the project's CITATION.cff states it.

use crate::Error;
use crate::curves;
use crate::grain::{self, GlareParams, GrainParams, Layer, Rng};
use crate::pack::{Antihalation, Pack, Polarity, Profile, Use};
use crate::pixel::{Model, Params, Path, log_exposure};
use crate::spatial::{Blur, Mixture, Plane, Rect, for_rows};

/// The largest linear exposure, either way, a spatial pass holds: far
/// past every curve's end, and summed by a blur still finite in f32.
pub const RAW_LIMIT: f64 = 1e30;

/// The pixel pitch range, µm, the passes take: a 35 mm frame from 360
/// kilopixels down to a few pixels.
pub const PIXEL_UM_RANGE: (f64, f64) = (0.05, 10_000.0);

/// The pixel pitch on the film of a frame `w` by `h` on a format whose
/// long edge is `format_mm`: upstream's `film_format_mm * 1000 /
/// max(h, w)`.
pub fn pixel_um(format_mm: f64, w: usize, h: usize) -> f64 {
    format_mm * 1000.0 / w.max(h).max(1) as f64
}

/// `HalationParams`, each per channel red, green, blue.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Halation {
    pub scatter_amount: f64,
    pub scatter_spatial_scale: f64,
    /// The scatter's Gaussian core, µm.
    pub scatter_core_um: [f64; 3],
    /// The scatter's exponential tail's decay constant, µm.
    pub scatter_tail_um: [f64; 3],
    pub scatter_tail_weight: [f64; 3],
    pub halation_amount: f64,
    pub halation_spatial_scale: f64,
    /// The back-reflection's total share.
    pub strength: [f64; 3],
    /// The first bounce's sigma, µm; the k-th's is √k times it.
    pub first_sigma_um: [f64; 3],
    pub bounces: u32,
    pub bounce_decay: f64,
    /// Divide by one plus the strength, so a flat field keeps its level.
    pub renormalize: bool,
}

impl Halation {
    /// Upstream's defaults with its preset for a stock's base and
    /// antihalation layer (`_HALATION_PRESETS`). A black and white
    /// stock's one emulsion takes the first channel's numbers on all
    /// three ([`Halation::single_emulsion`]).
    pub fn for_film(p: &Profile) -> Self {
        let h = Self::color(p);
        if p.is_bw() { h.single_emulsion() } else { h }
    }

    /// One emulsion widened to three identical channels: the first
    /// channel's strength and scatter on each, so the halo is neutral.
    /// Upstream reaches every per-channel constant of a one-channel
    /// stock through `match_channels`, which takes the first.
    pub fn single_emulsion(self) -> Self {
        Self {
            scatter_core_um: [self.scatter_core_um[0]; 3],
            scatter_tail_um: [self.scatter_tail_um[0]; 3],
            scatter_tail_weight: [self.scatter_tail_weight[0]; 3],
            strength: [self.strength[0]; 3],
            first_sigma_um: [self.first_sigma_um[0]; 3],
            ..self
        }
    }

    /// The halation at `amount` of its strength, 1 as it is, to the
    /// bit: the glow by the amount (upstream's knob to push it past its
    /// physical default), the scatter by it up to 1, where all the light
    /// that scatters does.
    pub fn at(self, amount: f64) -> Self {
        Self {
            scatter_amount: self.scatter_amount * amount.min(1.0),
            halation_amount: self.halation_amount * amount,
            ..self
        }
    }

    fn color(p: &Profile) -> Self {
        let sigma = match p.use_ {
            Use::Still => 65.0,
            Use::Cine => 50.0,
        };
        let strength = match p.antihalation {
            Antihalation::Strong => [0.015, 0.005, 0.0],
            Antihalation::Weak => [0.08, 0.02, 0.0],
            Antihalation::No => [0.30, 0.10, 0.015],
        };
        Self {
            scatter_amount: 1.0,
            scatter_spatial_scale: 1.0,
            scatter_core_um: [2.2, 2.0, 1.6],
            scatter_tail_um: [9.3, 9.7, 9.1],
            scatter_tail_weight: [0.78, 0.65, 0.67],
            halation_amount: 1.0,
            halation_spatial_scale: 1.0,
            strength,
            first_sigma_um: [sigma; 3],
            bounces: 3,
            bounce_decay: 0.5,
            renormalize: true,
        }
    }
}

/// `DirCouplersParams`' diffusion: how far the inhibitors spread.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CouplerDiffusion {
    /// The Gaussian's sigma, µm.
    pub size_um: f64,
    /// The exponential tail's decay constant, µm.
    pub tail_um: f64,
    pub tail_weight: f64,
}

impl Default for CouplerDiffusion {
    fn default() -> Self {
        Self {
            size_um: 20.0,
            tail_um: 200.0,
            tail_weight: 0.06,
        }
    }
}

/// The spatial and random passes' settings. None is a pass off.
#[derive(Debug, Clone, PartialEq)]
pub struct SpatialParams {
    /// The frame's pixel pitch on the film, µm ([`pixel_um`]).
    pub pixel_um: f64,
    /// The edit's seed: the grain and the glare are its.
    pub seed: u64,
    pub halation: Option<Halation>,
    /// The couplers' diffusion (only with the couplers on in [`Params`]).
    pub coupler_diffusion: Option<CouplerDiffusion>,
    pub grain: Option<GrainParams>,
    /// The viewing glare; never on a film scanned without a print, as
    /// upstream.
    pub glare: Option<GlareParams>,
    /// `scanner.unsharp_mask`: its sigma, pixels, and amount.
    pub unsharp: Option<(f64, f64)>,
}

impl SpatialParams {
    /// Upstream's defaults for a stock at a pixel pitch.
    pub fn for_film(p: &Profile, pixel_um: f64, seed: u64) -> Self {
        Self {
            pixel_um,
            seed,
            halation: Some(Halation::for_film(p)),
            coupler_diffusion: Some(CouplerDiffusion::default()),
            grain: Some(GrainParams::default()),
            glare: Some(GlareParams::default()),
            unsharp: Some((0.7, 0.7)),
        }
    }

    /// The passes for a frame reduced by `factor`, `pixel_um` its own
    /// pitch, that is to look as the whole frame's render does once
    /// that is drawn as small. The halation, the couplers' spread, and
    /// the crystals are sized on the film and follow the pitch by
    /// themselves; the three blurs upstream has in pixels (the grain's
    /// last, the glare's, and the unsharp mask's) cover the same film
    /// as the whole frame's do. And the grain is drawn stronger, by what
    /// a view between the two sizes takes off it: that reads the reduced
    /// frame by bilinear taps between its pixels, which smooth a grain
    /// as fine as they are, where the whole frame's is averaged over
    /// many. One gain serves every view a factor stands for: with the
    /// unsharp mask, which strengthens the whole frame's finest grain,
    /// the reduced one's is about a seventh weaker at exactly half, and
    /// about a twentieth at most at the smaller sizes measured.
    pub fn reduced_by(mut self, factor: u32) -> Self {
        let k = f64::from(factor.max(1));
        let stronger = match factor {
            0 | 1 => 1.0,
            2 => 1.14,
            3 => 1.31,
            4 => 1.45,
            5 => 1.55,
            _ => 1.65,
        };
        self.grain = self.grain.map(|g| {
            let blur = g.blur / k;
            GrainParams { blur, ..g }.at(stronger)
        });
        if let Some(g) = &mut self.glare {
            g.blur /= k;
        }
        if let Some((sigma, _)) = &mut self.unsharp {
            *sigma /= k;
        }
        self
    }

    /// Every pass off: the frame is the per-pixel model's.
    pub fn off(pixel_um: f64) -> Self {
        Self {
            pixel_um,
            seed: 0,
            halation: None,
            coupler_diffusion: None,
            grain: None,
            glare: None,
            unsharp: None,
        }
    }
}

/// A scene-linear RGB frame, or a scan: three f32 a pixel, rows first.
#[derive(Debug, Clone, PartialEq)]
pub struct Image {
    pub w: usize,
    pub h: usize,
    pub data: Vec<f32>,
}

impl Image {
    pub fn new(w: usize, h: usize) -> Self {
        Self {
            w,
            h,
            data: vec![0.0; w * h * 3],
        }
    }

    pub fn at(&self, x: usize, y: usize) -> [f32; 3] {
        let i = (y * self.w + x) * 3;
        [self.data[i], self.data[i + 1], self.data[i + 2]]
    }
}

/// The halation resolved for a pitch: per channel, the scatter's
/// mixture and the bounces' mixture.
#[derive(Debug, Clone)]
pub struct HalationPlan {
    /// The scatter's share and, per channel, its mixture.
    pub scatter: Option<(f64, [Mixture; 3])>,
    /// Per channel the bounces' share, their mixture, and whether the
    /// sum is divided by one plus the share.
    pub halo: Option<([f64; 3], [Mixture; 3], bool)>,
}

/// The grain resolved for a pitch and a film.
#[derive(Debug, Clone)]
pub struct GrainPlan {
    /// `[sublayer][dye]`.
    pub layers: [[Layer; 3]; 3],
    /// Each layer's dye clouds' blur, `[sublayer][dye]`.
    pub clouds: [[Blur; 3]; 3],
    /// Per channel, the axis the density is read on (the normalized
    /// curve, negated for a positive) and each sublayer's density.
    pub axis: [Vec<f64>; 3],
    pub sub: [[Vec<f64>; 3]; 3],
    pub positive: bool,
    /// One emulsion widened to three channels, a black and white
    /// stock's: every channel draws the first's random numbers
    /// ([`GrainPlan::stream_channel`]), so its grain is neutral.
    pub mono: bool,
    /// The micro-structure's spread and blur, where it acts.
    pub micro: Option<(f64, Blur)>,
    pub density_min: [f64; 3],
    /// The last blur, in pixels.
    pub last: Blur,
    /// The grained density's share of the film's, the rest the density
    /// before the grain ([`GrainParams::at`]).
    pub share: f32,
    /// The grain's color at a strength of its own, the share here and
    /// the layers' swing then its brightness's.
    pub color: Option<GrainColor>,
}

/// A grain's color at a strength of its own ([`GrainParams::split`]),
/// and what tells it from the brightness: a change `x` of the film's
/// density changes the print's brightness by `weights · x`, and
/// `neutral` times that is the change of the same brightness and no
/// color.
///
/// Both are read from the print at mid grey ([`balance`]), and serve
/// every tone: a film and a paper keep their balance along the greys. On
/// a strong color, where one layer prints on its curve's toe, some of
/// each part is left in the other.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GrainColor {
    pub share: f32,
    pub swing: f64,
    pub weights: [f32; 3],
    pub neutral: [f32; 3],
}

impl GrainPlan {
    /// The channel whose random streams channel `c` draws: its own, or
    /// for one emulsion the first's.
    pub fn stream_channel(&self, c: usize) -> u32 {
        if self.mono { 0 } else { c as u32 }
    }
}

/// A film's spatial passes resolved for its pitch, laid out for a twin
/// elsewhere (the GPU's), as [`Model::baked`] lays out the model: what
/// each pass of [`Film::render_rect`] reads, none for a pass off.
#[derive(Debug, Clone, Copy)]
pub struct Plans<'a> {
    pub seed: u64,
    pub halation: Option<&'a HalationPlan>,
    /// The couplers' diffusion.
    pub couplers: Option<&'a Mixture>,
    pub grain: Option<&'a GrainPlan>,
    /// The glare and its blur.
    pub glare: Option<&'a (GlareParams, Blur)>,
    /// The unsharp mask's blur and amount.
    pub unsharp: Option<&'a (Blur, f32)>,
}

/// A film, printed or scanned, with its spatial passes, for frames of
/// one pixel pitch.
#[derive(Debug, Clone)]
pub struct Film {
    model: Model,
    pub(crate) seed: u64,
    halation: Option<HalationPlan>,
    couplers: Option<Mixture>,
    grain: Option<GrainPlan>,
    glare: Option<(GlareParams, Blur)>,
    unsharp: Option<(Blur, f32)>,
}

fn check(sp: &SpatialParams) -> Result<(), Error> {
    let bad = |w: &str| Err(Error::Params(w.to_string()));
    let (lo, hi) = PIXEL_UM_RANGE;
    if !(sp.pixel_um >= lo && sp.pixel_um <= hi) {
        return Err(Error::Params(format!(
            "pixel_um is not a number from {lo} to {hi}"
        )));
    }
    let fin = |v: &[f64]| v.iter().all(|x| x.is_finite() && *x >= 0.0);
    if let Some(h) = &sp.halation {
        let ok = fin(&[
            h.scatter_amount,
            h.scatter_spatial_scale,
            h.halation_amount,
            h.halation_spatial_scale,
            h.bounce_decay,
        ]) && fin(&h.scatter_core_um)
            && fin(&h.scatter_tail_um)
            && fin(&h.scatter_tail_weight)
            && fin(&h.strength)
            && fin(&h.first_sigma_um)
            && h.bounces <= 16
            // Upstream describes the scatter as the share of the light
            // that scatters, blended with the identity, and its tail
            // weight as a share of an energy-keeping mixture: both are
            // shares, and past one they take light away from somewhere.
            // The halation amount, upstream's knob to push the effect
            // past its physical default, may go past one.
            && h.scatter_amount <= 1.0
            && h.scatter_tail_weight.iter().all(|w| *w <= 1.0);
        if !ok {
            return bad(
                "halation's settings are not numbers of zero or more (bounces up to 16, the scatter and its tail weights up to 1)",
            );
        }
    }
    // The couplers' tail weight is a share of a mixture too.
    if let Some(c) = &sp.coupler_diffusion
        && !(fin(&[c.size_um, c.tail_um, c.tail_weight]) && c.tail_weight <= 1.0)
    {
        return bad(
            "coupler_diffusion's settings are not numbers of zero or more (the tail weight up to 1)",
        );
    }
    if let Some(g) = &sp.grain {
        let ok = g.particle_area_um2 > 0.0
            && fin(&[
                g.particle_area_um2,
                g.blur,
                g.blur_dye_clouds,
                g.micro_structure.0,
                g.micro_structure.1,
            ])
            && g.particle_scale
                .iter()
                .chain(&g.particle_scale_layers)
                .all(|v| v.is_finite() && *v > 0.0)
            && fin(&g.density_min)
            && (0.0..=1.0).contains(&g.share)
            && g.swing.is_finite()
            && g.swing >= 1.0
            && g.color.is_none_or(|c| {
                (0.0..=1.0).contains(&c.share) && c.swing.is_finite() && c.swing >= 1.0
            })
            && g.uniformity.iter().all(|u| (0.0..=1.0).contains(u));
        if !ok {
            return bad("grain's settings are not numbers it takes");
        }
    }
    if let Some(g) = &sp.glare
        && !fin(&[g.percent, g.roughness, g.blur])
    {
        return bad("glare's settings are not numbers of zero or more");
    }
    if let Some((s, a)) = sp.unsharp
        && !(fin(&[s]) && a.is_finite())
    {
        return bad("unsharp is not a sigma and an amount");
    }
    Ok(())
}

impl Film {
    /// `film` printed on `print` (or scanned, `params.scan_film`) from
    /// `pack`, with the spatial passes `spatial` asks for.
    pub fn new(
        pack: &Pack,
        film: &str,
        print: &str,
        params: &Params,
        spatial: &SpatialParams,
    ) -> Result<Self, Error> {
        let model = Model::new(pack, film, print, params)?;
        let profile = pack.profile(film).ok_or_else(|| Error::Stock {
            id: film.to_string(),
            why: "not in the pack".into(),
        })?;
        Self::with_model(model, profile, params, spatial)
    }

    /// The passes around a model already built (from a
    /// [`crate::parts::ModelCache`]), for its film's profile and the
    /// settings it was built with.
    pub fn with_model(
        model: Model,
        film: &Profile,
        params: &Params,
        sp: &SpatialParams,
    ) -> Result<Self, Error> {
        check(sp)?;
        let px = sp.pixel_um;
        let halation = sp.halation.as_ref().map(|h| {
            let s_scale = h.scatter_spatial_scale / px;
            let scatter = (h.scatter_amount > 0.0).then(|| {
                let mix: [Mixture; 3] = std::array::from_fn(|c| {
                    let w = h.scatter_tail_weight[c] as f32;
                    Mixture::blend(
                        1.0 - w,
                        &Mixture::gaussian(h.scatter_core_um[c] * s_scale),
                        w,
                        &Mixture::exponential(h.scatter_tail_um[c] * s_scale),
                    )
                });
                (h.scatter_amount, mix)
            });
            let a: [f64; 3] = h.strength.map(|v| v * h.halation_amount);
            let halo = (h.bounces >= 1 && a.iter().any(|v| *v > 0.0)).then(|| {
                let n = h.bounces;
                let decay: Vec<f64> = (0..n).map(|k| h.bounce_decay.powi(k as i32)).collect();
                let total: f64 = decay.iter().sum();
                let mix: [Mixture; 3] = std::array::from_fn(|c| {
                    let sigma = h.first_sigma_um[c] * h.halation_spatial_scale / px;
                    Mixture {
                        parts: (0..n as usize)
                            .map(|k| {
                                (
                                    (decay[k] / total) as f32,
                                    Blur::new(sigma * ((k + 1) as f64).sqrt()),
                                )
                            })
                            .collect(),
                    }
                });
                (a, mix, h.renormalize)
            });
            HalationPlan { scatter, halo }
        });
        let couplers = match (params.couplers, &sp.coupler_diffusion) {
            (true, Some(c)) if c.size_um > 0.0 => {
                let w = c.tail_weight as f32;
                Some(Mixture::blend(
                    1.0 - w,
                    &Mixture::gaussian(c.size_um / px),
                    w,
                    &Mixture::exponential(c.tail_um / px),
                ))
            }
            _ => None,
        };
        let grain = match &sp.grain {
            None => None,
            Some(g) => {
                let mut plan = grain_plan(film, g, px)?;
                // A print of one color has no color to its grain: the
                // brightness's strength is all of it.
                plan.color = g
                    .color
                    .filter(|_| !plan.mono)
                    .and_then(|c| Some((c, balance(&model, params)?)))
                    .map(|(c, (weights, neutral))| GrainColor {
                        share: c.share as f32,
                        swing: c.swing,
                        weights: weights.map(|v| v as f32),
                        neutral: neutral.map(|v| v as f32),
                    });
                Some(plan)
            }
        };
        let glare = sp
            .glare
            .filter(|g| g.percent > 0.0 && !params.scan_film)
            .map(|g| (g, Blur::new(g.blur)));
        let unsharp = sp
            .unsharp
            .filter(|(s, a)| *s > 0.0 && *a > 0.0)
            .map(|(s, a)| (Blur::new(s), a as f32));
        Ok(Self {
            model,
            seed: sp.seed,
            halation,
            couplers,
            grain,
            glare,
            unsharp,
        })
    }

    pub fn model(&self) -> &Model {
        &self.model
    }

    /// The passes as they are resolved for this film's pitch.
    pub fn plans(&self) -> Plans<'_> {
        Plans {
            seed: self.seed,
            halation: self.halation.as_ref(),
            couplers: self.couplers.as_ref(),
            grain: self.grain.as_ref(),
            glare: self.glare.as_ref(),
            unsharp: self.unsharp.as_ref(),
        }
    }

    /// The reach of each pass, pixels: the halation (scatter and
    /// bounces), the couplers' diffusion, the grain (clouds and last
    /// blur), the glare's blur, and the unsharp mask.
    pub fn reaches(&self) -> [usize; 5] {
        let h = self.halation.as_ref().map_or(0, |h| {
            let s = h
                .scatter
                .as_ref()
                .map_or(0, |(_, m)| m.iter().map(Mixture::reach).max().unwrap_or(0));
            let b = h.halo.as_ref().map_or(0, |(_, m, _)| {
                m.iter().map(Mixture::reach).max().unwrap_or(0)
            });
            s + b
        });
        let c = self.couplers.as_ref().map_or(0, Mixture::reach);
        let g = self.grain.as_ref().map_or(0, |g| {
            let clouds = g
                .clouds
                .iter()
                .flatten()
                .map(Blur::reach)
                .max()
                .unwrap_or(0);
            clouds + g.last.reach()
        });
        let gl = self.glare.as_ref().map_or(0, |(_, b)| b.reach());
        let u = self.unsharp.as_ref().map_or(0, |(b, _)| b.reach());
        [h, c, g, gl, u]
    }

    /// The scatter and halation alone, on the film's linear exposure
    /// (three planes covering `out` grown by the halation's reach), over
    /// `out` of a frame `fw` by `fh`: upstream's `apply_halation_um`.
    pub fn halation(
        &self,
        raw: &[Plane; 3],
        fw: usize,
        fh: usize,
        out: Rect,
        threads: usize,
    ) -> [Plane; 3] {
        match &self.halation {
            Some(h) => halate(h, raw, fw, fh, out, threads),
            None => crop3(raw, out),
        }
    }

    /// Developing the film's log exposure (three planes covering `out`
    /// grown by the couplers' and the grain's reach) into its density,
    /// the couplers' diffusion and the grain included, over `out`:
    /// upstream's `FilmingStage.develop`.
    pub fn develop(
        &self,
        log_e: &[Plane; 3],
        fw: usize,
        fh: usize,
        out: Rect,
        threads: usize,
    ) -> [Plane; 3] {
        self.develop_inner(log_e, fw, fh, out, threads, &mut |_| {})
    }

    fn develop_inner(
        &self,
        log_e: &[Plane; 3],
        fw: usize,
        fh: usize,
        out: Rect,
        threads: usize,
        lap: &mut dyn FnMut(&'static str),
    ) -> [Plane; 3] {
        let m = &self.model;
        let [_, _, rg, _, _] = self.reaches();
        let r2 = out.grow(rg, fw, fh);
        let density = match &self.couplers {
            Some(mix) => {
                let corr = map3(log_e, log_e[0].rect, threads, |l| m.coupler_correction(l));
                let spread: [Plane; 3] =
                    std::array::from_fn(|c| mix.apply(&corr[c], fw, fh, r2, threads));
                lap("couplers");
                map2(log_e, &spread, r2, threads, |l, c| {
                    m.develop_corrected(l, c)
                })
            }
            None => map3(log_e, r2, threads, |l| m.develop(l)),
        };
        lap("develop");
        let density = self.grain(&density, fw, fh, out, threads);
        lap("grain");
        density
    }

    /// The film's grain alone on its density (three planes covering
    /// `out` grown by the grain's reach), over `out`: upstream's
    /// `apply_grain`.
    pub fn grain(
        &self,
        density: &[Plane; 3],
        fw: usize,
        fh: usize,
        out: Rect,
        threads: usize,
    ) -> [Plane; 3] {
        match &self.grain {
            Some(g) => grainy(g, self.seed, density, fw, fh, out, threads),
            None => crop3(density, out),
        }
    }

    /// Printing and scanning the film's density (three planes covering
    /// `out` grown by the unsharp mask's reach) into the output, over
    /// `out`: the enlarger and the paper, the scan's XYZ, the glare, the
    /// output conversion and compression, the unsharp mask, and the
    /// encoding (`PrintingStage` and `ScanningStage`).
    pub fn scan(
        &self,
        density: &[Plane; 3],
        fw: usize,
        fh: usize,
        out: Rect,
        path: Path,
        threads: usize,
    ) -> [Plane; 3] {
        self.scan_inner(density, fw, fh, out, path, threads, &mut |_| {})
    }

    #[allow(clippy::too_many_arguments)]
    fn scan_inner(
        &self,
        density: &[Plane; 3],
        fw: usize,
        fh: usize,
        out: Rect,
        path: Path,
        threads: usize,
        lap: &mut dyn FnMut(&'static str),
    ) -> [Plane; 3] {
        let m = &self.model;
        let [_, _, _, _, ru] = self.reaches();
        let grown = out.grow(ru, fw, fh);
        // The folded scanner ends in the output, compressed and encoded:
        // the glare, which upstream adds to the scan's XYZ, is added
        // there as the viewing white's linear output RGB times its share
        // (after the compression, not before), which keeps it within the
        // fold's own error (see the test); so only an encoded output, or
        // an unsharp mask before an encoding, needs the table path.
        let folded = path == Path::Folded && m.is_folded() && !m.encodes();
        let scan_path = if path == Path::Folded && !folded {
            Path::Table
        } else {
            path
        };
        let printed = m.is_printed();
        let print_density = |d: [f64; 3]| {
            if printed {
                m.develop_print(m.enlarge(d, scan_path))
            } else {
                d
            }
        };
        let glare_field = |at: Rect| {
            self.glare.as_ref().map(|(g, blur)| {
                let wider = at.grow(blur.reach(), fw, fh);
                let key = Rng::key(self.seed, grain::stream::GLARE);
                let field = map1(wider, threads, |x, y| g.sample(&mut Rng::keyed(key, x, y)));
                blur.apply(&field, fw, fh, at, threads)
            })
        };
        let add = |planes: &mut [Plane; 3], field: &Plane, white: [f64; 3]| {
            for (c, plane) in planes.iter_mut().enumerate() {
                for (v, f) in crate::spatial::live(&mut plane.data)
                    .iter_mut()
                    .zip(&field.data)
                {
                    *v += f * white[c] as f32;
                }
            }
        };
        let rgb = if folded {
            let mut rgb = map3(density, grown, threads, |d| {
                m.scan(print_density(d), Path::Folded)
            });
            lap("print and scan");
            if let Some(field) = glare_field(grown) {
                add(&mut rgb, &field, m.xyz_to_output(m.view_xyz()));
            }
            lap("glare");
            rgb
        } else {
            let mut xyz = map3(density, grown, threads, |d| {
                m.scan_xyz(print_density(d), scan_path)
            });
            lap("print and scan");
            if let Some(field) = glare_field(grown) {
                add(&mut xyz, &field, m.view_xyz());
            }
            lap("glare");
            let rgb = map3(&xyz, grown, threads, |v| m.compress(m.xyz_to_output(v)));
            lap("output");
            rgb
        };
        let rgb = match &self.unsharp {
            Some((blur, amount)) => std::array::from_fn(|c| {
                let b = blur.apply(&rgb[c], fw, fh, out, threads);
                let mut o = rgb[c].crop(out);
                for (v, bv) in crate::spatial::live(&mut o.data).iter_mut().zip(&b.data) {
                    *v += amount * (*v - bv);
                }
                o
            }),
            None => crop3(&rgb, out),
        };
        let rgb = if folded {
            rgb
        } else {
            map3(&rgb, out, threads, |v| m.encode(v))
        };
        lap("unsharp and encode");
        rgb
    }

    /// The whole frame's scan.
    pub fn render(&self, img: &Image, path: Path, threads: usize) -> Image {
        self.render_rect(img, Rect::new(0, 0, img.w, img.h), path, threads)
    }

    /// The scan of a rectangle of the frame, the rectangle held to the
    /// frame first (so the result may be smaller than `rect`): bit for
    /// bit that part of [`Film::render`]. A short `img.data` reads as
    /// black.
    pub fn render_rect(&self, img: &Image, rect: Rect, path: Path, threads: usize) -> Image {
        let (out, times) = self.render_rect_timed(img, rect, path, threads);
        log::debug!("film frame {}x{} at {rect:?}: {times:?}", img.w, img.h);
        out
    }

    /// [`Film::render_rect`] that stops once `stop` is raised: each
    /// pass checks it before every row, so the render ends within a
    /// row of each thread's after it goes up; none then, and the
    /// picture it was making is dropped. Bit for bit
    /// [`Film::render_rect`] when it is never raised.
    pub fn render_rect_until(
        &self,
        img: &Image,
        rect: Rect,
        path: Path,
        threads: usize,
        stop: &std::sync::Arc<std::sync::atomic::AtomicBool>,
    ) -> Option<Image> {
        let out = crate::spatial::until(stop, || self.render_rect(img, rect, path, threads));
        (!stop.load(std::sync::atomic::Ordering::SeqCst)).then_some(out)
    }

    /// [`Film::render_rect`] and how long each stage took: exposing,
    /// halation, the couplers, developing, the grain, printing and the
    /// scan's XYZ, the glare, the output conversion, the unsharp mask,
    /// and the encoding.
    pub fn render_rect_timed(
        &self,
        img: &Image,
        rect: Rect,
        path: Path,
        threads: usize,
    ) -> (Image, Vec<(&'static str, std::time::Duration)>) {
        let mut times = Vec::new();
        let mut clock = std::time::Instant::now();
        let mut lap = |name: &'static str| {
            let now = std::time::Instant::now();
            times.push((name, now - clock));
            clock = now;
        };
        let (fw, fh) = (img.w, img.h);
        let r5 = rect.grow(0, fw, fh);
        let [rh, rc, rg, _, ru] = self.reaches();
        let r4 = r5.grow(ru, fw, fh);
        let r1 = r4.grow(rg + rc, fw, fh);
        let r0 = r1.grow(rh, fw, fh);
        let m = &self.model;

        // Filming.
        let raw = map_pixels(r0, threads, |x, y| {
            let i = (y * fw + x) * 3;
            let px = match img.data.get(i..i + 3) {
                Some(p) => [p[0] as f64, p[1] as f64, p[2] as f64],
                None => [0.0; 3],
            };
            m.expose_raw(px).map(|v| hold(v, RAW_LIMIT))
        });
        lap("expose");
        let raw = match &self.halation {
            Some(h) => halate(h, &raw, fw, fh, r1, threads),
            None => crop3(&raw, r1),
        };
        lap("halation");

        // Developing.
        let log_e = map3(&raw, r1, threads, log_exposure);
        let density = self.develop_inner(&log_e, fw, fh, r4, threads, &mut lap);

        // Printing and scanning.
        let rgb = self.scan_inner(&density, fw, fh, r5, path, threads, &mut lap);
        let mut out = Image::new(r5.w, r5.h);
        if crate::spatial::stopped() {
            return (out, times);
        }
        for (i, px) in out.data.chunks_mut(3).enumerate() {
            for c in 0..3 {
                px[c] = rgb[c].data[i];
            }
        }
        (out, times)
    }
}

fn hold(v: f64, limit: f64) -> f64 {
    if v.is_nan() {
        0.0
    } else {
        v.clamp(-limit, limit)
    }
}

fn grain_plan(film: &Profile, g: &GrainParams, px: f64) -> Result<GrainPlan, Error> {
    let Some(sub_curves) = &film.density_curves_layers else {
        return Err(Error::Stock {
            id: film.id.clone(),
            why: "no sublayer curves for the grain".into(),
        });
    };
    let norm = curves::normalized(&film.density_curves);
    let positive = film.polarity == Polarity::Positive;
    let sign = if positive { -1.0 } else { 1.0 };
    let axis: [Vec<f64>; 3] = std::array::from_fn(|c| norm.iter().map(|r| sign * r[c]).collect());
    let sub: [[Vec<f64>; 3]; 3] = std::array::from_fn(|sl| {
        std::array::from_fn(|c| sub_curves.iter().map(|r| r[sl][c]).collect())
    });
    let dmax: [[f64; 3]; 3] = std::array::from_fn(|sl| {
        std::array::from_fn(|c| {
            sub[sl][c]
                .iter()
                .copied()
                .filter(|v| !v.is_nan())
                .fold(f64::NEG_INFINITY, f64::max)
        })
    });
    let fine = dmax.iter().flatten().all(|v| v.is_finite() && *v > 0.0);
    if !fine {
        return Err(Error::Stock {
            id: film.id.clone(),
            why: "a sublayer curve has no positive maximum".into(),
        });
    }
    let mono = film.is_bw();
    let g = &if mono { g.single_emulsion() } else { *g };
    let layers = grain::layers(dmax, g, px);
    let clouds =
        std::array::from_fn(|sl| std::array::from_fn(|c| Blur::new(layers[sl][c].cloud_sigma)));
    let (ms, mb) = grain::micro_structure(g, px);
    Ok(GrainPlan {
        layers,
        clouds,
        axis,
        sub,
        positive,
        mono,
        micro: (ms > 0.0).then(|| (ms, Blur::new(mb))),
        density_min: g.density_min,
        last: Blur::new(g.blur),
        share: g.share as f32,
        color: None,
    })
}

/// The output's luminance [`balance`] reads a print at: where a film's
/// exposure is matched to put mid grey.
const BALANCED_AT: f64 = crate::exposure::GREYCARD_GREY_DISPLAY;

/// How far either side of the scene's mid grey [`balance`] looks for
/// it, in stops.
const BALANCE_STOPS: f64 = 16.0;

/// How the print answers the film's density about a middle grey, for
/// [`GrainColor`]: each layer's weight in the output's luminance, and
/// the density change that moves that luminance by one and leaves the
/// output's color. The weights are scaled to sum to one, so a change
/// alike on the three layers is its own size. None for a print of one
/// color, black and white paper's, which has no such change apart.
fn balance(m: &Model, params: &Params) -> Option<([f64; 3], [f64; 3])> {
    const STEP: f64 = 0.01;
    let luma = params.output.to_xyz()[1];
    let y = |o: [f64; 3]| (0..3).map(|i| luma[i] * o[i]).sum::<f64>();
    let output = |d: [f64; 3]| {
        let d = if m.is_printed() {
            m.develop_print(m.enlarge(d, Path::Exact))
        } else {
            d
        };
        m.xyz_to_output(m.scan_xyz(d, Path::Exact))
    };
    // The grey of the scene that prints to `BALANCED_AT`: the film's
    // exposure moves where a given grey lands, and one that prints near
    // black or white sits where the paper's curves say nothing of the
    // tones that show. A print that reaches it nowhere is read at its
    // end nearest.
    let film = |ev: f64| m.develop(m.expose([crate::pixel::MID_GREY * ev.exp2(); 3]));
    let (mut lo, mut hi) = (-BALANCE_STOPS, BALANCE_STOPS);
    for _ in 0..24 {
        let ev = 0.5 * (lo + hi);
        if y(output(film(ev))) < BALANCED_AT {
            lo = ev;
        } else {
            hi = ev;
        }
    }
    let d = film(0.5 * (lo + hi));
    let slopes: [[f64; 3]; 3] = std::array::from_fn(|k| {
        let moved = |by: f64| {
            let mut d = d;
            d[k] += by;
            output(d)
        };
        let (up, down) = (moved(STEP), moved(-STEP));
        std::array::from_fn(|i| (up[i] - down[i]) / (2.0 * STEP))
    });
    let weights = slopes.map(y);
    let all: f64 = weights.iter().sum();
    // By rows: each output's change with each layer.
    let j: crate::color::M3 = std::array::from_fn(|i| std::array::from_fn(|k| slopes[k][i]));
    let det = (0..3)
        .map(|k| {
            let (a, b) = ((k + 1) % 3, (k + 2) % 3);
            j[0][k] * (j[1][a] * j[2][b] - j[1][b] * j[2][a])
        })
        .sum::<f64>();
    let size: f64 = slopes
        .iter()
        .map(|s| s.iter().map(|v| v * v).sum::<f64>().sqrt())
        .product();
    if det.is_nan() || det.abs() <= 1e-3 * size {
        return None;
    }
    let o = output(d);
    let scale = all / y(o);
    let neutral = crate::color::mulv(&crate::color::inv(&j), o).map(|v| v * scale);
    let weights = weights.map(|v| v / all);
    weights
        .iter()
        .chain(&neutral)
        .all(|v| v.is_finite())
        .then_some((weights, neutral))
}

/// Scatter and halation on the linear exposure, over `out`.
fn halate(
    h: &HalationPlan,
    raw: &[Plane; 3],
    fw: usize,
    fh: usize,
    out: Rect,
    threads: usize,
) -> [Plane; 3] {
    std::array::from_fn(|c| {
        let halo_reach = h.halo.as_ref().map_or(0, |(_, m, _)| m[c].reach());
        let mid = out.grow(halo_reach, fw, fh);
        let e0 = raw[c].crop(mid);
        let e1 = match &h.scatter {
            Some((s, mix)) => {
                let scattered = mix[c].apply(&raw[c], fw, fh, mid, threads);
                let s = *s as f32;
                let mut e = e0;
                for (v, sc) in crate::spatial::live(&mut e.data)
                    .iter_mut()
                    .zip(&scattered.data)
                {
                    *v = (1.0 - s) * *v + s * sc;
                }
                e
            }
            None => e0,
        };
        match &h.halo {
            Some((a, mix, renorm)) if a[c] > 0.0 => {
                let blur = mix[c].apply(&e1, fw, fh, out, threads);
                let a = a[c] as f32;
                let mut e = e1.crop(out);
                for (v, b) in crate::spatial::live(&mut e.data).iter_mut().zip(&blur.data) {
                    *v += a * b;
                    if *renorm {
                        *v /= 1.0 + a;
                    }
                }
                e
            }
            _ => e1.crop(out),
        }
    })
}

/// The grain on the film's density, over `out`.
fn grainy(
    g: &GrainPlan,
    seed: u64,
    density: &[Plane; 3],
    fw: usize,
    fh: usize,
    out: Rect,
    threads: usize,
) -> [Plane; 3] {
    let drawn =
        |c: usize, swing: Option<f64>| draw(g, swing, seed, c, density, fw, fh, out, threads);
    let Some(color) = &g.color else {
        return std::array::from_fn(|c| {
            let mut grained = drawn(c, None);
            if g.share < 1.0 {
                blend(&mut grained, &density[c].crop(out), g.share);
            }
            grained
        });
    };
    // The picture grained at the color's strength, and what the one at
    // the brightness's has over it in brightness, laid on as a neutral.
    let mut over = Plane::zeros(out);
    let mut grained: [Plane; 3] = std::array::from_fn(|c| {
        let before = density[c].crop(out);
        let at = |share: f32, swing: f64, had: Option<&Plane>| {
            if share == 0.0 {
                return before.clone();
            }
            let mut p = had.cloned().unwrap_or_else(|| drawn(c, Some(swing)));
            if share < 1.0 {
                blend(&mut p, &before, share);
            }
            p
        };
        let swing = g.layers[0][c].swing;
        // One draw serves both where they swing alike.
        let one = (swing == color.swing && g.share > 0.0 && color.share > 0.0)
            .then(|| drawn(c, Some(swing)));
        let bright = at(g.share, swing, one.as_ref());
        let colored = at(color.share, color.swing, one.as_ref());
        let w = color.weights[c];
        for ((o, b), k) in crate::spatial::live(&mut over.data)
            .iter_mut()
            .zip(&bright.data)
            .zip(&colored.data)
        {
            *o += w * (b - k);
        }
        colored
    });
    for (p, n) in grained.iter_mut().zip(color.neutral) {
        for (v, o) in crate::spatial::live(&mut p.data).iter_mut().zip(&over.data) {
            *v += n * o;
        }
    }
    grained
}

/// `share` of a grained density, the rest the density `before` it.
fn blend(grained: &mut Plane, before: &Plane, share: f32) {
    for (v, d) in crate::spatial::live(&mut grained.data)
        .iter_mut()
        .zip(&before.data)
    {
        *v = (1.0 - share) * d + share * *v;
    }
}

/// Channel `c`'s density with the grain drawn on it, over `out`, each
/// draw at `swing` or the layers' own.
#[allow(clippy::too_many_arguments)]
fn draw(
    g: &GrainPlan,
    swing: Option<f64>,
    seed: u64,
    c: usize,
    density: &[Plane; 3],
    fw: usize,
    fh: usize,
    out: Rect,
    threads: usize,
) -> Plane {
    let mid = out.grow(g.last.reach(), fw, fh);
    // The three sublayers' grains at once: the density's place on its
    // curve found once for all three.
    let reach = (0..3).map(|sl| g.clouds[sl][c].reach()).max().unwrap_or(0);
    let at = mid.grow(reach, fw, fh);
    let sign = if g.positive { -1.0 } else { 1.0 };
    let sc = g.stream_channel(c);
    let layers: [Layer; 3] = std::array::from_fn(|sl| {
        let l = g.layers[sl][c];
        Layer {
            swing: swing.unwrap_or(l.swing),
            ..l
        }
    });
    let keys: [u32; 3] =
        std::array::from_fn(|sl| Rng::key(seed, grain::stream::GRAIN + 3 * sc + sl as u32));
    let particles = map_pixels(at, threads, |x, y| {
        let place = Place::on(sign * density[c].at(x, y) as f64, &g.axis[c]);
        std::array::from_fn(|sl| {
            let share = place.read(&g.sub[sl][c]);
            layers[sl].sample(share, &mut Rng::keyed(keys[sl], x, y))
        })
    });
    let mut sum = Plane::zeros(mid);
    for (sl, p) in particles.iter().enumerate() {
        let blurred = g.clouds[sl][c].apply(p, fw, fh, mid, threads);
        for (s, v) in crate::spatial::live(&mut sum.data)
            .iter_mut()
            .zip(&blurred.data)
        {
            *s += v;
        }
    }
    if let Some((sigma, blur)) = &g.micro {
        let at = mid.grow(blur.reach(), fw, fh);
        let key = Rng::key(seed, grain::stream::MICRO + sc);
        let field = map1(at, threads, |x, y| {
            Rng::keyed(key, x, y).lognormal(1.0, *sigma)
        });
        let field = blur.apply(&field, fw, fh, mid, threads);
        for (s, f) in crate::spatial::live(&mut sum.data)
            .iter_mut()
            .zip(&field.data)
        {
            *s *= f;
        }
    }
    let dmin = g.density_min[c] as f32;
    for s in crate::spatial::live(&mut sum.data).iter_mut() {
        *s -= dmin;
    }
    g.last.apply(&sum, fw, fh, out, threads)
}

/// Where a value lies on an increasing axis, to read several curves
/// over it: [`curves::interp`]'s answer, its search made once.
enum Place {
    Nan,
    At(usize),
    Between(usize, f64),
}

impl Place {
    fn on(x: f64, xs: &[f64]) -> Self {
        let k = xs.len();
        if x.is_nan() || k == 0 {
            return Self::Nan;
        }
        if x <= xs[0] {
            return Self::At(0);
        }
        if x >= xs[k - 1] {
            return Self::At(k - 1);
        }
        let idx = partition_point(xs, x);
        if idx == 0 || idx >= k {
            return Self::Nan;
        }
        let lo = idx - 1;
        let dx = xs[lo + 1] - xs[lo];
        let inv = if dx != 0.0 { 1.0 / dx } else { 0.0 };
        Self::Between(lo, (x - xs[lo]) * inv)
    }

    fn read(&self, ys: &[f64]) -> f64 {
        match *self {
            Self::Nan => f64::NAN,
            Self::At(i) => ys.get(i).copied().unwrap_or(f64::NAN),
            Self::Between(lo, t) => match (ys.get(lo), ys.get(lo + 1)) {
                (Some(a), Some(b)) => a + t * (b - a),
                _ => f64::NAN,
            },
        }
    }
}

/// The first index of `xs` whose point is over `x`, by the binary
/// search the standard library's `partition_point` makes today, spelled
/// out: a real stock's density axis is not quite in order (a few
/// wiggles of a ten-thousandth along its toe), where any search's
/// answer is its own, and the GPU's twin must make this one.
pub fn partition_point(xs: &[f64], x: f64) -> usize {
    let mut size = xs.len();
    if size == 0 {
        return 0;
    }
    let mut base = 0;
    while size > 1 {
        let half = size / 2;
        let mid = base + half;
        if xs[mid] <= x {
            base = mid;
        }
        size -= half;
    }
    base + usize::from(xs[base] <= x)
}

fn crop3(p: &[Plane; 3], r: Rect) -> [Plane; 3] {
    std::array::from_fn(|c| p[c].crop(r))
}

/// One plane over `rect`, `f(x, y)` a pixel.
fn map1(rect: Rect, threads: usize, f: impl Fn(usize, usize) -> f64 + Sync) -> Plane {
    let mut p = Plane::zeros(rect);
    for_rows(&mut p, threads, |y, row| {
        for (i, v) in row.iter_mut().enumerate() {
            *v = f(rect.x + i, y) as f32;
        }
    });
    p
}

/// Three planes over `rect`, `f(x, y)` a pixel, rows across threads.
fn map_pixels(
    rect: Rect,
    threads: usize,
    f: impl Fn(usize, usize) -> [f64; 3] + Sync,
) -> [Plane; 3] {
    let mut inter = Plane::zeros(Rect::new(0, rect.y, rect.w * 3, rect.h));
    for_rows(&mut inter, threads, |y, row| {
        for (i, px) in row.chunks_mut(3).enumerate() {
            let v = f(rect.x + i, y);
            for c in 0..3 {
                px[c] = v[c] as f32;
            }
        }
    });
    // Stopped: the planes are not to be used, and not worth the copy.
    if crate::spatial::stopped() {
        return std::array::from_fn(|_| Plane::zeros(rect));
    }
    std::array::from_fn(|c| Plane {
        rect,
        data: inter.data.iter().skip(c).step_by(3).copied().collect(),
    })
}

fn get3(p: &[Plane; 3], x: usize, y: usize) -> [f64; 3] {
    std::array::from_fn(|c| p[c].at(x, y) as f64)
}

fn map3(
    p: &[Plane; 3],
    rect: Rect,
    threads: usize,
    f: impl Fn([f64; 3]) -> [f64; 3] + Sync,
) -> [Plane; 3] {
    map_pixels(rect, threads, |x, y| f(get3(p, x, y)))
}

fn map2(
    a: &[Plane; 3],
    b: &[Plane; 3],
    rect: Rect,
    threads: usize,
    f: impl Fn([f64; 3], [f64; 3]) -> [f64; 3] + Sync,
) -> [Plane; 3] {
    map_pixels(rect, threads, |x, y| f(get3(a, x, y), get3(b, x, y)))
}

#[cfg(test)]
mod tests;
