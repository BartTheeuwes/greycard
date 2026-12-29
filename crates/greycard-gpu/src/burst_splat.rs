//! Anisotropic Gaussian kernel splatting on the GPU: the twin of
//! `greycard_core::merge::burst::splat::SplatAccumulator` (`FusionMode::KernelSplat`).
//!
//! Divides the output canvas into horizontal bands so every GPU storage buffer
//! (`num_eff`, `den_pad`, and each band's slice of `kernels`) stays at or below
//! [`MAX_BAND_BYTES`] (64 MiB) and well under the device's
//! `max_storage_buffer_binding_size`. Each [`GpuSplatAccumulator::add_frame`]
//! call uploads only the conservative source and robustness row strips needed
//! by each band and submits one band at a time with at most two bands in
//! flight, avoiding Windows' 2 s TDR timeout and large staging spikes even on
//! 32-45 MP frames and integrated GPUs.
//!
//! [`GpuSplatAccumulator::finish_with_fallback`] reads back one band at a time
//! through reusable `<= 64 MiB` staging buffers, blends sparse motion regions
//! against `ref_rgb` using the CPU reference's smoothstep formula, releases all
//! GPU buffers, and runs the same 256-row banded luminance-guided chroma
//! refinement on the CPU.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::RecvTimeoutError;
use std::time::Instant;

use greycard_core::develop::noise::NoiseModel;
use greycard_core::image::CameraImage;
use greycard_core::merge::burst::align::FrameAlignment;
use greycard_core::merge::burst::prepare::SignedPrepared;
use greycard_core::merge::burst::splat::{KernelField, post_splat_refine};
use greycard_core::merge::{CLIP, Noise};
use rayon::prelude::*;

use crate::plumbing::{STORAGE_BUFFER, STORAGE_BUFFER_READ, groups, layout, pipeline, uniform};
use crate::{Context, Error, MAP_POLL, MAP_WAIT, Result};

/// Maximum size of any single per-band GPU storage buffer (`num_eff`, `den_pad`,
/// or a band's slice of `kernels`). On macOS Metal (Apple Silicon unified
/// memory, no 2 s TDR timeout), 256 MiB keeps 12 MP 1x in 1 band and 48 MP 2x
/// MFSR in 3 bands; other platforms stay at 64 MiB for TDR and staging safety.
#[cfg(target_os = "macos")]
const MAX_BAND_BYTES: u64 = 256 << 20;
#[cfg(not(target_os = "macos"))]
const MAX_BAND_BYTES: u64 = 64 << 20;

/// Persistent VRAM budget for integrated, virtual, or software adapters (3 GiB):
/// comfortably fits 45 MP 1x (~2.2 GiB) and 20 MP 2x MFSR (~2.9 GiB) while
/// declining 129 MP 2x MFSR (~4.7 GiB) cleanly before allocating.
const VRAM_BUDGET_SHARED: u64 = 3 * (1024 << 20);

/// Persistent VRAM budget on Apple Silicon unified memory (8 GiB), allowing
/// 32-45 MP 2x MFSR to execute directly on Metal instead of falling back to CPU.
#[cfg(target_os = "macos")]
const VRAM_BUDGET_APPLE_UNIFIED: u64 = 8 * (1024 << 20);

/// Persistent VRAM budget for discrete GPUs (4 GiB): fits up to 61 MP 1x
/// (~3.0 GiB) and 24 MP 2x MFSR (~3.5 GiB) while declining 129+ MP 2x MFSR
/// cleanly so the caller falls back to the streaming CPU accumulator.
const VRAM_BUDGET_DISCRETE: u64 = 4 * (1024 << 20);

/// 2-D compute workgroup side in `burst_splat.wgsl`.
const GROUP: u32 = 16;

/// Largest repeating CFA tile supported in `Params::cfa_lut` (6x6 X-Trans).
const MAX_CFA_ENTRIES: usize = 36;

/// Shader constants verified at compile time against `greycard-core`.
const _: () = assert!(CLIP == 0.97);
const _: () = assert!(Noise::READ_FLOOR == 1.0 / (16384.0 * 16384.0));

/// Uniform parameters for `burst_splat.wgsl`, matching WGSL layout byte for byte.
#[repr(C)]
#[derive(Clone, Copy, Default, bytemuck::Pod, bytemuck::Zeroable)]
struct Params {
    // 0..16
    out_w: u32,
    band_h: u32,
    band_y0: u32,
    py0_i: i32,
    // 16..32
    src_w: u32,
    src_h: u32,
    src_y0: u32,
    src_strip_h: u32,
    // 32..48
    kern_w: u32,
    kern_h: u32,
    kern_y0: u32,
    kern_strip_h: u32,
    // 48..64
    rob_w: u32,
    rob_h: u32,
    rob_y0: u32,
    rob_strip_h: u32,
    // 64..80
    flow_gw: u32,
    flow_gh: u32,
    has_flow: u32,
    has_rob: u32,
    // 80..96
    input_mode: u32,
    extend_dr: u32,
    cfa_w: u32,
    cfa_h: u32,
    // 96..112
    inv_s: f32,
    py0_f: f32,
    inv_k_bin: f32,
    k_half: f32,
    // 112..128
    inv_r_bin: f32,
    r_half: f32,
    flow_origin_x: f32,
    flow_origin_y: f32,
    // 128..144
    flow_inv_step: f32,
    inv_e: f32,
    frame_weight: f32,
    e2_ref_var: f32,
    // 144..160
    g_dm0: f32,
    g_m1: f32,
    qx_base: f32,
    g_m3: f32,
    // 160..176
    g_dm4: f32,
    qy_base: f32,
    is_darkest: u32,
    has_homography: u32,
    // 176..192
    g_m6: f32,
    g_m7: f32,
    qw_base: f32,
    pad2: u32,
    // 192..208
    noise_a: [f32; 4],
    // 208..224
    noise_b: [f32; 4],
    // 224..240
    four_read_sigma: [f32; 4],
    // 240..384
    cfa_lut: [[u32; 4]; 9],
}

const _: () = assert!(std::mem::size_of::<Params>() == 384);
const _: () = assert!(std::mem::size_of::<Params>().is_multiple_of(16));

/// The op's compute pipeline, lazily built once per [`Context`].
pub(crate) struct Pipelines {
    layout: wgpu::BindGroupLayout,
    splat: wgpu::ComputePipeline,
}

impl Pipelines {
    pub(crate) fn new(device: &wgpu::Device) -> Self {
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("burst_splat"),
            source: wgpu::ShaderSource::Wgsl(include_str!("burst_splat.wgsl").into()),
        });
        let layout = layout(
            device,
            "burst_splat",
            &[
                uniform(false),
                STORAGE_BUFFER,
                STORAGE_BUFFER,
                STORAGE_BUFFER_READ,
                STORAGE_BUFFER_READ,
                STORAGE_BUFFER_READ,
                STORAGE_BUFFER_READ,
            ],
        );
        let pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("burst_splat"),
            bind_group_layouts: &[Some(&layout)],
            ..Default::default()
        });
        Self {
            splat: pipeline(device, &module, &pl, "splat"),
            layout,
        }
    }
}

/// Output and kernel row spans for one horizontal band.
#[derive(Clone, Copy, Debug)]
struct BandPlan {
    y0: usize,
    rows: usize,
    kern_y0: usize,
    kern_rows: usize,
}

/// Persistent GPU storage buffers owned by one output band.
struct Band {
    y0: usize,
    rows: usize,
    kern_y0: usize,
    kern_rows: usize,
    num_eff: wgpu::Buffer,
    den_pad: wgpu::Buffer,
    kernels: wgpu::Buffer,
    uniform: wgpu::Buffer,
}

/// Pre-validated per-band source and robustness row strips for one frame.
#[derive(Clone, Copy)]
struct BandStrips {
    src_y0: usize,
    src_strip_h: usize,
    rob_y0: usize,
    rob_strip_h: usize,
}

/// Banded persistent GPU accumulator matching
/// [`greycard_core::merge::burst::splat::SplatAccumulator`].
pub struct GpuSplatAccumulator {
    pub out_width: usize,
    pub out_height: usize,
    pub ref_width: usize,
    pub ref_height: usize,
    pub scale: f32,
    device: wgpu::Device,
    queue: wgpu::Queue,
    adapter_name: String,
    lost: Arc<AtomicBool>,
    layout: wgpu::BindGroupLayout,
    pipeline: wgpu::ComputePipeline,
    max_binding: u64,
    max_workgroups: u32,
    bands: Vec<Band>,
    kern_width: usize,
    kern_height: usize,
    kern_bin: usize,
    ref_mid_var: f32,
    gains: [f32; 3],
    noise_bal: NoiseModel,
    frames_added: usize,
    vram_bytes: u64,
    scratch_samples: (wgpu::Buffer, u64),
    scratch_rob: (wgpu::Buffer, u64),
    scratch_flow: (wgpu::Buffer, u64),
}

impl Context {
    fn burst_splat_pipelines(&self) -> Result<&Pipelines> {
        crate::build_once(
            &self.burst_splat,
            &self.device,
            "building the burst splat's pipeline",
            || Pipelines::new(&self.device),
        )
    }

    /// Estimated total GPU memory (in bytes) required by a
    /// [`GpuSplatAccumulator`] for the given reference dimensions, scale, and
    /// kernel field dimensions.
    pub fn burst_splat_bytes(
        ref_width: usize,
        ref_height: usize,
        scale: f32,
        kernel_width: usize,
        kernel_height: usize,
    ) -> u64 {
        let out_width = (ref_width as f32 * scale).round().max(0.0) as u64;
        let out_height = (ref_height as f32 * scale).round().max(0.0) as u64;
        // num_eff (16 B) + den_pad (16 B) per output pixel.
        let acc_bytes = out_width.saturating_mul(out_height).saturating_mul(32);
        let kern_bytes = (kernel_width as u64)
            .saturating_mul(kernel_height as u64)
            .saturating_mul(16);
        let working_bytes = (ref_width as u64)
            .saturating_mul(ref_height as u64)
            .saturating_mul(4)
            .min(MAX_BAND_BYTES)
            .saturating_mul(2);
        acc_bytes
            .saturating_add(kern_bytes)
            .saturating_add(working_bytes)
    }

    /// Build a banded persistent [`GpuSplatAccumulator`] on this context's GPU
    /// matching [`greycard_core::merge::burst::splat::SplatAccumulator::new`].
    ///
    /// Returns [`Error::OutOfMemory`] before allocating if the canvas exceeds
    /// the device's VRAM budget (so the caller can fall back cleanly to the CPU
    /// accumulator), or [`Error::Unsupported`] if dimensions or limits cannot
    /// be served on this device.
    #[allow(clippy::too_many_arguments)]
    pub fn burst_splat_accumulator(
        &self,
        ref_width: usize,
        ref_height: usize,
        scale: f32,
        kernels: &KernelField,
        ref_noise: &NoiseModel,
        gains: [f32; 3],
    ) -> Result<GpuSplatAccumulator> {
        self.burst_splat_accumulator_in_bands(
            ref_width, ref_height, scale, kernels, ref_noise, gains, None,
        )
    }

    /// [`Context::burst_splat_accumulator`] with an explicit cap on rows per
    /// output band: for tests that verify multi-band stitching on small frames.
    #[doc(hidden)]
    #[allow(clippy::too_many_arguments)]
    pub fn burst_splat_accumulator_in_bands(
        &self,
        ref_width: usize,
        ref_height: usize,
        scale: f32,
        kernels: &KernelField,
        ref_noise: &NoiseModel,
        gains: [f32; 3],
        band_rows: Option<usize>,
    ) -> Result<GpuSplatAccumulator> {
        let (out_width, out_height) = validate_geometry(ref_width, ref_height, scale, kernels)?;
        // Respect greycard-gpu's shortage tracking and memory test seams.
        self.memory.room(out_width, out_height)?;

        let (plans, total_vram, max_binding, max_workgroups) = plan_for_device(
            &self.device,
            out_width,
            out_height,
            ref_width,
            ref_height,
            scale,
            kernels,
            band_rows,
        )?;
        let pipes = self.burst_splat_pipelines()?;
        build_accumulator(
            self.device.clone(),
            self.queue.clone(),
            self.name.clone(),
            self.lost.clone(),
            pipes.layout.clone(),
            pipes.splat.clone(),
            out_width,
            out_height,
            ref_width,
            ref_height,
            scale,
            kernels,
            ref_noise,
            gains,
            plans,
            total_vram,
            max_binding,
            max_workgroups,
        )
    }
}

impl GpuSplatAccumulator {
    /// Open a lightweight standalone GPU accumulator for headless or background
    /// burst merges without building the rest of [`Context`]'s viewport shaders.
    ///
    /// On Windows when `WGPU_BACKEND` is unset, prefers DX12 alone so wgpu does
    /// not probe legacy Intel Vulkan drivers that crash during enumeration.
    /// Declines software adapters (WARP, lavapipe) unless `software` is true.
    #[allow(clippy::too_many_arguments)]
    pub fn for_export(
        ref_width: usize,
        ref_height: usize,
        scale: f32,
        kernels: &KernelField,
        ref_noise: &NoiseModel,
        gains: [f32; 3],
        software: bool,
    ) -> Result<Self> {
        let (out_width, out_height) = validate_geometry(ref_width, ref_height, scale, kernels)?;
        let adapter = burst_adapter()?;
        let info = adapter.get_info();
        if !crate::takes(info.device_type, software) {
            log::info!(
                "greycard-gpu burst splat: {} declined, a software adapter",
                info.name
            );
            return Err(Error::NoAdapter);
        }
        let (device, queue) = burst_device_on(&adapter)?;
        let lost = Arc::new(AtomicBool::new(false));
        let lost_cb = lost.clone();
        device.set_device_lost_callback(move |reason, message| {
            lost_cb.store(true, Ordering::Release);
            log::warn!("greycard-gpu burst splat: the device was lost ({reason:?}): {message}");
        });

        // Plan bands and verify VRAM budget before compiling the shader so
        // oversized canvases (e.g. 129 MP 2x MFSR) fall back immediately.
        let (plans, total_vram, max_binding, max_workgroups) = plan_for_device(
            &device, out_width, out_height, ref_width, ref_height, scale, kernels, None,
        )?;
        let pipes = scoped_device(
            &device,
            &lost,
            "building the burst splat's pipeline",
            || Ok(Pipelines::new(&device)),
        )?;
        build_accumulator(
            device,
            queue,
            info.name,
            lost,
            pipes.layout,
            pipes.splat,
            out_width,
            out_height,
            ref_width,
            ref_height,
            scale,
            kernels,
            ref_noise,
            gains,
            plans,
            total_vram,
            max_binding,
            max_workgroups,
        )
    }

    /// Name of the GPU adapter executing this accumulator.
    pub fn adapter_name(&self) -> &str {
        &self.adapter_name
    }

    /// Number of frames accumulated with positive weight so far.
    pub fn frames_added(&self) -> usize {
        self.frames_added
    }

    /// Number of horizontal output bands allocated on the GPU.
    pub fn band_count(&self) -> usize {
        self.bands.len()
    }

    /// Estimated peak VRAM held by this accumulator (bytes).
    pub fn vram_bytes(&self) -> u64 {
        self.vram_bytes
    }

    /// Accumulate one [`SignedPrepared`] frame directly from its raw photosites
    /// (2x2 Bayer, 6x6 X-Trans, monochrome, or 3-channel linear) into the
    /// persistent per-band GPU accumulators.
    #[allow(clippy::too_many_arguments)]
    pub fn add_frame(
        &mut self,
        prepared: &SignedPrepared,
        alignment: &FrameAlignment,
        robustness: Option<(&[f32], usize, usize, usize)>,
        exposure: f64,
        frame_weight: f32,
        frame_noise: &NoiseModel,
        extend_dr: bool,
        is_darkest: bool,
    ) -> Result<()> {
        if frame_weight <= 0.0 {
            return Ok(());
        }

        let (sw, sh, channels) = (prepared.width, prepared.height, prepared.channels);
        if sw == 0
            || sh == 0
            || channels == 0
            || prepared.samples.len() < sw.saturating_mul(sh).saturating_mul(channels)
        {
            return Err(Error::Unsupported(format!(
                "invalid prepared frame {sw}x{sh}x{channels} (len {})",
                prepared.samples.len()
            )));
        }

        // Resolve input mode and pack CFA LUT (up to 6x6 = 36 entries).
        let mut cfa_lut = [[0u32; 4]; 9];
        let (input_mode, cfa_w, cfa_h) = if let Some(pattern) = &prepared.pattern {
            let entries = pattern.width.saturating_mul(pattern.height);
            if channels != 1
                || pattern.width == 0
                || pattern.height == 0
                || entries > MAX_CFA_ENTRIES
            {
                return Err(Error::Unsupported(format!(
                    "GPU burst splat does not support {pattern} with {channels} channels"
                )));
            }
            for r in 0..pattern.height {
                for c in 0..pattern.width {
                    let idx = r * pattern.width + c;
                    let ch = pattern.color_at(r, c).rgb_index().unwrap_or(1) as u32;
                    cfa_lut[idx >> 2][idx & 3] = ch;
                }
            }
            (0u32, pattern.width as u32, pattern.height as u32)
        } else if prepared.monochrome {
            if channels != 1 {
                return Err(Error::Unsupported(format!(
                    "monochrome burst frame with {channels} channels"
                )));
            }
            (1u32, 1u32, 1u32)
        } else if channels == 3 {
            (2u32, 1u32, 1u32)
        } else {
            return Err(Error::Unsupported(format!(
                "GPU burst splat does not support {channels}-channel non-CFA frame"
            )));
        };

        // Validate robustness map if provided.
        let (has_rob, rob_slice, rw, rh, r_bin) = match robustness {
            Some((slice, rw, rh, rb)) => {
                if rw == 0 || rh == 0 || rb == 0 || slice.len() < rw.saturating_mul(rh) {
                    return Err(Error::Unsupported(format!(
                        "invalid robustness grid {rw}x{rh} (bin {rb}, len {})",
                        slice.len()
                    )));
                }
                (1u32, Some(slice), rw, rh, rb)
            }
            None => (0u32, None, self.kern_width, self.kern_height, self.kern_bin),
        };

        // Validate optional tile flow grid.
        let valid_flow = alignment.tile_flow.as_ref().filter(|tf| {
            tf.gw > 0
                && tf.gh > 0
                && tf.step.is_finite()
                && tf.step > 0.0
                && tf.flow.len() >= tf.gw.saturating_mul(tf.gh)
        });
        if let Some(tf) = valid_flow {
            let flow_bytes = (tf.gw as u64)
                .saturating_mul(tf.gh as u64)
                .saturating_mul(8);
            if flow_bytes > self.max_binding {
                return Err(Error::Unsupported(format!(
                    "tile flow grid {}x{} ({flow_bytes} bytes) exceeds device binding limit",
                    tf.gw, tf.gh
                )));
            }
        }

        // Validate global transform (or homography) finiteness.
        let has_homography = u32::from(alignment.homography.is_some());
        let hm: [f64; 9] = match &alignment.homography {
            Some(h) => h.m,
            None => {
                let g = alignment.global.m;
                [g[0], g[1], g[2], g[3], g[4], g[5], 0.0, 0.0, 1.0]
            }
        };
        if !hm.iter().all(|v| v.is_finite()) {
            return Err(Error::Unsupported(
                "non-finite global alignment transform".into(),
            ));
        }

        let inv_s = 1.0 / f64::from(self.scale);
        let inv_k_bin = 1.0 / self.kern_bin as f64;
        let k_half = (self.kern_bin - 1) as f64 * 0.5;
        let inv_r_bin = 1.0 / r_bin as f64;
        let r_half = (r_bin - 1) as f64 * 0.5;

        // Pre-compute and validate every band's source and robustness strips
        // before mutating any GPU accumulator band.
        let mut strips = Vec::with_capacity(self.bands.len());
        let mut max_src_bytes = 16u64;
        let mut max_rob_bytes = 16u64;
        let px_min = 0.5 * inv_s - 0.5;
        let px_max = ((self.out_width - 1) as f64 + 0.5) * inv_s - 0.5;
        let max_r_y = ((rh - 1) as f64 - 1e-4).max(0.0);

        for band in &self.bands {
            let py_min = (band.y0 as f64 + 0.5) * inv_s - 0.5;
            let py_max = ((band.y0 + band.rows - 1) as f64 + 0.5) * inv_s - 0.5;

            let mut qy_min = f64::INFINITY;
            let mut qy_max = f64::NEG_INFINITY;
            for (px, py) in [
                (px_min, py_min),
                (px_max, py_min),
                (px_min, py_max),
                (px_max, py_max),
            ] {
                let nw = hm[6] * px + hm[7] * py + hm[8];
                let qy = if nw > 1e-6 {
                    (hm[3] * px + hm[4] * py + hm[5]) / nw
                } else {
                    hm[3] * px + hm[4] * py + hm[5]
                };
                qy_min = qy_min.min(qy);
                qy_max = qy_max.max(qy);
            }

            if let Some(tf) = valid_flow {
                let g0 = ((py_min - tf.origin_y) / tf.step).clamp(0.0, (tf.gh - 1) as f64);
                let g1 = ((py_max - tf.origin_y) / tf.step).clamp(0.0, (tf.gh - 1) as f64);
                let gy_lo = (g0.min(g1).floor() as usize).saturating_sub(1);
                let gy_hi = (g0.max(g1).ceil() as usize + 1).min(tf.gh - 1);
                let mut dqy_min = 0.0f64;
                let mut dqy_max = 0.0f64;
                for row in tf.flow[gy_lo * tf.gw..(gy_hi + 1) * tf.gw].chunks_exact(tf.gw) {
                    for &[fx, fy] in row {
                        if fx.is_finite() && fy.is_finite() {
                            let dqy = hm[3] * f64::from(fx) + hm[4] * f64::from(fy);
                            dqy_min = dqy_min.min(dqy);
                            dqy_max = dqy_max.max(dqy);
                        }
                    }
                }
                qy_min += dqy_min * 1.25;
                qy_max += dqy_max * 1.25;
            }

            // Radius 3 + 2-pixel safety margin for f32 coordinate rounding.
            let sy_lo = (qy_min + 0.5).floor() as isize - 5;
            let sy_hi = (qy_max + 0.5).floor() as isize + 5;
            let (src_y0, src_strip_h) = if sy_hi < 0 || sy_lo >= sh as isize {
                (0, 0)
            } else {
                let y0 = sy_lo.max(0) as usize;
                let y1 = (sy_hi + 1).min(sh as isize) as usize;
                (y0, y1.saturating_sub(y0))
            };

            let src_bytes = (src_strip_h as u64)
                .saturating_mul(sw as u64)
                .saturating_mul(channels as u64)
                .saturating_mul(4);
            if src_bytes > self.max_binding {
                return Err(Error::Unsupported(format!(
                    "burst splat source strip ({src_strip_h} rows, {src_bytes} bytes) exceeds \
                     device storage binding limit ({} bytes)",
                    self.max_binding
                )));
            }
            max_src_bytes = max_src_bytes.max(src_bytes);

            let (rob_y0, rob_strip_h) = if has_rob != 0 {
                let hy_min = (py_min - r_half) * inv_r_bin;
                let hy_max = (py_max - r_half) * inv_r_bin;
                let ry0 = (hy_min.clamp(0.0, max_r_y).floor() as usize).saturating_sub(1);
                let ry1_incl = (hy_max.clamp(0.0, max_r_y).floor() as usize + 2).min(rh - 1);
                let rh_strip = ry1_incl - ry0 + 1;
                let rob_bytes = (rh_strip as u64)
                    .saturating_mul(rw as u64)
                    .saturating_mul(4);
                if rob_bytes > self.max_binding {
                    return Err(Error::Unsupported(format!(
                        "burst splat robustness strip ({rh_strip} rows, {rob_bytes} bytes) \
                         exceeds device storage binding limit ({} bytes)",
                        self.max_binding
                    )));
                }
                max_rob_bytes = max_rob_bytes.max(rob_bytes);
                (ry0, rh_strip)
            } else {
                (0, 1)
            };

            strips.push(BandStrips {
                src_y0,
                src_strip_h,
                rob_y0,
                rob_strip_h,
            });
        }

        let e = exposure.max(1e-6) as f32;
        let inv_e = (1.0 / f64::from(e)) as f32;
        let e2_ref_var = e * e * self.ref_mid_var;
        let noise_a = [frame_noise.a[0], frame_noise.a[1], frame_noise.a[2], 0.0];
        let noise_b = [frame_noise.b[0], frame_noise.b[1], frame_noise.b[2], 0.0];
        let four_read_sigma = [
            4.0 * frame_noise.b[0].max(Noise::READ_FLOOR).sqrt(),
            4.0 * frame_noise.b[1].max(Noise::READ_FLOOR).sqrt(),
            4.0 * frame_noise.b[2].max(Noise::READ_FLOOR).sqrt(),
            0.0,
        ];

        let (has_flow, flow_gw, flow_gh, flow_origin_x, flow_origin_y, flow_inv_step) =
            match valid_flow {
                Some(tf) => (
                    1u32,
                    tf.gw as u32,
                    tf.gh as u32,
                    tf.origin_x as f32,
                    tf.origin_y as f32,
                    (1.0 / tf.step) as f32,
                ),
                None => (0u32, 1u32, 1u32, 0.0f32, 0.0f32, 0.0f32),
            };

        let out_w = self.out_width;
        let kern_w = self.kern_width as u32;
        let kern_h = self.kern_height as u32;
        let gx = groups(out_w as u32, GROUP);
        if gx > self.max_workgroups {
            return Err(Error::Unsupported(format!(
                "burst splat width {out_w} exceeds device compute workgroup limit"
            )));
        }

        let device = &self.device;
        let queue = &self.queue;
        let lost = &self.lost;
        let layout = &self.layout;
        let pipeline = &self.pipeline;
        let bands = &self.bands;
        let scratch_samples = &mut self.scratch_samples;
        let scratch_rob = &mut self.scratch_rob;
        let scratch_flow = &mut self.scratch_flow;

        // When the entire frame's samples and robustness grid fit within
        // `max_binding`, upload them once per frame instead of slicing and
        // re-uploading per band (eliminates redundant PCIe/unified-memory
        // writes and allows batching all bands into one submission on macOS).
        let full_src_bytes = (sh as u64)
            .saturating_mul(sw as u64)
            .saturating_mul(channels as u64)
            .saturating_mul(4);
        let full_rob_bytes = if rob_slice.is_some() {
            (rh as u64).saturating_mul(rw as u64).saturating_mul(4)
        } else {
            16
        };
        let upload_whole_frame =
            full_src_bytes <= self.max_binding && full_rob_bytes <= self.max_binding;
        let alloc_src_bytes = if upload_whole_frame {
            full_src_bytes.max(16)
        } else {
            max_src_bytes
        };
        let alloc_rob_bytes = if upload_whole_frame {
            full_rob_bytes.max(16)
        } else {
            max_rob_bytes
        };
        let batch_all_bands = upload_whole_frame && cfg!(target_os = "macos");

        scoped_device(device, lost, "splatting burst frame", || {
            ensure_storage_buffer(
                device,
                scratch_samples,
                "burst splat samples",
                alloc_src_bytes,
            );
            ensure_storage_buffer(
                device,
                scratch_rob,
                "burst splat robustness",
                alloc_rob_bytes,
            );
            if let Some(tf) = valid_flow {
                let flow_len = tf.gw * tf.gh;
                let flow_bytes = (flow_len * 8) as u64;
                ensure_storage_buffer(device, scratch_flow, "burst splat tile_flow", flow_bytes);
                queue.write_buffer(
                    &scratch_flow.0,
                    0,
                    bytemuck::cast_slice(&tf.flow[..flow_len]),
                );
            }
            if upload_whole_frame {
                let src_len = sw * sh * channels;
                queue.write_buffer(
                    &scratch_samples.0,
                    0,
                    bytemuck::cast_slice(&prepared.samples[..src_len]),
                );
                if let Some(rob) = rob_slice {
                    queue.write_buffer(&scratch_rob.0, 0, bytemuck::cast_slice(&rob[..rw * rh]));
                }
            }

            if batch_all_bands {
                let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
                    label: Some("burst_splat"),
                });
                for band in bands {
                    let py0 = (band.y0 as f64 + 0.5) * inv_s - 0.5;
                    let py0_floor = py0.floor();
                    let py0_i = py0_floor as i32;
                    let py0_f = (py0 - py0_floor) as f32;

                    let params = Params {
                        out_w: out_w as u32,
                        band_h: band.rows as u32,
                        band_y0: band.y0 as u32,
                        py0_i,
                        src_w: sw as u32,
                        src_h: sh as u32,
                        src_y0: 0,
                        src_strip_h: sh as u32,
                        kern_w,
                        kern_h,
                        kern_y0: band.kern_y0 as u32,
                        kern_strip_h: band.kern_rows as u32,
                        rob_w: rw as u32,
                        rob_h: rh as u32,
                        rob_y0: 0,
                        rob_strip_h: if has_rob != 0 { rh as u32 } else { 1 },
                        flow_gw,
                        flow_gh,
                        has_flow,
                        has_rob,
                        input_mode,
                        extend_dr: u32::from(extend_dr),
                        cfa_w,
                        cfa_h,
                        inv_s: inv_s as f32,
                        py0_f,
                        inv_k_bin: inv_k_bin as f32,
                        k_half: k_half as f32,
                        inv_r_bin: inv_r_bin as f32,
                        r_half: r_half as f32,
                        flow_origin_x,
                        flow_origin_y,
                        flow_inv_step,
                        inv_e,
                        frame_weight,
                        e2_ref_var,
                        g_dm0: (hm[0] - 1.0) as f32,
                        g_m1: hm[1] as f32,
                        qx_base: (hm[1] * py0 + hm[2]) as f32,
                        g_m3: hm[3] as f32,
                        g_dm4: (hm[4] - 1.0) as f32,
                        qy_base: ((hm[4] - 1.0) * py0 + hm[5]) as f32,
                        is_darkest: u32::from(is_darkest),
                        has_homography,
                        g_m6: hm[6] as f32,
                        g_m7: hm[7] as f32,
                        qw_base: (hm[7] * py0 + hm[8]) as f32,
                        pad2: 0,
                        noise_a,
                        noise_b,
                        four_read_sigma,
                        cfa_lut,
                    };
                    queue.write_buffer(&band.uniform, 0, bytemuck::bytes_of(&params));

                    let bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
                        label: Some("burst_splat"),
                        layout,
                        entries: &[
                            wgpu::BindGroupEntry {
                                binding: 0,
                                resource: band.uniform.as_entire_binding(),
                            },
                            wgpu::BindGroupEntry {
                                binding: 1,
                                resource: band.num_eff.as_entire_binding(),
                            },
                            wgpu::BindGroupEntry {
                                binding: 2,
                                resource: band.den_pad.as_entire_binding(),
                            },
                            wgpu::BindGroupEntry {
                                binding: 3,
                                resource: band.kernels.as_entire_binding(),
                            },
                            wgpu::BindGroupEntry {
                                binding: 4,
                                resource: scratch_samples.0.as_entire_binding(),
                            },
                            wgpu::BindGroupEntry {
                                binding: 5,
                                resource: scratch_rob.0.as_entire_binding(),
                            },
                            wgpu::BindGroupEntry {
                                binding: 6,
                                resource: scratch_flow.0.as_entire_binding(),
                            },
                        ],
                    });

                    let mut pass = encoder.begin_compute_pass(&Default::default());
                    pass.set_pipeline(pipeline);
                    pass.set_bind_group(0, &bind, &[]);
                    pass.dispatch_workgroups(gx, groups(band.rows as u32, GROUP), 1);
                }
                let sub = queue.submit(Some(encoder.finish()));
                crate::wait_on_until(device, lost, Some(sub))?;
                return Ok(());
            }

            let mut prev_sub: Option<wgpu::SubmissionIndex> = None;

            for (band, strip) in bands.iter().zip(&strips) {
                let (src_y0, src_strip_h, rob_y0, rob_strip_h) = if upload_whole_frame {
                    (0, sh, 0, if has_rob != 0 { rh } else { 1 })
                } else {
                    if strip.src_strip_h > 0 {
                        let s0 = strip.src_y0 * sw * channels;
                        let s1 = (strip.src_y0 + strip.src_strip_h) * sw * channels;
                        queue.write_buffer(
                            &scratch_samples.0,
                            0,
                            bytemuck::cast_slice(&prepared.samples[s0..s1]),
                        );
                    }
                    if let Some(rob) = rob_slice {
                        let r0 = strip.rob_y0 * rw;
                        let r1 = (strip.rob_y0 + strip.rob_strip_h) * rw;
                        queue.write_buffer(&scratch_rob.0, 0, bytemuck::cast_slice(&rob[r0..r1]));
                    }
                    (
                        strip.src_y0,
                        strip.src_strip_h,
                        strip.rob_y0,
                        strip.rob_strip_h,
                    )
                };

                let py0 = (band.y0 as f64 + 0.5) * inv_s - 0.5;
                let py0_floor = py0.floor();
                let py0_i = py0_floor as i32;
                let py0_f = (py0 - py0_floor) as f32;

                let params = Params {
                    out_w: out_w as u32,
                    band_h: band.rows as u32,
                    band_y0: band.y0 as u32,
                    py0_i,
                    src_w: sw as u32,
                    src_h: sh as u32,
                    src_y0: src_y0 as u32,
                    src_strip_h: src_strip_h as u32,
                    kern_w,
                    kern_h,
                    kern_y0: band.kern_y0 as u32,
                    kern_strip_h: band.kern_rows as u32,
                    rob_w: rw as u32,
                    rob_h: rh as u32,
                    rob_y0: rob_y0 as u32,
                    rob_strip_h: rob_strip_h as u32,
                    flow_gw,
                    flow_gh,
                    has_flow,
                    has_rob,
                    input_mode,
                    extend_dr: u32::from(extend_dr),
                    cfa_w,
                    cfa_h,
                    inv_s: inv_s as f32,
                    py0_f,
                    inv_k_bin: inv_k_bin as f32,
                    k_half: k_half as f32,
                    inv_r_bin: inv_r_bin as f32,
                    r_half: r_half as f32,
                    flow_origin_x,
                    flow_origin_y,
                    flow_inv_step,
                    inv_e,
                    frame_weight,
                    e2_ref_var,
                    g_dm0: (hm[0] - 1.0) as f32,
                    g_m1: hm[1] as f32,
                    qx_base: (hm[1] * py0 + hm[2]) as f32,
                    g_m3: hm[3] as f32,
                    g_dm4: (hm[4] - 1.0) as f32,
                    qy_base: ((hm[4] - 1.0) * py0 + hm[5]) as f32,
                    is_darkest: u32::from(is_darkest),
                    has_homography,
                    g_m6: hm[6] as f32,
                    g_m7: hm[7] as f32,
                    qw_base: (hm[7] * py0 + hm[8]) as f32,
                    pad2: 0,
                    noise_a,
                    noise_b,
                    four_read_sigma,
                    cfa_lut,
                };
                queue.write_buffer(&band.uniform, 0, bytemuck::bytes_of(&params));

                let bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("burst_splat"),
                    layout,
                    entries: &[
                        wgpu::BindGroupEntry {
                            binding: 0,
                            resource: band.uniform.as_entire_binding(),
                        },
                        wgpu::BindGroupEntry {
                            binding: 1,
                            resource: band.num_eff.as_entire_binding(),
                        },
                        wgpu::BindGroupEntry {
                            binding: 2,
                            resource: band.den_pad.as_entire_binding(),
                        },
                        wgpu::BindGroupEntry {
                            binding: 3,
                            resource: band.kernels.as_entire_binding(),
                        },
                        wgpu::BindGroupEntry {
                            binding: 4,
                            resource: scratch_samples.0.as_entire_binding(),
                        },
                        wgpu::BindGroupEntry {
                            binding: 5,
                            resource: scratch_rob.0.as_entire_binding(),
                        },
                        wgpu::BindGroupEntry {
                            binding: 6,
                            resource: scratch_flow.0.as_entire_binding(),
                        },
                    ],
                });

                let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
                    label: Some("burst_splat"),
                });
                {
                    let mut pass = encoder.begin_compute_pass(&Default::default());
                    pass.set_pipeline(pipeline);
                    pass.set_bind_group(0, &bind, &[]);
                    pass.dispatch_workgroups(gx, groups(band.rows as u32, GROUP), 1);
                }
                let sub = queue.submit(Some(encoder.finish()));

                // Keep at most two band submissions in flight so staging memory
                // stays bounded and each GPU submission finishes well under TDR.
                if let Some(prev) = prev_sub.replace(sub) {
                    crate::wait_on_until(device, lost, Some(prev))?;
                }
            }

            if let Some(last) = prev_sub {
                crate::wait_on_until(device, lost, Some(last))?;
            }
            Ok(())
        })?;

        self.frames_added += 1;
        Ok(())
    }

    /// Read back accumulated bands, normalize and smoothly blend sparse motion
    /// regions toward `ref_rgb`, drop all GPU buffers, and apply the banded
    /// luminance-guided centroid chroma refinement on the CPU.
    pub fn finish_with_fallback(
        self,
        ref_rgb: &[f32],
        ref_width: usize,
        ref_height: usize,
    ) -> Result<CameraImage> {
        if ref_width == 0
            || ref_height == 0
            || ref_rgb.len() != ref_width.saturating_mul(ref_height).saturating_mul(3)
        {
            return Err(Error::Unsupported(format!(
                "invalid fallback RGB {ref_width}x{ref_height} (len {})",
                ref_rgb.len()
            )));
        }

        let Self {
            out_width: ow,
            out_height: oh,
            scale,
            device,
            queue,
            lost,
            bands,
            gains,
            noise_bal,
            frames_added,
            scratch_samples,
            scratch_rob,
            scratch_flow,
            ..
        } = self;

        // Release working GPU buffers before allocating readback staging.
        drop(scratch_samples);
        drop(scratch_rob);
        drop(scratch_flow);

        let inv_s = 1.0 / f64::from(scale);
        let max_band_rows = bands.iter().map(|b| b.rows).max().unwrap_or(0);
        let stage_bytes = (max_band_rows as u64 * ow as u64 * 16).max(16);
        let mut out = vec![0.0f32; ow * oh * 3];
        let mut eff_count = vec![0.0f32; ow * oh];

        scoped_device(&device, &lost, "reading back burst splat", || {
            use wgpu::BufferUsages as U;
            let stage_num = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("burst splat readback num_eff"),
                size: stage_bytes,
                usage: U::COPY_DST | U::MAP_READ,
                mapped_at_creation: false,
            });
            let stage_den = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("burst splat readback den_pad"),
                size: stage_bytes,
                usage: U::COPY_DST | U::MAP_READ,
                mapped_at_creation: false,
            });

            for band in bands {
                let Band {
                    y0,
                    rows,
                    num_eff,
                    den_pad,
                    kernels,
                    uniform,
                    ..
                } = band;
                drop(kernels);
                drop(uniform);

                let bytes = rows as u64 * ow as u64 * 16;
                let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
                    label: Some("burst splat readback"),
                });
                encoder.copy_buffer_to_buffer(&num_eff, 0, &stage_num, 0, bytes);
                encoder.copy_buffer_to_buffer(&den_pad, 0, &stage_den, 0, bytes);
                let sub = queue.submit(Some(encoder.finish()));

                let slice_num = stage_num.slice(..bytes);
                let slice_den = stage_den.slice(..bytes);
                let (tx_num, rx_num) = std::sync::mpsc::channel();
                let (tx_den, rx_den) = std::sync::mpsc::channel();
                slice_num.map_async(wgpu::MapMode::Read, move |r| {
                    let _ = tx_num.send(r);
                });
                slice_den.map_async(wgpu::MapMode::Read, move |r| {
                    let _ = tx_den.send(r);
                });

                crate::wait_on_until(&device, &lost, Some(sub))?;
                wait_mapped(&device, &lost, &rx_num, slice_num)?;
                wait_mapped(&device, &lost, &rx_den, slice_den)?;

                {
                    let view_num = slice_num
                        .get_mapped_range()
                        .map_err(|e| Error::ReadBack(e.to_string()))?;
                    let view_den = slice_den
                        .get_mapped_range()
                        .map_err(|e| Error::ReadBack(e.to_string()))?;
                    let num_px: &[[f32; 4]] = bytemuck::cast_slice(&view_num);
                    let den_px: &[[f32; 4]] = bytemuck::cast_slice(&view_den);

                    out[y0 * ow * 3..(y0 + rows) * ow * 3]
                        .par_chunks_mut(ow * 3)
                        .zip(eff_count[y0 * ow..(y0 + rows) * ow].par_chunks_mut(ow))
                        .zip(num_px.par_chunks(ow))
                        .zip(den_px.par_chunks(ow))
                        .enumerate()
                        .for_each(|(dy, (((out_row, eff_row), n_row), d_row))| {
                            let oy = y0 + dy;
                            let py = (oy as f64 + 0.5) * inv_s - 0.5;
                            let (out_px, _) = out_row.as_chunks_mut::<3>();
                            for (ox, (((dst, e_slot), n4), d4)) in out_px
                                .iter_mut()
                                .zip(eff_row.iter_mut())
                                .zip(n_row)
                                .zip(d_row)
                                .enumerate()
                            {
                                let eff = n4[3];
                                *e_slot = eff;
                                let mut alpha = ((eff - 1.05) / 0.85).clamp(0.0, 1.0);
                                alpha = alpha * alpha * (3.0 - 2.0 * alpha);

                                let need_ref =
                                    alpha < 0.999 || d4[0] < 1e-5 || d4[1] < 1e-5 || d4[2] < 1e-5;
                                let fallback = if need_ref {
                                    let px = (ox as f64 + 0.5) * inv_s - 0.5;
                                    sample_rgb_bilinear(ref_rgb, ref_width, ref_height, px, py)
                                } else {
                                    [0.0; 3]
                                };
                                if need_ref
                                    && (fallback[0] >= CLIP
                                        || fallback[1] >= CLIP
                                        || fallback[2] >= CLIP)
                                    && d4[0] > 1e-8
                                    && d4[1] > 1e-8
                                    && d4[2] > 1e-8
                                {
                                    alpha = 1.0;
                                }

                                for c in 0..3 {
                                    let d = d4[c];
                                    dst[c] = if d > 1e-8 {
                                        let sp = n4[c] / d;
                                        if alpha >= 0.999 {
                                            sp
                                        } else {
                                            alpha * sp + (1.0 - alpha) * fallback[c]
                                        }
                                    } else {
                                        fallback[c]
                                    };
                                }
                            }
                        });
                }

                stage_num.unmap();
                stage_den.unmap();
                drop(num_eff);
                drop(den_pad);
            }
            Ok(())
        })?;

        if frames_added > 1 && ow >= 3 && oh >= 3 {
            post_splat_refine(
                &mut out,
                &eff_count,
                ow,
                oh,
                scale,
                gains,
                &noise_bal,
                frames_added,
            );
        }

        CameraImage::from_data(ow, oh, out).map_err(|e| Error::ReadBack(e.to_string()))
    }
}

// ------------------------------------------------------------------ helpers

/// Pick a GPU adapter for burst splatting. On Windows when `WGPU_BACKEND` is
/// unset, restricts enumeration to DX12 so wgpu never loads legacy Intel
/// Vulkan ICDs that crash the process before DX12 is tried.
pub(crate) fn burst_adapter() -> Result<wgpu::Adapter> {
    let win_dx12_default =
        cfg!(target_os = "windows") && std::env::var_os("WGPU_BACKEND").is_none();
    let instance = if win_dx12_default {
        crate::instance_on(wgpu::Backends::DX12)
    } else {
        crate::instance()
    };
    if let Ok(name) = std::env::var(crate::WGPU_ADAPTER_NAME) {
        let name = name.to_lowercase();
        let backends = if win_dx12_default {
            wgpu::Backends::DX12
        } else {
            wgpu::Backends::all()
        };
        return pollster::block_on(instance.enumerate_adapters(backends))
            .into_iter()
            .find(|a| a.get_info().name.to_lowercase().contains(&name))
            .ok_or(Error::NoAdapter);
    }
    pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
        power_preference:
            wgpu::PowerPreference::from_env().unwrap_or(wgpu::PowerPreference::HighPerformance),
        ..Default::default()
    }))
    .map_err(|_| Error::NoAdapter)
}

/// Request a device for standalone burst splatting, raising storage and buffer
/// limits up to 1 GiB when the adapter supports it (e.g. Apple Silicon Metal)
/// so whole-frame uploads and larger bands avoid unnecessary splitting.
pub(crate) fn burst_device_on(adapter: &wgpu::Adapter) -> Result<(wgpu::Device, wgpu::Queue)> {
    const CAP_BYTES: u64 = 1024 << 20;
    let supported = adapter.limits();
    let mut limits = wgpu::Limits::default();
    limits.max_storage_buffer_binding_size = limits
        .max_storage_buffer_binding_size
        .max(supported.max_storage_buffer_binding_size.min(CAP_BYTES));
    limits.max_buffer_size = limits
        .max_buffer_size
        .max(supported.max_buffer_size.min(CAP_BYTES));
    pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
        label: Some("greycard-gpu burst splat"),
        required_limits: limits,
        ..Default::default()
    }))
    .map_err(|e| Error::Device(e.to_string()))
}

fn validate_geometry(
    ref_width: usize,
    ref_height: usize,
    scale: f32,
    kernels: &KernelField,
) -> Result<(usize, usize)> {
    if ref_width == 0 || ref_height == 0 || !scale.is_finite() || scale <= 0.0 {
        return Err(Error::Unsupported(format!(
            "invalid burst splat geometry {ref_width}x{ref_height} at scale {scale}"
        )));
    }
    if kernels.width == 0
        || kernels.height == 0
        || kernels.bin == 0
        || kernels.inv_cov.len() < kernels.width.saturating_mul(kernels.height)
    {
        return Err(Error::Unsupported(format!(
            "invalid kernel field {}x{} (bin {}, len {})",
            kernels.width,
            kernels.height,
            kernels.bin,
            kernels.inv_cov.len()
        )));
    }
    let out_width = (ref_width as f32 * scale).round() as usize;
    let out_height = (ref_height as f32 * scale).round() as usize;
    if out_width == 0 || out_height == 0 {
        return Err(Error::Unsupported(format!(
            "degenerate burst splat output {out_width}x{out_height}"
        )));
    }
    Ok((out_width, out_height))
}

#[allow(clippy::too_many_arguments)]
fn plan_for_device(
    device: &wgpu::Device,
    out_width: usize,
    out_height: usize,
    ref_width: usize,
    ref_height: usize,
    scale: f32,
    kernels: &KernelField,
    band_rows: Option<usize>,
) -> Result<(Vec<BandPlan>, u64, u64, u32)> {
    let limits = device.limits();
    let max_binding = limits
        .max_storage_buffer_binding_size
        .min(limits.max_buffer_size);
    let max_workgroups = limits.max_compute_workgroups_per_dimension;
    let (plans, total_vram) = plan_bands(
        out_width,
        out_height,
        ref_width,
        ref_height,
        scale,
        kernels.width,
        kernels.height,
        kernels.bin,
        max_binding,
        max_workgroups,
        band_rows,
    )?;
    let budget = vram_budget_for(device.adapter_info().device_type);
    check_vram_budget(out_width, out_height, total_vram, budget)?;
    Ok((plans, total_vram, max_binding, max_workgroups))
}

#[allow(clippy::too_many_arguments)]
fn build_accumulator(
    device: wgpu::Device,
    queue: wgpu::Queue,
    adapter_name: String,
    lost: Arc<AtomicBool>,
    layout: wgpu::BindGroupLayout,
    pipeline: wgpu::ComputePipeline,
    out_width: usize,
    out_height: usize,
    ref_width: usize,
    ref_height: usize,
    scale: f32,
    kernels: &KernelField,
    ref_noise: &NoiseModel,
    gains: [f32; 3],
    plans: Vec<BandPlan>,
    total_vram: u64,
    max_binding: u64,
    max_workgroups: u32,
) -> Result<GpuSplatAccumulator> {
    let (bands, scratch_samples, scratch_rob, scratch_flow) =
        scoped_device(&device, &lost, "allocating burst splat buffers", || {
            use wgpu::BufferUsages as U;

            let max_k_elems = plans
                .iter()
                .map(|p| p.kern_rows * kernels.width)
                .max()
                .unwrap_or(0);
            let mut pack = vec![[0.0f32; 4]; max_k_elems];
            let mut bands = Vec::with_capacity(plans.len());
            let mut prev_sub: Option<wgpu::SubmissionIndex> = None;

            for plan in &plans {
                let out_bytes = (plan.rows as u64 * out_width as u64 * 16).max(16);
                let kern_bytes = (plan.kern_rows as u64 * kernels.width as u64 * 16).max(16);

                let num_eff = device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some("burst splat num_eff"),
                    size: out_bytes,
                    usage: U::STORAGE | U::COPY_SRC,
                    mapped_at_creation: false,
                });
                let den_pad = device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some("burst splat den_pad"),
                    size: out_bytes,
                    usage: U::STORAGE | U::COPY_SRC,
                    mapped_at_creation: false,
                });
                let kern_buf = device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some("burst splat kernels"),
                    size: kern_bytes,
                    usage: U::STORAGE | U::COPY_DST,
                    mapped_at_creation: false,
                });
                let uniform = device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some("burst splat params"),
                    size: std::mem::size_of::<Params>() as u64,
                    usage: U::UNIFORM | U::COPY_DST,
                    mapped_at_creation: false,
                });

                // Pack inverse-covariance `[a, b, c]` plus precomputed tight
                // bounding radii `(rx << 4) | ry` into `w` in parallel so the
                // GPU shader avoids per-pixel `sqrt`/`ceil` divisions.
                let k_start = plan.kern_y0 * kernels.width;
                let k_end = (plan.kern_y0 + plan.kern_rows) * kernels.width;
                let k_len = k_end - k_start;
                pack[..k_len]
                    .par_iter_mut()
                    .zip(kernels.inv_cov[k_start..k_end].par_iter())
                    .for_each(|(dst, &[a, b, c])| {
                        let det = a * c - b * b;
                        let (rx, ry) = if det > 1e-12 {
                            let rx = (16.0 * c / det).max(0.0).sqrt().ceil().clamp(1.0, 3.0) as u32;
                            let ry = (16.0 * a / det).max(0.0).sqrt().ceil().clamp(1.0, 3.0) as u32;
                            (rx, ry)
                        } else {
                            (3u32, 3u32)
                        };
                        *dst = [a, b, c, f32::from_bits((rx << 4) | ry)];
                    });
                queue.write_buffer(&kern_buf, 0, bytemuck::cast_slice(&pack[..k_len]));
                if !cfg!(target_os = "macos") {
                    let sub = queue.submit(std::iter::empty());
                    if let Some(prev) = prev_sub.replace(sub) {
                        crate::wait_on_until(&device, &lost, Some(prev))?;
                    }
                }

                bands.push(Band {
                    y0: plan.y0,
                    rows: plan.rows,
                    kern_y0: plan.kern_y0,
                    kern_rows: plan.kern_rows,
                    num_eff,
                    den_pad,
                    kernels: kern_buf,
                    uniform,
                });
            }
            if cfg!(target_os = "macos") {
                let sub = queue.submit(std::iter::empty());
                crate::wait_on_until(&device, &lost, Some(sub))?;
            } else if let Some(last) = prev_sub {
                crate::wait_on_until(&device, &lost, Some(last))?;
            }

            let dummy = |label: &str| {
                (
                    device.create_buffer(&wgpu::BufferDescriptor {
                        label: Some(label),
                        size: 16,
                        usage: U::STORAGE | U::COPY_DST,
                        mapped_at_creation: false,
                    }),
                    16u64,
                )
            };
            let scratch_samples = dummy("burst splat samples");
            let scratch_rob = dummy("burst splat robustness");
            let scratch_flow = dummy("burst splat tile_flow");

            Ok((bands, scratch_samples, scratch_rob, scratch_flow))
        })?;

    let ref_mid_var = ref_noise.variance(1, 0.18).max(Noise::READ_FLOOR);

    Ok(GpuSplatAccumulator {
        out_width,
        out_height,
        ref_width,
        ref_height,
        scale,
        device,
        queue,
        adapter_name,
        lost,
        layout,
        pipeline,
        max_binding,
        max_workgroups,
        bands,
        kern_width: kernels.width,
        kern_height: kernels.height,
        kern_bin: kernels.bin,
        ref_mid_var,
        gains,
        noise_bal: ref_noise.after_gains(gains),
        frames_added: 0,
        vram_bytes: total_vram,
        scratch_samples,
        scratch_rob,
        scratch_flow,
    })
}

fn vram_budget_for(device_type: wgpu::DeviceType) -> u64 {
    match device_type {
        wgpu::DeviceType::DiscreteGpu => VRAM_BUDGET_DISCRETE,
        #[cfg(target_os = "macos")]
        wgpu::DeviceType::IntegratedGpu => VRAM_BUDGET_APPLE_UNIFIED,
        _ => VRAM_BUDGET_SHARED,
    }
}

fn check_vram_budget(
    out_width: usize,
    out_height: usize,
    total_vram: u64,
    budget: u64,
) -> Result<()> {
    if total_vram > budget {
        let need_mib = total_vram.div_ceil(1 << 20);
        let budget_mib = budget >> 20;
        return Err(Error::OutOfMemory {
            what: "allocating burst splat buffers",
            error: format!(
                "{out_width}x{out_height} needs ~{need_mib} MiB, exceeding the {budget_mib} MiB \
                 GPU burst splat budget"
            ),
        });
    }
    Ok(())
}

/// Partition `out_height` into horizontal bands so every band's `num_eff`,
/// `den_pad`, and `kernels` storage buffer stays `<= min(64 MiB, max_binding / 2)`.
#[allow(clippy::too_many_arguments)]
fn plan_bands(
    out_width: usize,
    out_height: usize,
    ref_width: usize,
    ref_height: usize,
    scale: f32,
    kern_width: usize,
    kern_height: usize,
    kern_bin: usize,
    max_binding: u64,
    max_workgroups: u32,
    band_rows_override: Option<usize>,
) -> Result<(Vec<BandPlan>, u64)> {
    let max_band_bytes = MAX_BAND_BYTES.min(max_binding / 2);
    let out_row_bytes = (out_width as u64).saturating_mul(16);
    let kern_row_bytes = (kern_width as u64).saturating_mul(16);
    if out_row_bytes == 0 || kern_row_bytes == 0 {
        return Err(Error::Unsupported("zero-width burst splat band".into()));
    }

    let out_fit = max_band_bytes / out_row_bytes;
    let kern_fit_rows = max_band_bytes / kern_row_bytes;
    if out_fit == 0 || kern_fit_rows == 0 {
        return Err(Error::Unsupported(format!(
            "burst splat row ({out_width} out px, {kern_width} kernel px) exceeds band buffer cap \
             ({max_band_bytes} bytes)"
        )));
    }
    let kern_fit_out = if kern_fit_rows >= kern_height as u64 {
        out_height as u64
    } else {
        let usable = kern_fit_rows.saturating_sub(3).max(1);
        (usable as f64 * f64::from(scale) * kern_bin as f64)
            .floor()
            .max(1.0) as u64
    };
    let wg_fit = u64::from(max_workgroups).saturating_mul(u64::from(GROUP));

    let mut rows_per_band = out_fit.min(kern_fit_out).min(wg_fit).min(out_height as u64) as usize;
    if let Some(cap) = band_rows_override {
        rows_per_band = rows_per_band.min(cap.max(1));
    } else if rows_per_band < out_height && rows_per_band >= GROUP as usize {
        rows_per_band = (rows_per_band / GROUP as usize) * GROUP as usize;
    }
    rows_per_band = rows_per_band.max(1);

    let inv_s = 1.0 / f64::from(scale);
    let inv_k_bin = 1.0 / kern_bin as f64;
    let k_half = (kern_bin - 1) as f64 * 0.5;

    let mut plans = Vec::with_capacity(out_height.div_ceil(rows_per_band));
    let mut total_kern_bytes = 0u64;
    let mut y0 = 0usize;
    while y0 < out_height {
        let rows = rows_per_band.min(out_height - y0);
        let py_top = (y0 as f64 + 0.5) * inv_s - 0.5;
        let py_bot = ((y0 + rows - 1) as f64 + 0.5) * inv_s - 0.5;
        let ky_top = (py_top - k_half) * inv_k_bin;
        let ky_bot = (py_bot - k_half) * inv_k_bin;
        let kern_y0 = (ky_top.floor() as isize - 1).clamp(0, kern_height as isize - 1) as usize;
        let kern_y1_incl = (ky_bot.ceil() as isize + 1).clamp(0, kern_height as isize - 1) as usize;
        let kern_rows = kern_y1_incl - kern_y0 + 1;

        let out_bytes = (rows as u64).saturating_mul(out_row_bytes);
        let kern_bytes = (kern_rows as u64).saturating_mul(kern_row_bytes);
        if out_bytes > max_binding || kern_bytes > max_binding {
            return Err(Error::Unsupported(format!(
                "burst splat band ({rows} out rows, {kern_rows} kernel rows) exceeds device \
                 storage binding limit ({max_binding} bytes)"
            )));
        }
        total_kern_bytes = total_kern_bytes.saturating_add(kern_bytes);
        plans.push(BandPlan {
            y0,
            rows,
            kern_y0,
            kern_rows,
        });
        y0 += rows;
    }

    let acc_bytes = (out_width as u64)
        .saturating_mul(out_height as u64)
        .saturating_mul(32);
    let working_bytes = (ref_width as u64)
        .saturating_mul(ref_height as u64)
        .saturating_mul(4)
        .min(max_band_bytes)
        .saturating_mul(2);
    let total_vram = acc_bytes
        .saturating_add(total_kern_bytes)
        .saturating_add(working_bytes);

    Ok((plans, total_vram))
}

fn ensure_storage_buffer(
    device: &wgpu::Device,
    slot: &mut (wgpu::Buffer, u64),
    label: &str,
    needed: u64,
) {
    let target = needed.max(16);
    if slot.1 < target {
        slot.0 = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some(label),
            size: target,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        slot.1 = target;
    }
}

/// Run `f` under `wgpu` validation/OOM/internal error scopes on a cloned
/// device/lost pair, mirroring [`Context::scoped`].
pub(crate) fn scoped_device<T>(
    device: &wgpu::Device,
    lost: &AtomicBool,
    what: &'static str,
    f: impl FnOnce() -> Result<T>,
) -> Result<T> {
    if lost.load(Ordering::Acquire) {
        return Err(Error::Lost(format!("lost before {what}")));
    }
    let out = match crate::scoped(device, what, f) {
        Err(e @ (Error::Gpu { what, .. } | Error::OutOfMemory { what, .. })) => {
            match crate::wait_on(device, lost) {
                Err(Error::Lost(why)) => Err(Error::Lost(format!("{what}: {why}"))),
                _ => Err(e),
            }
        }
        out => out,
    };
    if matches!(out, Err(Error::Lost(_))) {
        lost.store(true, Ordering::Release);
    }
    out
}

/// Wait for a staging buffer's `map_async` callback to land (including the
/// issue-694 dropped-callback check when sharing a device with the window).
pub(crate) fn wait_mapped(
    device: &wgpu::Device,
    lost: &AtomicBool,
    rx: &std::sync::mpsc::Receiver<std::result::Result<(), wgpu::BufferAsyncError>>,
    slice: wgpu::BufferSlice<'_>,
) -> Result<()> {
    if let Ok(status) = rx.try_recv() {
        return status.map_err(|e| Error::ReadBack(e.to_string()));
    }
    let deadline = Instant::now() + MAP_WAIT;
    loop {
        crate::wait_on(device, lost)?;
        let left = deadline.saturating_duration_since(Instant::now());
        match rx.recv_timeout(left.min(MAP_POLL)) {
            Ok(status) => return status.map_err(|e| Error::ReadBack(e.to_string())),
            Err(RecvTimeoutError::Disconnected) => break,
            Err(RecvTimeoutError::Timeout) => {}
        }
        if left.is_zero() {
            break;
        }
    }
    match slice.get_mapped_range() {
        Ok(view) => {
            drop(view);
            log::info!("a burst splat map callback never came, its buffer mapped: read");
            Ok(())
        }
        Err(_) => Err(Error::ReadBack("the map callback never came".into())),
    }
}

#[inline]
fn sample_rgb_bilinear(rgb: &[f32], w: usize, h: usize, px: f64, py: f64) -> [f32; 3] {
    let x = px.clamp(0.0, ((w - 1) as f64 - 1e-4).max(0.0));
    let y = py.clamp(0.0, ((h - 1) as f64 - 1e-4).max(0.0));
    let x0 = x.floor() as usize;
    let y0 = y.floor() as usize;
    let x1 = (x0 + 1).min(w - 1);
    let y1 = (y0 + 1).min(h - 1);
    let ax = (x - x0 as f64) as f32;
    let ay = (y - y0 as f64) as f32;
    let i00 = (y0 * w + x0) * 3;
    let i10 = (y0 * w + x1) * 3;
    let i01 = (y1 * w + x0) * 3;
    let i11 = (y1 * w + x1) * 3;
    std::array::from_fn(|c| {
        let v0 = rgb[i00 + c] * (1.0 - ax) + rgb[i10 + c] * ax;
        let v1 = rgb[i01 + c] * (1.0 - ax) + rgb[i11 + c] * ax;
        v0 * (1.0 - ay) + v1 * ay
    })
}

#[cfg(test)]
mod tests {
    use std::mem::{offset_of, size_of};

    use greycard_core::color::monochrome_white_balance;
    use greycard_core::merge::burst::splat::{
        KernelParams, SplatAccumulator, estimate_kernels_full,
    };
    use greycard_core::merge::burst::tileflow::TileFlowField;
    use greycard_core::raw::CfaPattern;
    use greycard_core::register::Transform;

    use super::*;

    fn context() -> Option<Context> {
        let open = || -> Result<Context> {
            let adapter = burst_adapter()?;
            let info = adapter.get_info();
            let (device, queue) = burst_device_on(&adapter)?;
            let ctx = Context::build(device, queue, info)?;
            ctx.watch_loss();
            Ok(ctx)
        };
        match open() {
            Ok(c) => Some(c),
            Err(e) => {
                assert!(
                    std::env::var_os("GREYCARD_REQUIRE_GPU").is_none_or(|v| v.is_empty()),
                    "the GPU burst splat has nothing to run on ({e}) and GREYCARD_REQUIRE_GPU is \
                     set"
                );
                eprintln!("SKIPPED: the GPU burst splat has nothing to run on ({e})");
                None
            }
        }
    }

    /// Continuous deterministic RGB test scene with sharp diagonal edges,
    /// fine sinusoidal detail, clipped highlight patch, and dark shadow patch.
    fn eval_test_scene(x: f64, y: f64, w: f64, h: f64) -> [f32; 3] {
        let u = x / w;
        let v = y / h;
        // Bright highlight patch near top-right to exercise CLIP downweight.
        if u > 0.72 && u < 0.88 && v > 0.12 && v < 0.28 {
            return [1.0, 1.0, 0.99];
        }
        // Dark shadow patch near bottom-left to exercise negative read noise
        // and the `4 * read_sigma` shadow noise floor in `extend_dr`.
        if u > 0.10 && u < 0.28 && v > 0.70 && v < 0.88 {
            return [0.002, 0.003, 0.001];
        }
        let diag = (x * 0.45 + y * 0.30).sin();
        let edge = if (x - 0.5 * w) * 0.7 + (y - 0.5 * h) * 0.4 > 0.0 {
            0.22
        } else {
            0.0
        };
        let r = (0.12 + 0.35 * u + 0.12 * diag + edge) as f32;
        let g = (0.14 + 0.30 * v + 0.14 * (x * 0.35 - y * 0.50).cos() + edge) as f32;
        let b = (0.16 + 0.25 * (1.0 - u * v) + 0.10 * diag + edge) as f32;
        [r, g, b]
    }

    /// Deterministic hash noise in `[-1, 1]` for reproducible signed shadow noise.
    fn hash_noise(x: usize, y: usize, seed: u64) -> f32 {
        let mut h = (x as u64)
            .wrapping_mul(0x9E37_79B9_7F4A_7C15)
            .wrapping_add((y as u64).wrapping_mul(0xBF58_476D_1CE4_E5B9))
            .wrapping_add(seed.wrapping_mul(0x94D0_49BB_1331_11EB));
        h ^= h >> 30;
        h = h.wrapping_mul(0xBF58_476D_1CE4_E5B9);
        h ^= h >> 27;
        h = h.wrapping_mul(0x94D0_49BB_1331_11EB);
        h ^= h >> 31;
        ((h >> 40) as f32 / (1u32 << 24) as f32) * 2.0 - 1.0
    }

    fn make_ref_rgb(w: usize, h: usize) -> Vec<f32> {
        let mut rgb = Vec::with_capacity(w * h * 3);
        for y in 0..h {
            for x in 0..w {
                rgb.extend_from_slice(&eval_test_scene(x as f64, y as f64, w as f64, h as f64));
            }
        }
        rgb
    }

    #[allow(clippy::too_many_arguments)]
    fn make_cfa_prepared(
        w: usize,
        h: usize,
        pattern: CfaPattern,
        transform: &Transform,
        exposure: f64,
        gains: [f32; 3],
        noise: NoiseModel,
        seed: u64,
        inject_nan: bool,
    ) -> SignedPrepared {
        let inv = transform.inverse().expect("invertible test transform");
        let mut samples = vec![0.0f32; w * h];
        for y in 0..h {
            for x in 0..w {
                let (rx, ry) = inv.apply(x as f64, y as f64);
                let rgb = eval_test_scene(rx, ry, w as f64, h as f64);
                let c = pattern.color_at(y, x).rgb_index().unwrap_or(1);
                let val = (rgb[c] * exposure as f32 + 0.004 * hash_noise(x, y, seed)).min(1.0);
                samples[y * w + x] = val;
            }
        }
        if inject_nan && w > 10 && h > 10 {
            samples[7 * w + 9] = f32::NAN;
        }
        SignedPrepared {
            samples,
            width: w,
            height: h,
            channels: 1,
            pattern: Some(pattern),
            gains,
            white_balance: monochrome_white_balance().expect("white balance"),
            noise,
            monochrome: false,
            ca_stats: None,
        }
    }

    fn make_tile_flow(w: usize, h: usize, amp: f32) -> TileFlowField {
        let step = 16.0;
        let gw = (w / 16).max(2);
        let gh = (h / 16).max(2);
        let mut flow = Vec::with_capacity(gw * gh);
        for gy in 0..gh {
            for gx in 0..gw {
                let fx = amp * (gx as f32 * 0.7 + gy as f32 * 0.4).sin();
                let fy = amp * (gx as f32 * 0.5 - gy as f32 * 0.8).cos();
                flow.push([fx, fy]);
            }
        }
        TileFlowField {
            flow,
            confidence: vec![1.0; gw * gh],
            gw,
            gh,
            origin_x: 7.5,
            origin_y: 7.5,
            step,
        }
    }

    fn make_robustness(rw: usize, rh: usize) -> Vec<f32> {
        let mut rob = vec![1.0f32; rw * rh];
        for y in 0..rh {
            for x in 0..rw {
                // Smooth mover cutout in the middle where robustness drops to 0.
                let dx = (x as f32 - rw as f32 * 0.42) / (rw as f32 * 0.14).max(1.0);
                let dy = (y as f32 - rh as f32 * 0.55) / (rh as f32 * 0.14).max(1.0);
                let d2 = dx * dx + dy * dy;
                rob[y * rw + x] = if d2 < 0.5 {
                    0.0
                } else if d2 < 1.5 {
                    d2 - 0.5
                } else {
                    1.0
                };
            }
        }
        rob
    }

    fn max_abs_diff(a: &CameraImage, b: &CameraImage) -> (f32, usize) {
        assert_eq!((a.width, a.height), (b.width, b.height));
        assert_eq!(a.data.len(), b.data.len());
        let mut worst = 0.0f32;
        let mut at = 0usize;
        for (i, (&va, &vb)) in a.data.iter().zip(&b.data).enumerate() {
            assert!(
                va.is_finite() && vb.is_finite(),
                "non-finite sample at {i}: cpu={va}, gpu={vb}"
            );
            let d = (va - vb).abs();
            if d > worst {
                worst = d;
                at = i;
            }
        }
        (worst, at)
    }

    /// The shader parses and validates without a GPU device.
    #[test]
    fn the_shader_parses_and_validates() {
        let source = include_str!("burst_splat.wgsl");
        let module = naga::front::wgsl::parse_str(source)
            .unwrap_or_else(|e| panic!("burst_splat.wgsl:\n{}", e.emit_to_string(source)));
        naga::valid::Validator::new(
            naga::valid::ValidationFlags::all(),
            naga::valid::Capabilities::all(),
        )
        .validate(&module)
        .unwrap_or_else(|e| panic!("burst_splat.wgsl: {e:?}"));
    }

    /// Every uniform field sits at the exact offset WGSL expects.
    #[test]
    fn the_params_are_laid_out_as_the_shader_reads_them() {
        assert_eq!(size_of::<Params>(), 384);
        assert!(size_of::<Params>().is_multiple_of(16));
        assert_eq!(offset_of!(Params, out_w), 0);
        assert_eq!(offset_of!(Params, band_h), 4);
        assert_eq!(offset_of!(Params, band_y0), 8);
        assert_eq!(offset_of!(Params, py0_i), 12);
        assert_eq!(offset_of!(Params, src_w), 16);
        assert_eq!(offset_of!(Params, src_h), 20);
        assert_eq!(offset_of!(Params, src_y0), 24);
        assert_eq!(offset_of!(Params, src_strip_h), 28);
        assert_eq!(offset_of!(Params, kern_w), 32);
        assert_eq!(offset_of!(Params, kern_h), 36);
        assert_eq!(offset_of!(Params, kern_y0), 40);
        assert_eq!(offset_of!(Params, kern_strip_h), 44);
        assert_eq!(offset_of!(Params, rob_w), 48);
        assert_eq!(offset_of!(Params, rob_h), 52);
        assert_eq!(offset_of!(Params, rob_y0), 56);
        assert_eq!(offset_of!(Params, rob_strip_h), 60);
        assert_eq!(offset_of!(Params, flow_gw), 64);
        assert_eq!(offset_of!(Params, flow_gh), 68);
        assert_eq!(offset_of!(Params, has_flow), 72);
        assert_eq!(offset_of!(Params, has_rob), 76);
        assert_eq!(offset_of!(Params, input_mode), 80);
        assert_eq!(offset_of!(Params, extend_dr), 84);
        assert_eq!(offset_of!(Params, cfa_w), 88);
        assert_eq!(offset_of!(Params, cfa_h), 92);
        assert_eq!(offset_of!(Params, inv_s), 96);
        assert_eq!(offset_of!(Params, py0_f), 100);
        assert_eq!(offset_of!(Params, inv_k_bin), 104);
        assert_eq!(offset_of!(Params, k_half), 108);
        assert_eq!(offset_of!(Params, inv_r_bin), 112);
        assert_eq!(offset_of!(Params, r_half), 116);
        assert_eq!(offset_of!(Params, flow_origin_x), 120);
        assert_eq!(offset_of!(Params, flow_origin_y), 124);
        assert_eq!(offset_of!(Params, flow_inv_step), 128);
        assert_eq!(offset_of!(Params, inv_e), 132);
        assert_eq!(offset_of!(Params, frame_weight), 136);
        assert_eq!(offset_of!(Params, e2_ref_var), 140);
        assert_eq!(offset_of!(Params, g_dm0), 144);
        assert_eq!(offset_of!(Params, g_m1), 148);
        assert_eq!(offset_of!(Params, qx_base), 152);
        assert_eq!(offset_of!(Params, g_m3), 156);
        assert_eq!(offset_of!(Params, g_dm4), 160);
        assert_eq!(offset_of!(Params, qy_base), 164);
        assert_eq!(offset_of!(Params, is_darkest), 168);
        assert_eq!(offset_of!(Params, has_homography), 172);
        assert_eq!(offset_of!(Params, g_m6), 176);
        assert_eq!(offset_of!(Params, g_m7), 180);
        assert_eq!(offset_of!(Params, qw_base), 184);
        assert_eq!(offset_of!(Params, pad2), 188);
        assert_eq!(offset_of!(Params, noise_a), 192);
        assert_eq!(offset_of!(Params, noise_b), 208);
        assert_eq!(offset_of!(Params, four_read_sigma), 224);
        assert_eq!(offset_of!(Params, cfa_lut), 240);
    }

    /// Band planning keeps every buffer `<= 64 MiB`, fits 45 MP 1x, and
    /// declines 129 MP 2x MFSR with [`Error::OutOfMemory`] before allocating.
    #[test]
    fn vram_budget_fits_45mp_1x_and_declines_129mp_2x() {
        let max_binding = 128 << 20;
        let (plans_45, vram_45) = plan_bands(
            8192,
            5464,
            8192,
            5464,
            1.0,
            8192,
            5464,
            1,
            max_binding,
            65535,
            None,
        )
        .expect("45 MP 1x plans");
        assert!(plans_45.len() > 1);
        for p in &plans_45 {
            assert!(p.rows as u64 * 8192 * 16 <= MAX_BAND_BYTES);
            assert!(p.kern_rows as u64 * 8192 * 16 <= MAX_BAND_BYTES);
        }
        assert!(check_vram_budget(8192, 5464, vram_45, VRAM_BUDGET_SHARED).is_ok());

        // 32 MP sensor (6960 x 4640) at 2x MFSR = 13920 x 9280 (~129 MP).
        let (_plans_129, vram_129) = plan_bands(
            13920,
            9280,
            6960,
            4640,
            2.0,
            6960,
            4640,
            1,
            max_binding,
            65535,
            None,
        )
        .expect("129 MP 2x plans");
        assert!(matches!(
            check_vram_budget(13920, 9280, vram_129, VRAM_BUDGET_DISCRETE),
            Err(Error::OutOfMemory { .. })
        ));
    }

    /// 2x2 Bayer 1x with global similarity transform, local TileFlow,
    /// spatially varying robustness (including mover cutout), and forced
    /// multi-band splitting (`band_rows = Some(16)`).
    #[test]
    fn bayer_1x_homography_tileflow_robustness_multiband_matches_cpu() {
        let Some(ctx) = context() else { return };
        let (w, h) = (96, 80);
        let gains = [2.0, 1.0, 1.5];
        let noise = NoiseModel {
            a: [2e-5, 1.5e-5, 2.5e-5],
            b: [4e-6, 3e-6, 5e-6],
        };
        let ref_rgb = make_ref_rgb(w, h);
        let kernels = estimate_kernels_full(
            &ref_rgb,
            w,
            h,
            &noise,
            gains,
            4,
            1.0,
            KernelParams::default(),
        );

        let mut cpu = SplatAccumulator::new(w, h, 1.0, kernels.clone(), &noise, gains);
        let mut gpu = ctx
            .burst_splat_accumulator_in_bands(w, h, 1.0, &kernels, &noise, gains, Some(16))
            .expect("GPU burst splat accumulator");
        assert_eq!(gpu.band_count(), 5);

        let about = [(w as f64 - 1.0) * 0.5, (h as f64 - 1.0) * 0.5];
        let specs = [
            (Transform::IDENTITY, None, None, 1.0f32, 1u64, false),
            (
                Transform::similarity(1.005, 0.012, about, [1.35, -0.75]),
                Some(make_tile_flow(w, h, 0.45)),
                Some(make_robustness(w / 2, h / 2)),
                1.0f32,
                2u64,
                true,
            ),
            (
                Transform::similarity(0.996, -0.009, about, [-0.85, 1.25]),
                Some(make_tile_flow(w, h, 0.35)),
                Some(make_robustness(w / 2, h / 2)),
                0.85f32,
                3u64,
                false,
            ),
            (
                Transform::translation(0.45, 0.55),
                None,
                Some(make_robustness(w / 2, h / 2)),
                0.70f32,
                4u64,
                false,
            ),
        ];

        for (global, flow, rob, weight, seed, inject_nan) in &specs {
            let prep = make_cfa_prepared(
                w,
                h,
                CfaPattern::rggb(),
                global,
                1.0,
                gains,
                noise,
                *seed,
                *inject_nan,
            );
            let align = FrameAlignment {
                global: *global,
                homography: None,
                tile_flow: flow.clone(),
                corner_motion: 2.0,
                residual: 0.01,
                accepted: true,
            };
            let rob_arg = rob.as_deref().map(|s| (s, w / 2, h / 2, 2));
            cpu.add_frame(&prep, &align, rob_arg, 1.0, *weight, &noise, false, false);
            gpu.add_frame(&prep, &align, rob_arg, 1.0, *weight, &noise, false, false)
                .expect("GPU add_frame");
        }

        let cpu_img = cpu.finish_with_fallback(&ref_rgb, w, h);
        let gpu_img = gpu
            .finish_with_fallback(&ref_rgb, w, h)
            .expect("GPU finish_with_fallback");
        let (worst, at) = max_abs_diff(&cpu_img, &gpu_img);
        assert!(
            worst < 5e-4,
            "Bayer 1x parity failed: worst={worst:.2e} at index {at} (cpu={}, gpu={})",
            cpu_img.data[at],
            gpu_img.data[at]
        );
    }

    /// 2x2 Bayer 2x MFSR with `extend_dr = true`, multi-exposure bracket,
    /// varying per-frame noise models, and multi-band splitting.
    #[test]
    fn bayer_2x_mfsr_extend_dr_matches_cpu() {
        let Some(ctx) = context() else { return };
        let (w, h) = (64, 48);
        let scale = 2.0f32;
        let gains = [1.8, 1.0, 1.6];
        let ref_noise = NoiseModel {
            a: [3e-5, 2e-5, 3.5e-5],
            b: [8e-6, 6e-6, 9e-6],
        };
        let ref_rgb = make_ref_rgb(w, h);
        let kernels = estimate_kernels_full(
            &ref_rgb,
            w,
            h,
            &ref_noise,
            gains,
            4,
            scale,
            KernelParams::default(),
        );

        let mut cpu = SplatAccumulator::new(w, h, scale, kernels.clone(), &ref_noise, gains);
        let mut gpu = ctx
            .burst_splat_accumulator_in_bands(w, h, scale, &kernels, &ref_noise, gains, Some(20))
            .expect("GPU 2x accumulator");
        assert!(gpu.band_count() > 1);

        let frames = [
            (Transform::IDENTITY, 1.0f64, 1.0f32, 10u64),
            (Transform::translation(0.5, 0.25), 0.25f64, 1.0f32, 11u64),
            (Transform::translation(-0.25, 0.5), 2.0f64, 0.9f32, 12u64),
            (Transform::translation(0.25, -0.5), 0.5f64, 1.0f32, 13u64),
        ];

        for (i, (global, exposure, weight, seed)) in frames.iter().enumerate() {
            let iso = if i == 1 { 2.0f32 } else { 1.0f32 };
            let fnoise = NoiseModel {
                a: ref_noise.a.map(|v| v * iso),
                b: ref_noise.b.map(|v| v * iso * iso),
            };
            let prep = make_cfa_prepared(
                w,
                h,
                CfaPattern::rggb(),
                global,
                *exposure,
                gains,
                fnoise,
                *seed,
                false,
            );
            let align = FrameAlignment {
                global: *global,
                homography: None,
                tile_flow: None,
                corner_motion: 0.6,
                residual: 0.01,
                accepted: true,
            };
            let rob_vec = if i == 0 {
                None
            } else {
                Some(make_robustness(w / 2, h / 2))
            };
            let rob_arg = rob_vec.as_deref().map(|s| (s, w / 2, h / 2, 2));
            let is_darkest = i == 1;
            cpu.add_frame(
                &prep, &align, rob_arg, *exposure, *weight, &fnoise, true, is_darkest,
            );
            gpu.add_frame(
                &prep, &align, rob_arg, *exposure, *weight, &fnoise, true, is_darkest,
            )
            .expect("GPU 2x add_frame");
        }

        let cpu_img = cpu.finish_with_fallback(&ref_rgb, w, h);
        let gpu_img = gpu
            .finish_with_fallback(&ref_rgb, w, h)
            .expect("GPU 2x finish_with_fallback");
        let (worst, at) = max_abs_diff(&cpu_img, &gpu_img);
        assert!(
            worst < 5e-4,
            "Bayer 2x extend_dr parity failed: worst={worst:.2e} at index {at} (cpu={}, gpu={})",
            cpu_img.data[at],
            gpu_img.data[at]
        );
    }

    /// 6x6 X-Trans 1x with non-multiple-of-6 band height (`Some(13)`) to prove
    /// global CFA phase indexing across horizontal band and source strip cuts.
    #[test]
    fn xtrans_1x_matches_cpu() {
        let Some(ctx) = context() else { return };
        let (w, h) = (72, 60);
        let gains = [1.9, 1.0, 1.7];
        let noise = NoiseModel {
            a: [2e-5; 3],
            b: [4e-6; 3],
        };
        let ref_rgb = make_ref_rgb(w, h);
        let kernels = estimate_kernels_full(
            &ref_rgb,
            w,
            h,
            &noise,
            gains,
            4,
            1.0,
            KernelParams::default(),
        );

        let mut cpu = SplatAccumulator::new(w, h, 1.0, kernels.clone(), &noise, gains);
        let mut gpu = ctx
            .burst_splat_accumulator_in_bands(w, h, 1.0, &kernels, &noise, gains, Some(13))
            .expect("GPU X-Trans accumulator");
        assert!(gpu.band_count() > 1);

        let about = [(w as f64 - 1.0) * 0.5, (h as f64 - 1.0) * 0.5];
        let transforms = [
            Transform::IDENTITY,
            Transform::similarity(1.003, 0.01, about, [1.4, -1.1]),
            Transform::similarity(0.997, -0.008, about, [-1.2, 0.8]),
            Transform::translation(0.35, 0.65),
        ];

        for (i, global) in transforms.iter().enumerate() {
            let prep = make_cfa_prepared(
                w,
                h,
                CfaPattern::xtrans(),
                global,
                1.0,
                gains,
                noise,
                20 + i as u64,
                false,
            );
            let align = FrameAlignment {
                global: *global,
                homography: None,
                tile_flow: (i == 1).then(|| make_tile_flow(w, h, 0.4)),
                corner_motion: 1.5,
                residual: 0.01,
                accepted: true,
            };
            let rob_vec = (i > 0).then(|| make_robustness(w / 3, h / 3));
            let rob_arg = rob_vec.as_deref().map(|s| (s, w / 3, h / 3, 3));
            cpu.add_frame(&prep, &align, rob_arg, 1.0, 1.0, &noise, false, false);
            gpu.add_frame(&prep, &align, rob_arg, 1.0, 1.0, &noise, false, false)
                .expect("GPU X-Trans add_frame");
        }

        let cpu_img = cpu.finish_with_fallback(&ref_rgb, w, h);
        let gpu_img = gpu
            .finish_with_fallback(&ref_rgb, w, h)
            .expect("GPU X-Trans finish_with_fallback");
        let (worst, at) = max_abs_diff(&cpu_img, &gpu_img);
        assert!(
            worst < 5e-4,
            "X-Trans 1x parity failed: worst={worst:.2e} at index {at} (cpu={}, gpu={})",
            cpu_img.data[at],
            gpu_img.data[at]
        );
    }

    /// Monochrome and 3-channel linear RGB inputs match the CPU reference.
    #[test]
    fn monochrome_and_linear_rgb_match_cpu() {
        let Some(ctx) = context() else { return };
        let (w, h) = (48, 40);
        let gains = [1.0, 1.0, 1.0];
        let noise = NoiseModel {
            a: [2e-5; 3],
            b: [4e-6; 3],
        };
        let ref_rgb = make_ref_rgb(w, h);
        let kernels = estimate_kernels_full(
            &ref_rgb,
            w,
            h,
            &noise,
            gains,
            3,
            1.0,
            KernelParams::default(),
        );

        for is_mono in [true, false] {
            let mut cpu = SplatAccumulator::new(w, h, 1.0, kernels.clone(), &noise, gains);
            let mut gpu = ctx
                .burst_splat_accumulator_in_bands(w, h, 1.0, &kernels, &noise, gains, Some(11))
                .expect("GPU accumulator");

            for (i, shift) in [(0.0, 0.0), (0.7, -0.4), (-0.5, 0.8)].iter().enumerate() {
                let global = Transform::translation(shift.0, shift.1);
                let inv = global.inverse().unwrap();
                let (channels, samples) = if is_mono {
                    let mut s = vec![0.0f32; w * h];
                    for y in 0..h {
                        for x in 0..w {
                            let (rx, ry) = inv.apply(x as f64, y as f64);
                            let rgb = eval_test_scene(rx, ry, w as f64, h as f64);
                            s[y * w + x] = (0.25 * rgb[0] + 0.5 * rgb[1] + 0.25 * rgb[2]).min(1.0);
                        }
                    }
                    if i == 1 {
                        s[5 * w + 7] = f32::NAN;
                    }
                    (1, s)
                } else {
                    let mut s = Vec::with_capacity(w * h * 3);
                    for y in 0..h {
                        for x in 0..w {
                            let (rx, ry) = inv.apply(x as f64, y as f64);
                            let rgb = eval_test_scene(rx, ry, w as f64, h as f64);
                            s.extend_from_slice(&rgb);
                        }
                    }
                    if i == 1 {
                        s[(5 * w + 7) * 3 + 1] = f32::NAN;
                    }
                    (3, s)
                };

                let prep = SignedPrepared {
                    samples,
                    width: w,
                    height: h,
                    channels,
                    pattern: None,
                    gains,
                    white_balance: monochrome_white_balance().expect("white balance"),
                    noise,
                    monochrome: is_mono,
                    ca_stats: None,
                };
                let align = FrameAlignment {
                    global,
                    homography: None,
                    tile_flow: None,
                    corner_motion: 1.0,
                    residual: 0.01,
                    accepted: true,
                };
                cpu.add_frame(&prep, &align, None, 1.0, 1.0, &noise, false, false);
                gpu.add_frame(&prep, &align, None, 1.0, 1.0, &noise, false, false)
                    .expect("GPU add_frame");
            }

            let cpu_img = cpu.finish_with_fallback(&ref_rgb, w, h);
            let gpu_img = gpu
                .finish_with_fallback(&ref_rgb, w, h)
                .expect("GPU finish_with_fallback");
            let (worst, at) = max_abs_diff(&cpu_img, &gpu_img);
            assert!(
                worst < 5e-4,
                "is_mono={is_mono} parity failed: worst={worst:.2e} at index {at} (cpu={}, gpu={})",
                cpu_img.data[at],
                gpu_img.data[at]
            );
        }
    }

    /// Standalone `GpuSplatAccumulator::for_export` opens a lightweight device
    /// (DX12 on Windows when `WGPU_BACKEND` is unset) and matches CPU parity.
    #[test]
    fn standalone_for_export_matches_cpu() {
        let (w, h) = (48, 36);
        let gains = [1.9, 1.0, 1.5];
        let noise = NoiseModel {
            a: [2e-5; 3],
            b: [4e-6; 3],
        };
        let ref_rgb = make_ref_rgb(w, h);
        let kernels = estimate_kernels_full(
            &ref_rgb,
            w,
            h,
            &noise,
            gains,
            3,
            1.0,
            KernelParams::default(),
        );
        let mut gpu =
            match GpuSplatAccumulator::for_export(w, h, 1.0, &kernels, &noise, gains, true) {
                Ok(acc) => acc,
                Err(Error::NoAdapter) => return,
                Err(e) => panic!("GpuSplatAccumulator::for_export failed: {e}"),
            };
        assert!(!gpu.adapter_name().is_empty());

        let mut cpu = SplatAccumulator::new(w, h, 1.0, kernels, &noise, gains);
        for (i, shift) in [(0.0, 0.0), (0.6, -0.35), (-0.4, 0.55)].iter().enumerate() {
            let global = Transform::translation(shift.0, shift.1);
            let prep = make_cfa_prepared(
                w,
                h,
                CfaPattern::rggb(),
                &global,
                1.0,
                gains,
                noise,
                40 + i as u64,
                false,
            );
            let align = FrameAlignment {
                global,
                homography: None,
                tile_flow: None,
                corner_motion: 0.7,
                residual: 0.01,
                accepted: true,
            };
            cpu.add_frame(&prep, &align, None, 1.0, 1.0, &noise, false, false);
            gpu.add_frame(&prep, &align, None, 1.0, 1.0, &noise, false, false)
                .expect("for_export add_frame");
        }
        let cpu_img = cpu.finish_with_fallback(&ref_rgb, w, h);
        let gpu_img = gpu
            .finish_with_fallback(&ref_rgb, w, h)
            .expect("for_export finish");
        let (worst, at) = max_abs_diff(&cpu_img, &gpu_img);
        assert!(
            worst < 5e-4,
            "for_export parity failed: worst={worst:.2e} at {at} (cpu={}, gpu={})",
            cpu_img.data[at],
            gpu_img.data[at]
        );
    }
}
