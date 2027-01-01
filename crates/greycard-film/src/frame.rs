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
mod tests {
    use super::*;
    use crate::pixel::tests::synthetic_pack;

    /// The synthetic pack with sublayer curves: each dye's normalized
    /// curve split 0.5, 0.3, and 0.2 among its sublayers.
    fn pack() -> Pack {
        let mut pack = synthetic_pack();
        let film = pack.profiles.get_mut("test_film").unwrap();
        let norm = curves::normalized(&film.density_curves);
        film.density_curves_layers = Some(
            norm.iter()
                .map(|r| [0.5, 0.3, 0.2].map(|f| r.map(|v| v * f)))
                .collect(),
        );
        pack
    }

    fn film(sp: &SpatialParams) -> Film {
        Film::new(&pack(), "test_film", "test_paper", &Params::new(), sp).unwrap()
    }

    fn defaults(pixel_um: f64) -> SpatialParams {
        let pack = pack();
        SpatialParams::for_film(&pack.profiles["test_film"], pixel_um, 42)
    }

    /// A frame with a gradient, a dark corner, and a bright lamp.
    fn scene(w: usize, h: usize) -> Image {
        let mut img = Image::new(w, h);
        for y in 0..h {
            for x in 0..w {
                let i = (y * w + x) * 3;
                let g = 0.01 + 0.4 * x as f32 / w as f32;
                img.data[i] = g;
                img.data[i + 1] = g * (0.5 + y as f32 / h as f32);
                img.data[i + 2] = 0.2;
                if (x as i64 - w as i64 / 2).abs() < 3 && (y as i64 - h as i64 / 3).abs() < 3 {
                    img.data[i..i + 3].copy_from_slice(&[40.0, 30.0, 20.0]);
                }
            }
        }
        img
    }

    /// A black and white film's frame, every pass on, is grey: its
    /// halation, its couplers' spread, and its grain the same on each
    /// channel to the bit, and its scan alike to the output matrix's
    /// rounding. With the color passes' numbers (each channel its own
    /// strength, scatter, coupler column, and random numbers) the
    /// channels part: the neutral dyes still print them grey, at their
    /// mean, which is not the one emulsion's density.
    #[test]
    fn a_black_and_white_frame_is_grey_through_every_pass() {
        let pack = crate::testing::synthetic_pack_bw();
        let p = &pack.profiles["test_bw"];
        let sp = SpatialParams::for_film(p, 30.0, 42);
        let h = sp.halation.unwrap();
        assert!(h.strength[0] > 0.0 && h.strength == [h.strength[0]; 3]);
        let f = Film::new(&pack, "test_bw", "test_bw_print", &Params::new(), &sp).unwrap();
        assert!(f.plans().grain.unwrap().mono);
        let (w, h) = (61, 45);
        let img = scene(w, h);
        for path in [Path::Table, Path::Folded] {
            let out = f.render(&img, path, 3);
            let worst = out
                .data
                .chunks(3)
                .map(|v| crate::pixel::tests::spread([v[0], v[1], v[2]].map(f64::from)))
                .fold(0.0, f64::max);
            assert!(worst < 1e-5, "{path:?}: {worst}");
        }
        // Pass by pass, on planes alike, to the bit.
        let rect = Rect::new(0, 0, w, h);
        let ramp = |scale: f32| {
            let mut p = Plane::zeros(rect);
            for (i, v) in p.data.iter_mut().enumerate() {
                *v = scale * (0.05 + (i % w) as f32 / w as f32);
            }
            [p.clone(), p.clone(), p]
        };
        let halo = f.halation(&ramp(1.0), w, h, rect, 2);
        assert!(halo[0].data == halo[1].data && halo[1].data == halo[2].data);
        let grain = f.grain(&ramp(2.0), w, h, rect, 2);
        assert!(grain[0].data == grain[1].data && grain[1].data == grain[2].data);
        assert!(grain[0].data != ramp(2.0)[0].data);

        let mut color = p.clone();
        color.channels = crate::pack::Channels::Color;
        let sp = SpatialParams::for_film(&color, 30.0, 42);
        let mut pack = pack.clone();
        pack.profiles.insert(color.id.clone(), color);
        let f = Film::new(&pack, "test_bw", "test_bw_print", &Params::new(), &sp).unwrap();
        let grain = f.grain(&ramp(2.0), w, h, rect, 2);
        assert!(grain[0].data != grain[1].data);
        let halo = f.halation(&ramp(1.0), w, h, rect, 2);
        assert!(halo[0].data != halo[2].data);
        // The full coupler matrix alone, spread: the channels alike
        // on the flat, apart at an edge, where each channel's
        // inhibition is its column's.
        let edges = |pack: &Pack| {
            let couplers_only = SpatialParams {
                coupler_diffusion: Some(CouplerDiffusion::default()),
                ..SpatialParams::off(3.0)
            };
            let f = Film::new(
                pack,
                "test_bw",
                "test_bw_print",
                &Params::new(),
                &couplers_only,
            )
            .unwrap();
            let mut bars = Plane::zeros(rect);
            for (i, v) in bars.data.iter_mut().enumerate() {
                *v = if (i % w) / 8 % 2 == 0 { -1.5 } else { 0.5 };
            }
            f.develop(&[bars.clone(), bars.clone(), bars], w, h, rect, 2)
        };
        let d = edges(&pack);
        let apart = d[0]
            .data
            .iter()
            .zip(&d[2].data)
            .map(|(a, b)| (a - b).abs())
            .fold(0.0, f32::max);
        assert!(apart > 1e-3, "{apart}");
        let d = edges(&crate::testing::synthetic_pack_bw());
        assert!(d[0].data == d[1].data && d[1].data == d[2].data);
    }

    #[test]
    fn with_every_pass_off_the_frame_is_the_pixel_model() {
        let f = film(&SpatialParams::off(6.0));
        let img = scene(23, 17);
        let out = f.render(&img, Path::Table, 3);
        for y in 0..17 {
            for x in 0..23 {
                let p = img.at(x, y).map(f64::from);
                let want = f.model().render(p, Path::Table);
                let got = out.at(x, y);
                for c in 0..3 {
                    // f32 between the stages.
                    assert!(
                        (got[c] as f64 - want[c]).abs() < 2e-5,
                        "{x} {y}: {got:?} {want:?}"
                    );
                }
            }
        }
    }

    /// A render never stopped is the render to the bit; one whose flag
    /// goes up part way ends there, with nothing, every pass after the
    /// raise skipping its rows; and the flag is the render's alone.
    #[test]
    fn a_render_stops_when_its_flag_goes_up() {
        use std::sync::Arc;
        use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
        let f = film(&defaults(30.0));
        let img = scene(61, 45);
        let rect = Rect::new(0, 0, 61, 45);
        let whole = f.render_rect(&img, rect, Path::Table, 3);
        let down = Arc::new(AtomicBool::new(false));
        let out = f.render_rect_until(&img, rect, Path::Table, 3, &down);
        assert_eq!(out.as_ref(), Some(&whole));
        // Raised before it starts: nothing, and no row is run.
        let up = Arc::new(AtomicBool::new(true));
        assert!(
            f.render_rect_until(&img, rect, Path::Table, 3, &up)
                .is_none()
        );
        let rows = AtomicUsize::new(0);
        let mut p = Plane::zeros(Rect::new(0, 0, 4, 64));
        crate::spatial::until(&up, || {
            crate::spatial::for_rows(&mut p, 4, |_, _| {
                rows.fetch_add(1, Ordering::Relaxed);
            })
        });
        assert_eq!(rows.load(Ordering::Relaxed), 0);
        // Raised by a row part way: the rest of the pass is skipped,
        // and so is every pass after it on the thread.
        let flag = Arc::new(AtomicBool::new(false));
        let mut p = Plane::zeros(Rect::new(0, 0, 4, 64));
        crate::spatial::until(&flag, || {
            crate::spatial::for_rows(&mut p, 1, |y, _| {
                rows.fetch_add(1, Ordering::Relaxed);
                if y == 9 {
                    flag.store(true, Ordering::Relaxed);
                }
            });
            crate::spatial::for_rows(&mut p, 2, |_, _| {
                rows.fetch_add(1, Ordering::Relaxed);
            });
        });
        assert_eq!(rows.load(Ordering::Relaxed), 10);
        // Outside it, the thread's passes run whole again.
        assert_eq!(f.render_rect(&img, rect, Path::Table, 3), whole);
    }

    #[test]
    fn tiles_and_threads_give_the_whole_frame_bit_for_bit() {
        for (amount, color) in [(1.0, 1.0), (0.5, 0.5), (2.0, 2.0), (1.0, 0.25), (0.5, 2.0)] {
            tiles_and_threads_at(amount, color);
        }
    }

    fn tiles_and_threads_at(amount: f64, color: f64) {
        let sp = defaults(30.0);
        let f = film(&SpatialParams {
            halation: sp.halation.map(|h| h.at(amount)),
            grain: sp.grain.map(|g| g.split(amount, color)),
            ..sp
        });
        let (w, h) = (61, 45);
        let img = scene(w, h);
        let whole = f.render(&img, Path::Table, 4);
        assert!(whole.data.iter().all(|v| v.is_finite()));
        assert_eq!(f.render(&img, Path::Table, 1), whole);
        for (tw, th, threads) in [(16, 16, 1), (25, 9, 3), (61, 1, 2), (7, 45, 5)] {
            let mut y = 0;
            while y < h {
                let mut x = 0;
                while x < w {
                    let r = Rect::new(x, y, tw.min(w - x), th.min(h - y));
                    let tile = f.render_rect(&img, r, Path::Table, threads);
                    for ty in 0..r.h {
                        for tx in 0..r.w {
                            assert_eq!(
                                tile.at(tx, ty),
                                whole.at(r.x + tx, r.y + ty),
                                "{r:?} at {tx} {ty}"
                            );
                        }
                    }
                    x += tw;
                }
                y += th;
            }
        }
    }

    #[test]
    fn the_seed_moves_the_grain_and_only_the_grain() {
        let img = scene(20, 20);
        let a = film(&defaults(6.0)).render(&img, Path::Table, 2);
        let b = film(&SpatialParams {
            seed: 43,
            ..defaults(6.0)
        })
        .render(&img, Path::Table, 2);
        assert_ne!(a, b);
        let mut quiet = defaults(6.0);
        quiet.grain = None;
        quiet.glare = None;
        let c = film(&quiet).render(&img, Path::Table, 2);
        let d = film(&SpatialParams { seed: 43, ..quiet }).render(&img, Path::Table, 2);
        assert_eq!(c, d);
    }

    #[test]
    fn an_impulse_keeps_its_energy_and_glows_as_the_bounces_say() {
        let px = 5.0;
        let mut sp = SpatialParams::off(px);
        let mut h = Halation::for_film(&pack().profiles["test_film"]);
        h.strength = [0.3, 0.1, 0.0];
        sp.halation = Some(h);
        let f = film(&sp);
        let plan = f.halation.as_ref().unwrap();
        let n = 201;
        let frame = Rect::new(0, 0, n, n);
        let mut raw: [Plane; 3] = std::array::from_fn(|_| Plane::zeros(frame));
        for p in raw.iter_mut() {
            p.data[100 * n + 100] = 1.0;
        }
        let out = halate(plan, &raw, n, n, frame, 3);
        for (c, plane) in out.iter().enumerate() {
            let total: f64 = plane.data.iter().map(|v| *v as f64).sum();
            assert!((total - 1.0).abs() < 2e-3, "channel {c}: {total}");
        }
        // Far from the scatter's reach, the red glow is the bounces':
        // a / (1 + a) times sum w_k K_k(r) K_k(0), K_k upstream's
        // recursive blur along one axis at sigma sqrt k (separable).
        let a = 0.3;
        let sigma = h.first_sigma_um[0] / px;
        let w = [4.0 / 7.0, 2.0 / 7.0, 1.0 / 7.0];
        for r in [20usize, 30, 40] {
            let want: f64 = (0..3)
                .map(|k| {
                    let kern = crate::spatial::kernel_recursive(sigma * ((k + 1) as f64).sqrt());
                    let c = kern.len() / 2;
                    let at = |d: usize| kern.get(c + d).map_or(0.0, |v| *v as f64);
                    w[k] * at(r) * at(0)
                })
                .sum::<f64>()
                * a
                / (1.0 + a);
            let got = out[0].data[100 * n + 100 + r] as f64;
            assert!((got / want - 1.0).abs() < 0.08, "r {r}: {got} vs {want}");
        }
        // Blue has no halation, only the scatter: nothing out there.
        assert!(out[2].data[100 * n + 140] < 1e-7);
    }

    #[test]
    fn halation_is_the_same_on_the_film_at_half_resolution() {
        let mut sp = SpatialParams::off(4.0);
        let mut h = Halation::for_film(&pack().profiles["test_film"]);
        h.strength = [0.3, 0.1, 0.02];
        sp.halation = Some(h);
        let full = film(&sp);
        let half = film(&SpatialParams {
            pixel_um: 8.0,
            ..sp
        });
        let n = 160;
        let frame = Rect::new(0, 0, n, n);
        let mut raw: [Plane; 3] = std::array::from_fn(|_| Plane::zeros(frame));
        for p in raw.iter_mut() {
            for y in 60..68 {
                for x in 70..78 {
                    p.data[y * n + x] = 100.0;
                }
            }
            for y in 0..n {
                for x in 120..n {
                    p.data[y * n + x] = 1.0;
                }
            }
        }
        let m = n / 2;
        let down = |p: &Plane| {
            let mut d = Plane::zeros(Rect::new(0, 0, m, m));
            for y in 0..m {
                for x in 0..m {
                    let s: f32 = [(0, 0), (1, 0), (0, 1), (1, 1)]
                        .iter()
                        .map(|(i, j)| p.data[(2 * y + j) * n + 2 * x + i])
                        .sum();
                    d.data[y * m + x] = s / 4.0;
                }
            }
            d
        };
        let a = halate(full.halation.as_ref().unwrap(), &raw, n, n, frame, 4);
        let small: [Plane; 3] = std::array::from_fn(|c| down(&raw[c]));
        let b = halate(
            half.halation.as_ref().unwrap(),
            &small,
            m,
            m,
            Rect::new(0, 0, m, m),
            4,
        );
        for c in 0..3 {
            let a = down(&a[c]);
            // Past the scatter's reach (ten half-resolution pixels from
            // the lamp and the edge) the glow is the bounces', and agrees
            // to half a percent of the glow beside the lamp (5.4e-3
            // measured). Within it, relative to the glow there or a
            // hundredth of the peak, past the ring of pixels touching the
            // sources, up to 45% (measured, blue): upstream's blur changes
            // shape at 3 pixels (a truncated Gaussian under, its
            // recursion's heavy tail over), and the scatter's tail has
            // Gaussians of 3 to 4 pixels at the fine pitch that are under
            // 2 at the coarse one, so near a source upstream's own
            // halation is not scale-free; ours follows it.
            let peak = b[c].data[32 * m + 41];
            let (mut far, mut near) = (0.0f32, 0.0f32);
            for y in 0..m {
                for x in 0..m {
                    let (ga, gb) = (a.data[y * m + x], b[c].data[y * m + x]);
                    // The lamp is 30..34 by 35..39, the edge at 60; their
                    // pixels and the ring beside them are left out.
                    let (x, y) = (x as i64, y as i64);
                    let dl = (30 - y).max(y - 33).max(35 - x).max(x - 38);
                    let de = (60 - x).max(x - 59);
                    if dl <= 1 || de <= 1 {
                        continue;
                    }
                    if dl > 10 && de > 10 {
                        far = far.max((ga - gb).abs());
                    } else {
                        near = near.max((ga - gb).abs() / gb.abs().max(0.01 * peak));
                    }
                }
            }
            eprintln!("channel {c}: far {far:.2e} of a peak {peak:.3}, near {near:.3}");
            assert!(far < 7e-3 * peak, "channel {c}: {far} against {peak}");
            assert!(near < 0.5, "channel {c}: near the sources {near}");
        }
    }

    fn flat(rect: Rect, d: [f32; 3]) -> [Plane; 3] {
        std::array::from_fn(|c| Plane {
            rect,
            data: vec![d[c]; rect.len()],
        })
    }

    fn stats(v: &[f32]) -> (f64, f64) {
        let n = v.len() as f64;
        let m = v.iter().map(|x| *x as f64).sum::<f64>() / n;
        (
            m,
            v.iter().map(|x| (*x as f64 - m).powi(2)).sum::<f64>() / (n - 1.0),
        )
    }

    #[test]
    fn the_grain_keeps_the_density_and_meets_its_variance_law() {
        let pack = pack();
        let p = &pack.profiles["test_film"];
        let g = GrainParams {
            blur: 0.0,
            blur_dye_clouds: 0.0,
            ..GrainParams::default()
        };
        let plan = grain_plan(p, &g, 6.0).unwrap();
        let (w, h) = (300, 200);
        let rect = Rect::new(0, 0, w, h);
        for d in [0.2f32, 0.8, 1.6] {
            let out = grainy(&plan, 7, &flat(rect, [d; 3]), w, h, rect, 4);
            for c in 0..3 {
                let (m, var) = stats(&out[c].data);
                let share = |sl: usize| curves::interp(d as f64, &plan.axis[c], &plan.sub[sl][c]);
                let want_m: f64 = (0..3)
                    .map(|sl| plan.layers[sl][c].mean(share(sl)))
                    .sum::<f64>()
                    - g.density_min[c];
                let want_v: f64 = (0..3)
                    .map(|sl| plan.layers[sl][c].variance(share(sl)))
                    .sum();
                assert!(
                    (m - want_m).abs() < 0.01 * want_m,
                    "{d} {c}: mean {m} vs {want_m}"
                );
                assert!((m - d as f64).abs() < 0.02 * d as f64, "{d} {c}: mean {m}");
                assert!(
                    (var / want_v - 1.0).abs() < 0.04,
                    "{d} {c}: var {var} vs {want_v}"
                );
            }
        }
    }

    /// The amounts at 1 are the film's own to the bit, the halation's
    /// and the grain's, whatever their settings; and a grain blended to
    /// nothing is the density it was laid on, to the bit, so the pass
    /// left out at 0 is where the blend ends.
    #[test]
    fn an_amount_of_one_is_the_films_own_to_the_bit() {
        let pack = pack();
        let p = &pack.profiles["test_film"];
        let h = Halation::for_film(p);
        assert_eq!(h.at(1.0), h);
        assert_eq!(GrainParams::default().at(1.0), GrainParams::default());
        let sp = defaults(30.0);
        let img = scene(61, 45);
        let own = film(&sp).render(&img, Path::Folded, 3);
        let at = |hal: f64, gr: f64| {
            film(&SpatialParams {
                halation: sp.halation.map(|h| h.at(hal)),
                grain: sp.grain.map(|g| g.at(gr)),
                ..sp.clone()
            })
            .render(&img, Path::Folded, 3)
        };
        assert_eq!(at(1.0, 1.0), own);
        let without = |halation: bool| {
            film(&SpatialParams {
                halation: sp.halation.filter(|_| halation),
                grain: None,
                ..sp.clone()
            })
            .render(&img, Path::Folded, 3)
        };
        assert_eq!(at(1.0, 0.0), without(true));
        assert_eq!(at(0.0, 0.0), without(false));
        assert_ne!(at(0.5, 1.0), own);
        assert_ne!(at(1.0, 2.0), own);
    }

    /// The glow in proportion to the halation's amount, before and past
    /// the film's own; the scatter in proportion up to it, and no more
    /// past it; a flat field held at every amount.
    #[test]
    fn the_halation_follows_its_amount() {
        let base = Halation {
            strength: [0.3, 0.1, 0.0],
            ..Halation::for_film(&pack().profiles["test_film"])
        };
        let n = 201;
        let frame = Rect::new(0, 0, n, n);
        let mut raw: [Plane; 3] = std::array::from_fn(|_| Plane::zeros(frame));
        for p in raw.iter_mut() {
            p.data[100 * n + 100] = 1.0;
        }
        let on = |amount: f64, raw: &[Plane; 3]| {
            let f = film(&SpatialParams {
                halation: Some(base.at(amount)),
                ..SpatialParams::off(5.0)
            });
            f.halation(raw, n, n, frame, 3)
        };
        let own = on(1.0, &raw);
        for amount in [0.25, 0.5, 1.5, 2.0] {
            let out = on(amount, &raw);
            // Red's glow far from the scatter: `a / (1 + a)`.
            let a = 0.3;
            let want = amount * (1.0 + a) / (1.0 + amount * a);
            let at = 100 * n + 130;
            let got = f64::from(out[0].data[at] / own[0].data[at]);
            assert!((got / want - 1.0).abs() < 0.02, "{amount}: {got} {want}");
            // Blue has only the scatter: the light gone from the lamp.
            let lost = |p: &Plane| 1.0 - f64::from(p.data[100 * n + 100]);
            let got = lost(&out[2]) / lost(&own[2]);
            assert!((got - amount.min(1.0)).abs() < 1e-3, "{amount}: {got}");
            let level = on(amount, &flat(frame, [0.5; 3]));
            for v in level.iter().flat_map(|p| &p.data) {
                assert!((v - 0.5).abs() < 1e-4, "{amount}: {v}");
            }
        }
    }

    /// The grain's amount is its RMS against the film's own, at the
    /// pitches of 12, 24, and 60 MP frames, and the mean density holds.
    #[test]
    fn the_grain_follows_its_amount() {
        for pixel_um in [8.2, 5.8, 3.7] {
            let own = flat_grain(&GrainParams::default(), pixel_um, 512);
            for amount in [0.01, 0.25, 0.5, 1.5, 2.0] {
                let out = flat_grain(&GrainParams::default().at(amount), pixel_um, 512);
                for c in 0..3 {
                    let (m, var) = stats(&out[c].data);
                    let (m1, var1) = stats(&own[c].data);
                    let rms = (var / var1).sqrt();
                    println!("{pixel_um} at {amount}, {c}: {rms:.3} mean {:.4}", m / m1);
                    assert!(
                        (rms / amount - 1.0).abs() < 0.01,
                        "{pixel_um} {amount} {c}: {rms}"
                    );
                    assert!(
                        (m / m1 - 1.0).abs() < 0.005,
                        "{pixel_um} {amount} {c}: {m} {m1}"
                    );
                }
            }
        }
    }

    /// The grain's pattern stays where it is at every amount, only its
    /// strength moving, so a slider dragged does not make it crawl: its
    /// correlation with the film's own.
    #[test]
    fn the_grains_pattern_stays_put() {
        for pixel_um in [8.2, 5.8, 3.7] {
            let own = flat_grain(&GrainParams::default(), pixel_um, 256);
            for amount in [0.5, 1.01, 1.05, 1.5, 2.0] {
                let out = flat_grain(&GrainParams::default().at(amount), pixel_um, 256);
                for c in 0..3 {
                    let ((ma, va), (mb, vb)) = (stats(&own[c].data), stats(&out[c].data));
                    let n = own[c].data.len() as f64;
                    let both = own[c].data.iter().zip(&out[c].data);
                    let cov: f64 = both
                        .map(|(a, b)| (f64::from(*a) - ma) * (f64::from(*b) - mb))
                        .sum::<f64>()
                        / (n - 1.0);
                    let r = cov / (va * vb).sqrt();
                    println!("{pixel_um} at {amount}, {c}: correlation {r:.5}");
                    assert!(r > 0.999, "{pixel_um} {amount} {c}: {r}");
                }
            }
        }
    }

    /// The brightness and the color of the grain, each at an amount of
    /// its own, on each side of the film's: the brightness of the
    /// density grained at the one and the color of the density grained
    /// at the other, weighed as the plan says. So neither moves the
    /// other's part; alike, they are the one amount to the bit; and the
    /// streams are the ones drawn without.
    #[test]
    fn the_grain_splits_into_its_brightness_and_its_color() {
        let own = GrainParams::default();
        assert_eq!(own.split(0.5, 0.5), own.at(0.5));
        assert_eq!(own.split(1.0, 1.0), own);
        // The strengths of a frame drawn stronger first carry through.
        assert_eq!(own.at(1.5).split(0.5, 0.5), own.at(1.5).at(0.5));
        assert_eq!(own.split(0.5, 2.0).at(1.5).color.unwrap().swing, 3.0);
        assert_eq!(own.split(0.5, 2.0).at(1.5).share, 0.5);
        assert_eq!(own.split(0.5, 2.0).at(1.5).swing, 1.5);
        let (w, h) = (96, 64);
        let r = Rect::new(0, 0, w, h);
        let mut d = flat(r, [0.5, 0.9, 1.2]);
        for (i, v) in d[1].data.iter_mut().enumerate() {
            *v += 0.3 * ((i % w) as f32 / 9.0).sin();
        }
        for pixel_um in [5.8, 0.4] {
            let on = |g: GrainParams| {
                film(&SpatialParams {
                    grain: Some(g),
                    seed: 3,
                    ..SpatialParams::off(pixel_um)
                })
            };
            for (brightness, color) in [
                (1.0, 0.0),
                (0.0, 1.0),
                (0.5, 0.25),
                (1.0, 2.0),
                (2.0, 1.0),
                (1.5, 0.0),
                (0.0, 1.5),
                (1.5, 2.0),
            ] {
                let f = on(own.split(brightness, color));
                let k = f.plans().grain.unwrap().color.unwrap();
                let got = f.grain(&d, w, h, r, 3);
                let bright = on(own.at(brightness)).grain(&d, w, h, r, 3);
                let colored = on(own.at(color)).grain(&d, w, h, r, 3);
                let part = |p: &[Plane; 3], i: usize| -> f64 {
                    (0..3).map(|c| f64::from(k.weights[c] * p[c].data[i])).sum()
                };
                for i in 0..w * h {
                    let (y, yc) = (part(&bright, i), part(&colored, i));
                    for c in 0..3 {
                        let n = f64::from(k.neutral[c]);
                        let want = f64::from(colored[c].data[i]) + n * (y - yc);
                        let v = f64::from(got[c].data[i]);
                        assert!(
                            (v - want).abs() < 2e-5,
                            "{pixel_um} {brightness} {color}: {v} {want}"
                        );
                    }
                    let v = part(&got, i);
                    assert!((v - y).abs() < 2e-5, "{brightness} {color}: {v} {y}");
                }
            }
        }
    }

    /// Printed, the split is what it is called: with no color the grain
    /// of a grey is grey and as strong in brightness as before, and with
    /// no brightness it is all color. A slide scanned likewise. So at
    /// the greys about the print's middle, wherever the film's exposure
    /// puts them: three stops either way, the print's light or the
    /// slide's own.
    #[test]
    fn the_printed_grain_is_brightness_and_color_apart() {
        let pack = crate::testing::synthetic_pack_for_frames();
        let luma = Params::new().output.to_xyz()[1];
        for (stock, scan_film, exposure) in [("test_film", false), ("test_slide", true)]
            .into_iter()
            .flat_map(|(s, scan)| [-3.0, 0.0, 3.0].map(|e| (s, scan, e)))
        {
            let mut p = Params {
                scan_film,
                ..Params::new()
            };
            if scan_film {
                p.exposure_ev += exposure;
            } else {
                p.print_exposure *= f64::exp2(-exposure);
            }
            // The scene's grey that prints nearest the middle, in stops.
            let m = Model::new(&pack, stock, "test_paper", &p).unwrap();
            let middle = (-240..=240)
                .map(|i| f64::from(i) / 20.0)
                .min_by(|a, b| {
                    let off = |stops: f64| {
                        let o = m.render([0.18 * stops.exp2(); 3], Path::Table);
                        let y: f64 = (0..3).map(|i| luma[i] * o[i]).sum();
                        (y - BALANCED_AT).abs()
                    };
                    off(*a).total_cmp(&off(*b))
                })
                .unwrap() as f32;
            // The relative rms of the luma, and of the channels' about it.
            let noise = |g: GrainParams, stops: f32| {
                let sp = SpatialParams {
                    grain: Some(g),
                    seed: 3,
                    ..SpatialParams::off(5.8)
                };
                let f = Film::new(&pack, stock, "test_paper", &p, &sp).unwrap();
                let (w, h) = (128, 128);
                let img = Image {
                    w,
                    h,
                    data: vec![0.18 * stops.exp2(); w * h * 3],
                };
                let flat = f.model().render([f64::from(img.data[0]); 3], Path::Table);
                let (mut l, mut c) = (Vec::new(), Vec::new());
                for v in f.render(&img, Path::Table, 4).data.chunks(3) {
                    let q: [f64; 3] = std::array::from_fn(|i| f64::from(v[i]) / flat[i] - 1.0);
                    let y = (0..3).map(|i| luma[i] * f64::from(v[i])).sum::<f64>()
                        / (0..3).map(|i| luma[i] * flat[i]).sum::<f64>()
                        - 1.0;
                    l.push(y as f32);
                    c.extend(q.map(|q| (q - y) as f32));
                }
                (stats(&l).1.sqrt(), stats(&c).1.sqrt())
            };
            let own = GrainParams::default();
            for stops in [-0.5, 0.0, 0.5].map(|s| middle + s) {
                let (l, c) = noise(own, stops);
                let (l0, c0) = noise(own.split(1.0, 0.0), stops);
                let (l1, c1) = noise(own.split(0.0, 1.0), stops);
                println!(
                    "{stock} {exposure:+} {stops}: {l:.4} {c:.4}; no color {l0:.4} {c0:.4}; \
                     no brightness {l1:.4} {c1:.4}"
                );
                assert!(
                    (l0 / l - 1.0).abs() < 0.05 && c0 < 0.1 * c,
                    "{stock} {exposure} {stops}"
                );
                assert!(
                    (c1 / c - 1.0).abs() < 0.05 && l1 < 0.1 * l,
                    "{stock} {exposure} {stops}"
                );
            }
        }
    }

    /// The grain not split, and split at amounts alike, to the bit: the
    /// density each amount made before there was a split. The numbers
    /// are the draws' own, on `libm` and plain arithmetic, so they are
    /// the same on every platform. One that moves here moves the grain
    /// of every picture with a film: a change to make on purpose.
    #[test]
    fn the_grain_not_split_is_what_it_was() {
        let pack = pack();
        let (w, h) = (96, 64);
        let r = Rect::new(0, 0, w, h);
        let mut d = flat(r, [0.5, 0.9, 1.2]);
        for (c, p) in d.iter_mut().enumerate() {
            for (i, v) in p.data.iter_mut().enumerate() {
                *v += (i % w) as f32 / 128.0 + ((i / w + c) % 4) as f32 / 16.0;
            }
        }
        let hash = |g: &GrainParams, pixel_um: f64| {
            let plan = grain_plan(&pack.profiles["test_film"], g, pixel_um).unwrap();
            assert!(plan.color.is_none());
            grainy(&plan, 3, &d, w, h, r, 3)
                .iter()
                .flat_map(|p| &p.data)
                .fold(0xcbf2_9ce4_8422_2325_u64, |k, v| {
                    (k ^ u64::from(v.to_bits())).wrapping_mul(0x0100_0000_01b3)
                })
        };
        let own = GrainParams::default();
        let mut got = Vec::new();
        for pixel_um in [5.8, 0.4] {
            for amount in [0.3, 1.0, 1.5] {
                got.push(hash(&own.at(amount), pixel_um));
                let alike = hash(&own.split(amount, amount), pixel_um);
                assert_eq!(alike, got[got.len() - 1], "{pixel_um} {amount}");
            }
        }
        let want = [
            0xc744_22da_6657_117f,
            0xd940_2e20_a20e_bc90,
            0x2faf_2a8c_efb9_c4a8,
            0xf6d4_8c0b_7766_298c,
            0xb43a_73ea_2b09_b671,
            0x6876_5462_7d94_bd30,
        ];
        assert_eq!(got, want, "{got:#018x?}");
    }

    /// A print of one color has one strength of grain, its brightness's:
    /// a black and white film's, one emulsion, and a color film's on
    /// black and white paper.
    #[test]
    fn a_print_of_one_color_has_no_color_grain() {
        let pack = crate::testing::synthetic_pack_bw_on_color();
        let sp = |p: &str, g: GrainParams| SpatialParams {
            grain: Some(g),
            ..SpatialParams::for_film(&pack.profiles[p], 30.0, 42)
        };
        let own = GrainParams::default();
        let img = scene(61, 45);
        let render = |film: &str, print: &str, g| {
            let f = Film::new(&pack, film, print, &Params::new(), &sp(film, g)).unwrap();
            assert!(f.plans().grain.unwrap().color.is_none(), "{film} {print}");
            f.render(&img, Path::Folded, 3)
        };
        for print in ["test_bw_print", "test_color_paper"] {
            assert_eq!(
                render("test_bw", print, own.split(0.5, 2.0)),
                render("test_bw", print, own.at(0.5)),
            );
        }
        let mut pack = crate::testing::synthetic_pack_for_frames();
        let bw = crate::testing::synthetic_pack_bw();
        pack.profiles
            .insert("test_bw_print".into(), bw.profiles["test_bw_print"].clone());
        let split = SpatialParams {
            grain: Some(own.split(0.5, 2.0)),
            ..SpatialParams::off(6.0)
        };
        let f = Film::new(&pack, "test_film", "test_bw_print", &Params::new(), &split).unwrap();
        assert!(f.plans().grain.unwrap().color.is_none());
    }

    /// Fine detail under the grain softens as the amount rises to the
    /// film's own and no further past it, and never turns over, where a
    /// blend carried past 1 would: stripes two pixels apart, the
    /// lightest detail a frame has, read back by their own pattern.
    #[test]
    fn the_grain_never_turns_fine_detail_over() {
        let pack = pack();
        let n = 512;
        let r = Rect::new(0, 0, n, n);
        let stripes = |x: usize| if x.is_multiple_of(2) { 0.1f32 } else { -0.1 };
        let mut d = flat(r, [0.9; 3]);
        for p in d.iter_mut() {
            for (i, v) in p.data.iter_mut().enumerate() {
                *v += stripes(i % n);
            }
        }
        let kept = |amount: f64| {
            let g = GrainParams::default().at(amount);
            let plan = grain_plan(&pack.profiles["test_film"], &g, 5.8).unwrap();
            let out = grainy(&plan, 3, &d, n, n, r, 4);
            std::array::from_fn::<f64, 3, _>(|c| {
                let sum: f64 = (0..n * n)
                    .map(|i| f64::from(out[c].data[i] * stripes(i % n)))
                    .sum();
                sum / (n * n) as f64 / 0.01
            })
        };
        let own = kept(1.0);
        for c in 0..3 {
            assert!(own[c] > 0.0 && own[c] < 0.9, "{c}: {own:?}");
        }
        for amount in [0.01, 0.25, 0.5, 0.75, 1.25, 1.5, 2.0] {
            let got = kept(amount);
            for c in 0..3 {
                let s = amount.min(1.0);
                let want = (1.0 - s) + s * own[c];
                println!("{amount} {c}: {:.4} of {want:.4}", got[c]);
                assert!(got[c] > 0.0, "{amount} {c}: {}", got[c]);
                assert!(
                    (got[c] - want).abs() < 0.02,
                    "{amount} {c}: {} {want}",
                    got[c]
                );
            }
        }
    }

    /// The variances of `b`-pixel block means of a plane `size` wide.
    fn block_variance(p: &Plane, size: usize, b: usize) -> f64 {
        let k = size / b;
        let means: Vec<f32> = (0..k * k)
            .map(|i| {
                let (bx, by) = (i % k, i / k);
                let mut s = 0.0f32;
                for y in 0..b {
                    for x in 0..b {
                        s += p.data[(by * b + y) * size + bx * b + x];
                    }
                }
                s / (b * b) as f32
            })
            .collect();
        stats(&means).1
    }

    /// The grain of flat densities at a pitch, `n` pixels square.
    fn flat_grain(g: &GrainParams, pixel_um: f64, n: usize) -> [Plane; 3] {
        let pack = pack();
        let plan = grain_plan(&pack.profiles["test_film"], g, pixel_um).unwrap();
        let r = Rect::new(0, 0, n, n);
        grainy(&plan, 3, &flat(r, [0.5, 0.9, 1.2]), n, n, r, 4)
    }

    #[test]
    fn the_grain_is_the_same_on_the_film_at_half_resolution() {
        // A pixel at half resolution covers four at full: its grain
        // must be their mean's, and blocks of one film area alike at
        // every scale both resolve. Without the blurs, the counts alone:
        // to the estimate's own spread.
        let bare = GrainParams {
            blur: 0.0,
            blur_dye_clouds: 0.0,
            ..GrainParams::default()
        };
        let (n, m) = (512, 256);
        let full = flat_grain(&bare, 3.0, n);
        let half = flat_grain(&bare, 6.0, m);
        for c in 0..3 {
            let (mf, _) = stats(&full[c].data);
            let (mh, _) = stats(&half[c].data);
            assert!((mf / mh - 1.0).abs() < 0.005, "{c}: means {mf} {mh}");
            for b in [1usize, 2, 4, 8] {
                let (vf, vh) = (
                    block_variance(&full[c], n, 2 * b),
                    block_variance(&half[c], m, b),
                );
                let tol = 4.0 * (2.0 / ((m / b) * (m / b)) as f64).sqrt();
                assert!((vf / vh - 1.0).abs() < tol, "{c} at {b}: {vf} vs {vh}");
            }
        }
    }

    #[test]
    fn the_grain_clouds_are_the_same_on_the_film_at_half_resolution() {
        // With the clouds, sized on the film: blocks much larger than a
        // cloud agree. (The last blur is in pixels, upstream's unit, a
        // scan's soften, and is off. Small blocks differ: a cloud of
        // half a pixel at the fine pitch spreads a block's grain past
        // its edge, and a quarter pixel at the coarse one, under the
        // truncated kernel's reach, does not: 15% at 2-by-2.)
        let clouds = GrainParams {
            blur: 0.0,
            ..GrainParams::default()
        };
        let (n, m) = (1024, 512);
        let full = flat_grain(&clouds, 3.0, n);
        let half = flat_grain(&clouds, 6.0, m);
        for c in 0..3 {
            let b = 8;
            let (vf, vh) = (
                block_variance(&full[c], n, 2 * b),
                block_variance(&half[c], m, b),
            );
            // The estimate's spread at 64² blocks, and up to 6% the
            // fine pitch's clouds leak over the block's edge.
            let tol = 0.06 + 3.0 * (2.0 / ((m / b) * (m / b)) as f64).sqrt();
            assert!((vf / vh - 1.0).abs() < tol, "{c} at {b}: {vf} vs {vh}");
        }
    }

    /// A frame reduced by a factor for a view that shows it smaller still
    /// has the whole frame's grain there, at the sizes a factor stands
    /// for, the one it is shown a pixel for a pixel at among them: both
    /// read as the viewport reads them, bilinear taps spread over a view
    /// pixel, as many a side as it covers of the whole frame's pixels,
    /// four at most (`minify::taps`), whichever is read. With the blurs
    /// left in pixels the grain is three quarters as strong at best. The
    /// sizes on the film stay as they are.
    #[test]
    fn a_reduced_frame_s_grain_is_the_whole_one_s_seen_as_small() {
        /// The grain's rms in a view of the whole frame at `whole`, of
        /// its picture reduced by `k`, `n` pixels a side.
        fn seen(p: &Plane, n: usize, whole: f64, k: u32) -> f64 {
            let taps = (1.0 / whole).ceil().clamp(1.0, 4.0) as usize;
            let zoom = whole * f64::from(k);
            let at = |x: usize, y: usize| f64::from(p.data[y.min(n - 1) * n + x.min(n - 1)]);
            let read = |x: f64, y: f64| {
                let (x, y) = ((x - 0.5).max(0.0), (y - 0.5).max(0.0));
                let (i, j) = (x as usize, y as usize);
                let (fx, fy) = (x.fract(), y.fract());
                (at(i, j) * (1.0 - fx) + at(i + 1, j) * fx) * (1.0 - fy)
                    + (at(i, j + 1) * (1.0 - fx) + at(i + 1, j + 1) * fx) * fy
            };
            let m = (n as f64 * zoom) as usize;
            let place = |v: usize, t: usize| (v as f64 + (t as f64 + 0.5) / taps as f64) / zoom;
            let mut view = Vec::with_capacity(m * m);
            for y in 0..m {
                for x in 0..m {
                    let sum: f64 = (0..taps * taps)
                        .map(|t| read(place(x, t % taps), place(y, t / taps)))
                        .sum();
                    view.push((sum / (taps * taps) as f64) as f32);
                }
            }
            stats(&view).1.sqrt()
        }
        let whole = defaults(5.0);
        assert_eq!(whole.clone().reduced_by(1), whole);
        for k in [2u32, 3, 4, 5] {
            let coarse = SpatialParams {
                pixel_um: 5.0 * f64::from(k),
                ..whole
            };
            let reduced = coarse.clone().reduced_by(k);
            assert_eq!(reduced.halation, whole.halation);
            assert_eq!(reduced.coupler_diffusion, whole.coupler_diffusion);
            let sigmas = |sp: &SpatialParams| {
                let (g, l) = (sp.grain.unwrap().blur, sp.glare.unwrap().blur);
                [g, l, sp.unsharp.unwrap().0]
            };
            assert_eq!(sigmas(&reduced), sigmas(&whole).map(|s| s / f64::from(k)));

            let m = 160;
            let n = m * k as usize;
            let full = flat_grain(&whole.grain.unwrap(), 5.0, n);
            let of = |sp: &SpatialParams| flat_grain(&sp.grain.unwrap(), sp.pixel_um, m);
            let (held, pixels) = (of(&reduced), of(&coarse));
            for past in [0.0, 0.1, 0.45, 0.9] {
                let zoom = 1.0 / (f64::from(k) + past);
                for c in 0..3 {
                    let want = seen(&full[c], n, zoom, 1);
                    let share = |p: &[Plane; 3]| seen(&p[c], m, zoom, k) / want;
                    let (held, pixels) = (share(&held), share(&pixels));
                    let at = format!("by {k} at 1/{}, {c}", f64::from(k) + past);
                    assert!((0.92..1.12).contains(&held), "{at}: {held}");
                    assert!(pixels < 0.75, "{at}, in pixels: {pixels}");
                }
            }
        }
    }

    #[test]
    fn any_input_renders_finite_and_never_panics() {
        for amount in [1.0, 0.5, 2.0] {
            for color in [amount, 0.0, 1.5] {
                any_input_at(amount, color);
            }
        }
    }

    fn any_input_at(amount: f64, color: f64) {
        let sp = defaults(20.0);
        let f = film(&SpatialParams {
            halation: sp.halation.map(|h| h.at(amount)),
            grain: sp.grain.map(|g| g.split(amount, color)),
            ..sp
        });
        for (w, h) in [(0, 0), (1, 1), (1, 7), (7, 1), (3, 3)] {
            let mut img = Image::new(w, h);
            let odd = [
                f32::NAN,
                f32::INFINITY,
                f32::NEG_INFINITY,
                1e38,
                -1e38,
                0.0,
                1e-30,
                -0.5,
            ];
            for (i, v) in img.data.iter_mut().enumerate() {
                *v = odd[i % odd.len()];
            }
            for path in [Path::Exact, Path::Table, Path::Folded] {
                let out = f.render(&img, path, 2);
                assert_eq!(out.data.len(), w * h * 3);
                assert!(
                    out.data.iter().all(|v| v.is_finite()),
                    "{w}x{h} {path:?}: {:?}",
                    out.data
                );
            }
        }
        // A short buffer reads as black; a rectangle past the frame is
        // held to it.
        let img = Image {
            w: 4,
            h: 4,
            data: vec![0.2; 10],
        };
        assert_eq!(f.render(&img, Path::Table, 1).data.len(), 48);
        let out = f.render_rect(&scene(8, 8), Rect::new(6, 6, 10, 10), Path::Table, 1);
        assert_eq!((out.w, out.h), (2, 2));
    }

    #[test]
    fn settings_out_of_range_are_errors() {
        let pack = pack();
        for px in [0.0, -1.0, f64::NAN, f64::INFINITY, 1e9] {
            let r = Film::new(
                &pack,
                "test_film",
                "test_paper",
                &Params::new(),
                &SpatialParams::off(px),
            );
            assert!(matches!(r, Err(Error::Params(_))), "{px}");
        }
        let mut sp = defaults(6.0);
        sp.grain.as_mut().unwrap().uniformity[0] = 2.0;
        assert!(matches!(
            Film::new(&pack, "test_film", "test_paper", &Params::new(), &sp),
            Err(Error::Params(_))
        ));
        let mut sp = defaults(6.0);
        sp.halation.as_mut().unwrap().first_sigma_um[1] = f64::NAN;
        assert!(matches!(
            Film::new(&pack, "test_film", "test_paper", &Params::new(), &sp),
            Err(Error::Params(_))
        ));
        for share in [-0.1, 1.1, f64::NAN] {
            let mut sp = defaults(6.0);
            sp.grain.as_mut().unwrap().share = share;
            assert!(matches!(
                Film::new(&pack, "test_film", "test_paper", &Params::new(), &sp),
                Err(Error::Params(_))
            ));
        }
        for swing in [0.5, f64::NAN, f64::INFINITY] {
            let mut sp = defaults(6.0);
            sp.grain.as_mut().unwrap().swing = swing;
            assert!(matches!(
                Film::new(&pack, "test_film", "test_paper", &Params::new(), &sp),
                Err(Error::Params(_))
            ));
        }
        for (share, swing) in [(1.1, 1.0), (f64::NAN, 1.0), (1.0, 0.5), (1.0, f64::NAN)] {
            let mut sp = defaults(6.0);
            sp.grain.as_mut().unwrap().color = Some(grain::Strength { share, swing });
            assert!(matches!(
                Film::new(&pack, "test_film", "test_paper", &Params::new(), &sp),
                Err(Error::Params(_))
            ));
        }
        // No sublayer curves, no grain.
        let bare = synthetic_pack();
        let r = Film::new(
            &bare,
            "test_film",
            "test_paper",
            &Params::new(),
            &defaults(6.0),
        );
        assert!(matches!(r, Err(Error::Stock { .. })));
    }

    #[test]
    fn the_glare_folds_within_the_folds_own_error() {
        // The glare added after the folded scanner (the viewing white's
        // linear output times its share) against the table path, where
        // it is added to the scan's XYZ as upstream adds it: no further
        // from it than the fold itself is without the glare.
        use crate::color::{self, RgbSpace};
        let lab = |rgb: [f32; 3]| {
            let xyz = color::mulv(&RgbSpace::Rec2020.to_xyz(), rgb.map(f64::from));
            color::xyz_to_lab(xyz, color::xy_to_xyz(color::D65_XY))
        };
        let mut img = Image::new(64, 64);
        for (i, v) in img.data.iter_mut().enumerate() {
            let (px, c) = (i / 3, i % 3);
            let (x, y) = (px % 64, px / 64);
            *v = 0.001
                * 2f32.powf(x as f32 / 5.0)
                * [1.0, 0.6 + y as f32 / 80.0, 1.4 - y as f32 / 60.0][c];
        }
        let errors = |glare: bool| {
            let sp = SpatialParams {
                glare: glare.then(GlareParams::default),
                seed: 5,
                ..SpatialParams::off(6.0)
            };
            let f = film(&sp);
            let a = f.render(&img, Path::Table, 2);
            let b = f.render(&img, Path::Folded, 2);
            let de: Vec<f64> = (0..64 * 64)
                .map(|i| color::delta_e_2000(lab(a.at(i % 64, i / 64)), lab(b.at(i % 64, i / 64))))
                .collect();
            let max = de.iter().cloned().fold(0.0, f64::max);
            (max, de.iter().sum::<f64>() / de.len() as f64)
        };
        let (fold_max, fold_mean) = errors(false);
        let (glare_max, glare_mean) = errors(true);
        eprintln!(
            "fold alone: max {fold_max:.3} mean {fold_mean:.4}; with the glare folded: max {glare_max:.3} mean {glare_mean:.4}"
        );
        assert!(
            glare_max <= fold_max + 0.02,
            "{glare_max} against {fold_max}"
        );
        assert!(
            glare_mean <= fold_mean * 1.1 + 1e-3,
            "{glare_mean} against {fold_mean}"
        );
    }

    #[test]
    fn shares_over_one_are_refused_and_the_halation_amount_is_not() {
        let pack = pack();
        let make = |h: Halation, c: CouplerDiffusion| {
            let sp = SpatialParams {
                halation: Some(h),
                coupler_diffusion: Some(c),
                ..SpatialParams::off(6.0)
            };
            Film::new(&pack, "test_film", "test_paper", &Params::new(), &sp)
        };
        let base = Halation::for_film(&pack.profiles["test_film"]);
        let cd = CouplerDiffusion::default();
        assert!(make(base, cd).is_ok());
        let over = |h: Halation| matches!(make(h, cd), Err(Error::Params(_)));
        assert!(over(Halation {
            scatter_amount: 1.01,
            ..base
        }));
        for c in 0..3 {
            let mut h = base;
            h.scatter_tail_weight[c] = 1.01;
            assert!(over(h), "tail weight {c}");
        }
        assert!(matches!(
            make(
                base,
                CouplerDiffusion {
                    tail_weight: 1.01,
                    ..cd
                }
            ),
            Err(Error::Params(_))
        ));
        assert!(
            make(
                Halation {
                    halation_amount: 3.0,
                    ..base
                },
                cd
            )
            .is_ok()
        );
    }

    /// The search is its own definition: on an axis out of order its
    /// answers are these, fixed, whatever another search (or a later
    /// standard library) would say. Where a first-past-the-point scan
    /// says 1, 3, and 3 (at 0.25, 0.4, and 0.45), this search's halvings
    /// land on 3, 6, and 6; the GPU's twin makes the same steps.
    #[test]
    fn the_search_on_an_axis_out_of_order_is_its_own() {
        let xs = [0.0, 0.3, 0.2, 0.5, 0.4, 0.4, 0.9, 0.8, 1.0];
        for (x, want) in [
            (-0.1, 0),
            (0.0, 1),
            (0.1, 1),
            (0.25, 3),
            (0.3, 3),
            (0.35, 3),
            (0.4, 6),
            (0.45, 6),
            (0.5, 6),
            (0.85, 6),
            (0.9, 8),
            (0.95, 8),
            (1.0, 9),
            (1.5, 9),
        ] {
            assert_eq!(partition_point(&xs, x), want, "at {x}");
        }
        assert_eq!(partition_point(&[], 0.5), 0);
        assert_eq!(partition_point(&[0.5], 0.5), 1);
        assert_eq!(partition_point(&[0.5], 0.4), 0);
    }

    /// The search spelled out was the standard library's when it was
    /// written, on axes in order and out of it: so spelling it out moved
    /// no print. Should a later standard library search otherwise, this
    /// fails and the fixed answers above stand.
    #[test]
    fn the_search_is_the_standard_librarys() {
        let mut state = 7u64;
        let mut next = || {
            state = state
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            (state >> 11) as f64 / (1u64 << 53) as f64
        };
        for len in [0usize, 1, 2, 3, 7, 16, 255, 256, 257, 1000] {
            for wiggle in [0.0, 0.01, 0.5] {
                let xs: Vec<f64> = (0..len)
                    .map(|i| i as f64 / len.max(1) as f64 + wiggle * (next() - 0.5))
                    .collect();
                for _ in 0..200 {
                    let x = 1.2 * next() - 0.1;
                    assert_eq!(
                        partition_point(&xs, x),
                        xs.partition_point(|v| *v <= x),
                        "{len} {wiggle} {x}"
                    );
                }
            }
        }
    }

    #[test]
    fn the_pitch_is_upstreams() {
        assert!((pixel_um(35.0, 6000, 4000) - 35000.0 / 6000.0).abs() < 1e-12);
        assert_eq!(pixel_um(35.0, 0, 0), 35000.0);
    }
}
