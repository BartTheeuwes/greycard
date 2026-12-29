//! Deterministic synthetic RAW burst generator for unit tests and
//! quantitative verification gates.
//!
//! Renders a continuous high-resolution scene (slanted high-frequency zone
//! plate / Siemens star / sharp diagonal edges + neutral edge + flat shadow,
//! midtone, and highlight patches), applies known sub-pixel warps, optional
//! optical blur, optional local moving objects, optional exposure steps, and
//! optional sinusoidal row-wise LED flicker, then samples through a 2x2
//! Bayer or 6x6 X-Trans CFA with calibrated Poisson-Gaussian noise.
//!
//! Black level is 512 and white level is 16383 (14-bit sensor), so dark
//! regions (`signal = 0.0`) fluctuate symmetrically above and below `BLACK`
//! and produce signed zero-mean negative read noise after black subtraction.

use std::f64::consts::TAU;
use std::path::{Path, PathBuf};

use crate::color::WORKING_SPACE;
use crate::develop::noise::NoiseModel;
use crate::image::CameraImage;
use crate::merge::testing::{BLACK, WHITE, write_dng_at, write_xtrans_dng};
use crate::raw::{
    Calibration, CfaColor, CfaPattern, LevelPattern, Levels, Orientation, RawFrame, Samples,
    SensorLayout, Shot,
};
use crate::register::Transform;

/// Which continuous test scene to synthesize.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SynthScene {
    /// Four-quadrant composite:
    /// - Top-left: high-frequency zone plate + diagonal stripes (aliasing / SR)
    /// - Top-right: flat true-black shadow patch (`0.0`) surrounded by midtone
    /// - Bottom-left: sharp neutral diagonal edge + Siemens star
    /// - Bottom-right: flat midtone (`0.18`) and HDR highlight (`2.4`) patches
    Composite,
    /// Mostly flat true-black (`0.0`) with a textured border for registration.
    FlatDark,
    /// Full-frame high-frequency Siemens star and diagonal chirp stripes near
    /// and above the single-frame Nyquist limit (2x MFSR).
    HighFreqTarget,
    /// Achromatic fine diagonal stripes and Siemens star spanning Bayer R/B
    /// Nyquist (`0.24..0.44 cyc/px`, below 1x luma Nyquist) for testing 1x
    /// demosaic-free color moire elimination.
    MoireTarget,
    /// High-contrast neutral diagonal edge for checking zero RGB channel shift.
    NeutralEdge,
    /// Textured midtone scene across the frame (good for alignment, mover
    /// removal, Lucky Imaging, and flicker tests).
    Textured,
}

/// A synthetic moving object painted onto a specific frame at a given center.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Mover {
    /// Center `(x, y)` in reference pixel coordinates.
    pub center: (f64, f64),
    /// Half-extents `(rx, ry)` of the rectangular/elliptical mover.
    pub radius: (f64, f64),
    /// Camera-space RGB radiance of the mover.
    pub color: [f32; 3],
    /// If true, draw a rectangular bar; otherwise an anti-aliased disc/ellipse.
    pub rectangle: bool,
}

/// Sinusoidal row-wise rolling-shutter LED flicker: multiplies row `y` by
/// `1 + amplitude * sin(TAU * cycles * y / height + phase)`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RowFlicker {
    pub amplitude: f32,
    pub cycles: f32,
    pub phase: f32,
}

/// Per-frame perturbations relative to the reference coordinate system.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SynthFrameSpec {
    /// Sub-pixel shift `(dx, dy)` of the frame's camera coordinates relative
    /// to the reference: a reference point `(x, y)` lands at
    /// `transform.apply(x, y)` in this frame.
    pub shift: (f64, f64),
    /// Rotation in radians about the frame center.
    pub angle_rad: f64,
    /// Uniform magnification about the frame center (`1.0` = none).
    pub scale: f64,
    /// True physical exposure multiplier relative to the reference (`1.0`).
    pub exposure: f64,
    /// EXIF shutter multiplier (may differ slightly from `exposure` to test
    /// pixel-based exposure refinement). `None` uses `exposure`.
    pub exif_exposure: Option<f64>,
    /// ISO gain multiplier relative to base ISO (`1.0`).
    pub iso_scale: f32,
    /// Optional optical defocus / motion blur sigma in pixels (`0.0` = sharp).
    pub blur_sigma: f32,
    /// Optional moving object painted in this frame.
    pub mover: Option<Mover>,
    /// Optional row-wise sinusoidal LED flicker.
    pub flicker: Option<RowFlicker>,
    /// Optional isolated hot pixels `(x, y, value)` injected in this frame.
    pub hot_pixel: Option<(usize, usize, f32)>,
}

impl Default for SynthFrameSpec {
    fn default() -> Self {
        Self {
            shift: (0.0, 0.0),
            angle_rad: 0.0,
            scale: 1.0,
            exposure: 1.0,
            exif_exposure: None,
            iso_scale: 1.0,
            blur_sigma: 0.0,
            mover: None,
            flicker: None,
            hot_pixel: None,
        }
    }
}

impl SynthFrameSpec {
    /// Forward transform `ref -> frame` in pixel-center coordinates.
    pub fn transform(&self, width: usize, height: usize) -> Transform {
        let about = [(width as f64 - 1.0) * 0.5, (height as f64 - 1.0) * 0.5];
        Transform::similarity(
            self.scale,
            self.angle_rad,
            about,
            [self.shift.0, self.shift.1],
        )
    }
}

/// Configuration for generating a synthetic RAW burst.
#[derive(Debug, Clone)]
pub struct SynthBurstConfig {
    pub width: usize,
    pub height: usize,
    pub scene: SynthScene,
    pub pattern: CfaPattern,
    /// Sensor noise model in normalized pre-WB units (variance = `a * x + b`).
    pub noise: NoiseModel,
    /// Optical PSF standard deviation in raw pixels for anti-aliased sampling
    /// (`0.35` models a sharp prime lens; `0.0` disables supersampling).
    pub psf_sigma: f32,
    /// Camera as-shot white-balance gains `[R, G, B]`.
    pub gains: [f32; 3],
    pub frames: Vec<SynthFrameSpec>,
    pub seed: u64,
}

impl SynthBurstConfig {
    /// A compact RGGB default suitable for fast unit tests.
    pub fn bayer(width: usize, height: usize, scene: SynthScene, n_frames: usize) -> Self {
        Self {
            width,
            height,
            scene,
            pattern: CfaPattern::rggb(),
            noise: NoiseModel {
                a: [2e-5; 3],
                b: [4e-6; 3],
            },
            psf_sigma: 0.35,
            gains: [2.0, 1.0, 1.5],
            frames: vec![SynthFrameSpec::default(); n_frames],
            seed: 42,
        }
    }

    /// A compact X-Trans default matching [`crate::merge::testing::XTRANS`].
    pub fn xtrans(width: usize, height: usize, scene: SynthScene, n_frames: usize) -> Self {
        Self {
            pattern: xtrans_pattern(),
            ..Self::bayer(width, height, scene, n_frames)
        }
    }
}

/// X-Trans pattern matching [`crate::merge::testing::XTRANS`].
pub fn xtrans_pattern() -> CfaPattern {
    let colors: Vec<CfaColor> = crate::merge::testing::XTRANS
        .bytes()
        .map(|b| match b {
            b'R' => CfaColor::Red,
            b'G' => CfaColor::Green,
            _ => CfaColor::Blue,
        })
        .collect();
    CfaPattern::new(6, 6, colors).expect("valid 6x6 X-Trans pattern")
}

/// XYZ-to-camera color matrix matching the Rec.2020 working space.
fn rec2020_camera_matrix() -> Vec<f32> {
    let m = WORKING_SPACE.from_xyz_matrix().expect("Rec.2020 matrix");
    let mut flat = Vec::with_capacity(9);
    for row in &m.rows[..3] {
        for &v in &row[..3] {
            flat.push(v as f32);
        }
    }
    flat
}

/// Output of [`generate_burst`]: the raw frames plus true per-frame transforms
/// and access to the noise-free ground truth at any scale.
pub struct SynthBurst {
    pub config: SynthBurstConfig,
    pub frames: Vec<RawFrame>,
    /// Ground-truth transform `ref -> frame` for each generated frame.
    pub transforms: Vec<Transform>,
}

impl SynthBurst {
    /// Continuous noise-free ground-truth camera RGB sampled on an output grid
    /// of size `(round(width * scale), round(height * scale))`, matching the
    /// burst output convention `p = (o + 0.5) / scale - 0.5`.
    pub fn ground_truth(&self, scale: f32) -> CameraImage {
        let ow = (self.config.width as f32 * scale).round() as usize;
        let oh = (self.config.height as f32 * scale).round() as usize;
        let inv_s = 1.0 / f64::from(scale);
        let mut data = Vec::with_capacity(ow * oh * 3);
        let (w, h) = (self.config.width as f64, self.config.height as f64);
        for oy in 0..oh {
            let py = (oy as f64 + 0.5) * inv_s - 0.5;
            for ox in 0..ow {
                let px = (ox as f64 + 0.5) * inv_s - 0.5;
                let rgb = eval_scene(self.config.scene, px, py, w, h, None);
                data.extend_from_slice(&rgb);
            }
        }
        CameraImage::from_data(ow, oh, data).expect("valid ground-truth image")
    }

    /// Write each frame as an uncompressed mosaic DNG into `dir` for
    /// end-to-end engine and CLI tests.
    pub fn write_dngs(&self, dir: &Path) -> Vec<PathBuf> {
        let _ = std::fs::create_dir_all(dir);
        let is_xtrans = self.config.pattern.is_xtrans();
        self.frames
            .iter()
            .enumerate()
            .map(|(k, frame)| {
                let path = dir.join(format!("BURST_{k:02}.dng"));
                let Samples::U16(samples) = &frame.samples else {
                    panic!("synthetic burst samples are u16");
                };
                let spec = &self.config.frames[k];
                let e = spec.exif_exposure.unwrap_or(spec.exposure);
                // Base shutter 1/100 s, scaled by EXIF exposure.
                let num = (e * 10_000.0).round().max(1.0) as u32;
                let den = 1_000_000u32;
                let iso = (100.0 * spec.iso_scale).round().clamp(50.0, 51200.0) as u16;
                if is_xtrans {
                    write_xtrans_dng(
                        &path,
                        samples.clone(),
                        frame.width,
                        frame.height,
                        (num, den),
                        "BurstSynthX",
                    );
                } else {
                    write_dng_at(
                        &path,
                        samples.clone(),
                        frame.width,
                        frame.height,
                        (num, den),
                        iso,
                        "BurstSynth",
                    );
                }
                path
            })
            .collect()
    }
}

/// Deterministic xorshift64* Box-Muller Gaussian PRNG.
struct Rng(u64);

impl Rng {
    fn new(seed: u64) -> Self {
        Self(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1)
    }

    #[inline]
    fn uniform(&mut self) -> f64 {
        let mut s = self.0;
        s ^= s << 13;
        s ^= s >> 7;
        s ^= s << 17;
        self.0 = s;
        (s >> 11) as f64 / (1u64 << 53) as f64
    }

    #[inline]
    fn gauss(&mut self) -> f32 {
        let u1 = self.uniform().max(1e-12);
        let u2 = self.uniform();
        ((-2.0 * u1.ln()).sqrt() * (TAU * u2).cos()) as f32
    }
}

/// Evaluate the continuous camera-space radiance `[R, G, B]` at reference
/// coordinates `(x, y)`.
pub fn eval_scene(
    scene: SynthScene,
    x: f64,
    y: f64,
    w: f64,
    h: f64,
    mover: Option<&Mover>,
) -> [f32; 3] {
    if let Some(m) = mover {
        let dx = (x - m.center.0) / m.radius.0.max(1e-3);
        let dy = (y - m.center.1) / m.radius.1.max(1e-3);
        let inside = if m.rectangle {
            dx.abs() <= 1.0 && dy.abs() <= 1.0
        } else {
            dx * dx + dy * dy <= 1.0
        };
        if inside {
            return m.color;
        }
    }

    // Slight non-neutral camera tint matching typical sensor QE (gains ~ [2, 1, 1.5]).
    let tint = [0.5f64, 1.0, 0.666_667];

    match scene {
        SynthScene::FlatDark => {
            // Central 50% is pure black (0.0); border holds smooth texture so
            // global registration can still lock when needed.
            let bx = w * 0.25;
            let by = h * 0.25;
            if x >= bx && x <= w - bx && y >= by && y <= h - by {
                return [0.0, 0.0, 0.0];
            }
            let wave = 0.5 + 0.5 * (x * 0.23).sin() * (y * 0.19).cos();
            let v = 0.08 + 0.25 * wave;
            [0, 1, 2].map(|c| (v * tint[c]) as f32)
        }
        SynthScene::HighFreqTarget => {
            // Achromatic ISO-12233-style high-frequency target:
            // - Outer 10-px frame carries smooth low-frequency registration
            //   fiducials (as any real scene has macro structure for alignment).
            // - Interior holds a 36-spoke Siemens star (left half) and a
            //   slanted chirp crossing single-frame Nyquist from 0.18 up to
            //   0.72 cyc/px (right half). Strictly achromatic in white-balanced
            //   space so any color moire is directly measurable as chroma error.
            let pad = 10.0;
            let val = if x < pad || x >= w - pad || y < pad || y >= h - pad {
                let bx = (x * 0.22).sin();
                let by = (y * 0.22).cos();
                0.28 + 0.18 * bx * by
            } else if x < w * 0.5 {
                let cx = w * 0.25 + pad * 0.25;
                let cy = h * 0.5;
                let r = (x - cx).hypot(y - cy);
                let theta = (y - cy).atan2(x - cx);
                // 36 spokes: near r ~ 10..20 px this sits right across Nyquist.
                let spoke = (36.0 * theta).cos();
                let env = (r / 4.0).clamp(0.0, 1.0);
                0.28 + 0.20 * env * spoke
            } else {
                // Slanted chirp along a 22-degree axis, frequency increasing
                // from 0.18 cyc/px to 0.72 cyc/px across the right half.
                let lx = x - w * 0.5;
                let u = (lx / (w * 0.5 - pad)).clamp(0.0, 1.0);
                let phase = TAU * ((0.18 + 0.27 * u) * lx + 0.14 * y);
                0.28 + 0.20 * phase.cos()
            };
            // Neutral in balanced space => inversely scaled by gains [2, 1, 1.5].
            [0, 1, 2].map(|c| (val * tint[c]) as f32)
        }
        SynthScene::MoireTarget => {
            // Achromatic target spanning Bayer R/B Nyquist (0.25 cyc/px) while
            // staying below 1x luma Nyquist (0.50 cyc/px), where single-frame
            // Bayer demosaics produce strong color moire and zippering:
            // - Outer 10-px frame: low-frequency registration fiducials.
            // - Left half: 24-spoke Siemens star.
            // - Right half: fine diagonal stripes (0.26..0.42 cyc/px).
            let pad = 10.0;
            let val = if x < pad || x >= w - pad || y < pad || y >= h - pad {
                let bx = (x * 0.22).sin();
                let by = (y * 0.22).cos();
                0.28 + 0.18 * bx * by
            } else if x < w * 0.5 {
                let cx = w * 0.25 + pad * 0.25;
                let cy = h * 0.5;
                let r = (x - cx).hypot(y - cy);
                let theta = (y - cy).atan2(x - cx);
                let spoke = (24.0 * theta).cos();
                let env = (r / 6.0).clamp(0.0, 1.0);
                0.28 + 0.20 * env * spoke
            } else {
                // Fine stripes angled at ~30 deg crossing Bayer R/B Nyquist.
                let lx = x - w * 0.5;
                let u = (lx / (w * 0.5 - pad)).clamp(0.0, 1.0);
                let phase = TAU * ((0.24 + 0.09 * u) * lx + 0.21 * y);
                0.28 + 0.20 * phase.cos()
            };
            [0, 1, 2].map(|c| (val * tint[c]) as f32)
        }
        SynthScene::NeutralEdge => {
            // Crisp slanted neutral step edge (18 degrees) with smooth
            // anti-aliasing width 0.35 px: neutral on both sides so any RGB
            // shift shows up immediately as color fringing.
            let cx = w * 0.5;
            let cy = h * 0.5;
            let dist = (x - cx) * 0.951 + (y - cy) * 0.309;
            let t = 0.5 + 0.5 * (dist / 0.35).tanh();
            let val = 0.06 + 0.44 * t;
            [0, 1, 2].map(|c| (val * tint[c]) as f32)
        }
        SynthScene::Textured => {
            let f1 = (x * 0.19 + y * 0.07).sin() * (y * 0.17 - x * 0.05).cos();
            let f2 = (x * 0.43 - y * 0.31).cos();
            let f3 = ((x - w * 0.5) * 0.04).cos() * ((y - h * 0.5) * 0.04).cos();
            let val = 0.22 + 0.10 * f1 + 0.05 * f2 + 0.05 * f3;
            let r_mod = 1.0 + 0.12 * (x / w - 0.5);
            let b_mod = 1.0 + 0.12 * (y / h - 0.5);
            [
                (val * tint[0] * r_mod) as f32,
                (val * tint[1]) as f32,
                (val * tint[2] * b_mod) as f32,
            ]
        }
        SynthScene::Composite => {
            let mx = w * 0.5;
            let my = h * 0.5;
            if x < mx && y < my {
                // Top-left: high-frequency slanted chirp / zone plate.
                let r2 = (x - mx * 0.5).powi(2) + (y - my * 0.5).powi(2);
                let val = 0.25 + 0.18 * (0.045 * r2).cos();
                [0, 1, 2].map(|c| (val * tint[c]) as f32)
            } else if x >= mx && y < my {
                // Top-right: inner pure-black shadow patch (0.0) in midtone frame.
                let pad_x = mx * 0.2;
                let pad_y = my * 0.2;
                if x >= mx + pad_x && x <= w - pad_x && y >= pad_y && y <= my - pad_y {
                    [0.0, 0.0, 0.0]
                } else {
                    let val = 0.20 + 0.08 * (x * 0.25).sin() * (y * 0.25).cos();
                    [0, 1, 2].map(|c| (val * tint[c]) as f32)
                }
            } else if x < mx && y >= my {
                // Bottom-left: sharp neutral diagonal step edge.
                let dist = (x - mx * 0.5) * 0.94 + (y - my * 1.5) * 0.34;
                let t = 0.5 + 0.5 * (dist / 0.35).tanh();
                let val = 0.05 + 0.45 * t;
                [0, 1, 2].map(|c| (val * tint[c]) as f32)
            } else {
                // Bottom-right: midtone (0.18) on left, bright HDR highlight (2.4) on right.
                let val = if x < mx * 1.5 { 0.18 } else { 2.4 };
                [0, 1, 2].map(|c| (val * tint[c]) as f32)
            }
        }
    }
}

/// Generate a complete deterministic synthetic RAW burst from `config`.
pub fn generate_burst(config: &SynthBurstConfig) -> SynthBurst {
    let (w, h) = (config.width, config.height);
    let range = f32::from(WHITE - BLACK);
    let mut frames = Vec::with_capacity(config.frames.len());
    let mut transforms = Vec::with_capacity(config.frames.len());

    // Precompute a 3x3 Gauss-Hermite-like PSF tap grid when psf_sigma > 0
    // (or larger kernel when a frame has extra blur_sigma).
    for (k, spec) in config.frames.iter().enumerate() {
        let forward = spec.transform(w, h);
        let inverse = forward.inverse().expect("invertible frame transform");
        transforms.push(forward);

        let total_sigma =
            (spec.blur_sigma * spec.blur_sigma + config.psf_sigma * config.psf_sigma).sqrt();
        let taps = psf_taps(total_sigma);

        let mut rng = Rng::new(
            config
                .seed
                .wrapping_add((k as u64 + 1).wrapping_mul(0x517C_C1B7_2722_0A95)),
        );
        let mut samples = Vec::with_capacity(w * h);

        for y in 0..h {
            let row_gain = match spec.flicker {
                Some(fl) => {
                    let arg = TAU * f64::from(fl.cycles) * (y as f64) / (h.max(1) as f64)
                        + f64::from(fl.phase);
                    1.0 + fl.amplitude * arg.sin() as f32
                }
                None => 1.0,
            };
            for x in 0..w {
                let c = config
                    .pattern
                    .color_at(y, x)
                    .rgb_index()
                    .expect("RGB CFA pattern");
                let mut acc = 0.0f32;
                let mut wsum = 0.0f32;
                for &(ox, oy, wt) in &taps {
                    let (rx, ry) = inverse.apply(x as f64 + ox, y as f64 + oy);
                    let rgb = eval_scene(
                        config.scene,
                        rx,
                        ry,
                        w as f64,
                        h as f64,
                        spec.mover.as_ref(),
                    );
                    acc += wt * rgb[c];
                    wsum += wt;
                }
                let signal = (acc / wsum) * (spec.exposure as f32) * row_gain;
                // Sensor noise scaled by ISO multiplier.
                let a = config.noise.a[c] * spec.iso_scale;
                let b = config.noise.b[c] * spec.iso_scale * spec.iso_scale;
                let sigma = (a * signal.max(0.0) + b).max(0.0).sqrt();
                let noisy = (signal + rng.gauss() * sigma).min(1.0);
                // Note: noisy can be negative (below BLACK = 512), preserving
                // zero-mean read noise in u16 sensor counts!
                let mut dn = (f32::from(BLACK) + noisy * range)
                    .round()
                    .clamp(0.0, f32::from(WHITE)) as u16;
                if let Some((hx, hy, hv)) = spec.hot_pixel
                    && x == hx
                    && y == hy
                {
                    dn = (f32::from(BLACK) + hv * range)
                        .round()
                        .clamp(0.0, f32::from(WHITE)) as u16;
                }
                samples.push(dn);
            }
        }

        let exif_e = spec.exif_exposure.unwrap_or(spec.exposure);
        let iso = (100.0 * spec.iso_scale).round().clamp(50.0, 51200.0) as u32;
        frames.push(RawFrame {
            make: "Synthetic".into(),
            model: if config.pattern.is_xtrans() {
                "BurstSynthX".into()
            } else {
                "BurstSynth".into()
            },
            other_names: Vec::new(),
            width: w,
            height: h,
            channels: 1,
            layout: SensorLayout::Cfa(config.pattern.clone()),
            samples: Samples::U16(samples),
            levels: Levels {
                black: LevelPattern::uniform(f32::from(BLACK), 1),
                white: LevelPattern::uniform(f32::from(WHITE), 1),
                black_deltas: None,
                saturation: None,
            },
            as_shot_coefficients: Some(config.gains.map(f64::from)),
            calibrations: vec![Calibration {
                illuminant: 21,
                color_matrix: rec2020_camera_matrix(),
                forward_matrix: None,
            }],
            crop: None,
            orientation: Orientation::Normal,
            shot: Shot {
                exposure_time: Some((0.01 * exif_e) as f32),
                iso: Some(iso),
                f_number: Some(4.0),
                focal_length: Some(35.0),
                lens_model: Some("Synthetic 35mm".into()),
                ..Shot::default()
            },
            dng: Default::default(),
        });
    }

    SynthBurst {
        config: config.clone(),
        frames,
        transforms,
    }
}

/// 2-D Gaussian tap offsets `(ox, oy, weight)` in raw pixels.
fn psf_taps(sigma: f32) -> Vec<(f64, f64, f32)> {
    if sigma < 0.05 {
        return vec![(0.0, 0.0, 1.0)];
    }
    let half = (2.2 * sigma).ceil().clamp(1.0, 5.0) as isize;
    // Use 0.5 px sub-steps for small sigmas so sub-pixel PSF integration is smooth.
    let step = if sigma < 0.8 { 0.5 } else { 1.0 };
    let steps = (half as f64 / step).round() as isize;
    let inv2s2 = 1.0 / (2.0 * f64::from(sigma) * f64::from(sigma));
    let mut taps = Vec::new();
    for iy in -steps..=steps {
        let oy = iy as f64 * step;
        for ix in -steps..=steps {
            let ox = ix as f64 * step;
            let r2 = ox * ox + oy * oy;
            let wt = (-r2 * inv2s2).exp() as f32;
            if wt > 1e-4 {
                taps.push((ox, oy, wt));
            }
        }
    }
    taps
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn synthetic_burst_preserves_zero_mean_negative_read_noise() {
        let mut cfg = SynthBurstConfig::bayer(64, 64, SynthScene::FlatDark, 8);
        cfg.noise = NoiseModel {
            a: [2e-5; 3],
            b: [2.5e-5; 3], // read sigma = 0.005 (~79 DN around BLACK = 512)
        };
        let burst = generate_burst(&cfg);
        let range = f32::from(WHITE - BLACK);
        let mut sum = 0.0f64;
        let mut neg = 0usize;
        let mut count = 0usize;
        for frame in &burst.frames {
            let Samples::U16(s) = &frame.samples else {
                unreachable!()
            };
            for y in 20..44 {
                for x in 20..44 {
                    let v = (f32::from(s[y * 64 + x]) - f32::from(BLACK)) / range;
                    sum += f64::from(v);
                    if v < 0.0 {
                        neg += 1;
                    }
                    count += 1;
                }
            }
        }
        let mean = sum / count as f64;
        assert!(mean.abs() < 5e-4, "dark patch mean biased: {mean}");
        assert!(
            neg > count * 4 / 10 && neg < count * 6 / 10,
            "expected ~50% negative samples, got {neg} of {count}"
        );
    }

    #[test]
    fn synthetic_xtrans_and_ground_truth_scales_work() {
        let mut cfg = SynthBurstConfig::xtrans(72, 72, SynthScene::Composite, 3);
        cfg.frames[1].shift = (0.5, -0.25);
        cfg.frames[2].exposure = 0.25;
        cfg.frames[2].blur_sigma = 2.0;
        let burst = generate_burst(&cfg);
        assert_eq!(burst.frames.len(), 3);
        assert!(matches!(&burst.frames[0].layout, SensorLayout::Cfa(p) if p.is_xtrans()));
        let gt1 = burst.ground_truth(1.0);
        let gt2 = burst.ground_truth(2.0);
        assert_eq!((gt1.width, gt1.height), (72, 72));
        assert_eq!((gt2.width, gt2.height), (144, 144));
    }
}
