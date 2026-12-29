//! Local sub-pixel tile alignment (`AlignmentMode::TileFlow`) on the GPU:
//! the device twin of `greycard_core::merge::burst::tileflow`.
//!
//! Uploads the reference variance-stabilized box pyramid, per-tile `f64`
//! inverse Lucas-Kanade normal matrices, and raw tile confidence once per burst
//! (rebuilding only on HDR frames whose exposure differs from the cached slot).
//! Each alternate frame uploads only its 1-channel binned luminance plane,
//! runs the entire coarse-to-fine block match, IC-LK refinement, pre/post
//! `Global` vs. `TileFlow` arbitration, and normalized-convolution
//! regularization in a single command encoder submission, and reads back only
//! the compact tile grid (`flow` + `confidence`).

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use greycard_core::develop::noise::NoiseModel;
use greycard_core::merge::burst::prepare::{
    BinnedPlane, raw_to_bin_homography, raw_to_bin_transform,
};
use greycard_core::merge::burst::tileflow::{
    TileFlowField, TileFlowParams, TileFlowRef, compute_conf_raw, luma_vst_noise,
};
use greycard_core::merge::{KNEE, LOW};
use greycard_core::register::{Homography, Transform};
use rayon::prelude::*;

use crate::burst_splat::{burst_adapter, burst_device_on, scoped_device, wait_mapped};
use crate::plumbing::{STORAGE_BUFFER, STORAGE_BUFFER_READ, groups, layout, pipeline, uniform};
use crate::{Context, Error, Result};

/// 2-D compute workgroup side for pixel/tile grid passes.
const GROUP_2D: u32 = 16;

/// Maximum integer block-matching search radius supported by `bm_costs[289]`
/// (`(2 * 8 + 1)^2 = 289`).
const MAX_SEARCH_RADIUS: isize = 8;

/// Maximum number of dynamic-uniform slots needed by a single frame.
/// (1 VST + 1 warp + up to 7 box downsamples + up to 8*(upsample+bm+median) +
/// 1 LK + 2 arb + 7 reg = 42; 64 gives generous headroom.)
const MAX_UNIFORM_SLOTS: usize = 64;

/// Shared 128-byte uniform block read by every pass in `burst_tileflow.wgsl`.
#[repr(C)]
#[derive(Clone, Copy, Default, bytemuck::Pod, bytemuck::Zeroable)]
struct Uniforms {
    u0: [u32; 4],
    u1: [u32; 4],
    u2: [u32; 4],
    f0: [f32; 4],
    m0: [f32; 4],
    m1: [f32; 4],
    m2: [f32; 4],
    f1: [f32; 4],
}

const _: () = assert!(std::mem::size_of::<Uniforms>() == 128);

/// Packed per-tile inverse 3x3 Lucas-Kanade normal matrix rows 0..2 plus a
/// valid flag, matching `struct LkTile` in `burst_tileflow.wgsl`.
#[repr(C)]
#[derive(Clone, Copy, Default, bytemuck::Pod, bytemuck::Zeroable)]
struct LkTilePacked {
    m0: [f32; 4],
    m1: [f32; 4],
}

const _: () = assert!(std::mem::size_of::<LkTilePacked>() == 32);

/// All compute pipelines for `burst_tileflow.wgsl`, built once per device.
#[derive(Clone)]
pub(crate) struct Pipelines {
    vst_layout: wgpu::BindGroupLayout,
    warp_layout: wgpu::BindGroupLayout,
    two_buf_layout: wgpu::BindGroupLayout,
    bm_layout: wgpu::BindGroupLayout,
    lk_layout: wgpu::BindGroupLayout,
    arb_layout: wgpu::BindGroupLayout,
    reg_layout: wgpu::BindGroupLayout,
    nconv_layout: wgpu::BindGroupLayout,
    alt_vst_inplace: wgpu::ComputePipeline,
    lanczos3_warp: wgpu::ComputePipeline,
    box_downsample: wgpu::ComputePipeline,
    upsample_flow: wgpu::ComputePipeline,
    block_match: wgpu::ComputePipeline,
    block_match_fine: wgpu::ComputePipeline,
    median_filter_flow: wgpu::ComputePipeline,
    lk_refine: wgpu::ComputePipeline,
    arbitrate_global: wgpu::ComputePipeline,
    reg_mag_prior: wgpu::ComputePipeline,
    reg_outlier_damp: wgpu::ComputePipeline,
    reg_blend: wgpu::ComputePipeline,
    nconv_h: wgpu::ComputePipeline,
    nconv_v: wgpu::ComputePipeline,
}

impl Pipelines {
    pub(crate) fn new(device: &wgpu::Device) -> Self {
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("burst_tileflow"),
            source: wgpu::ShaderSource::Wgsl(include_str!("burst_tileflow.wgsl").into()),
        });

        let make_pl = |label: &str, bgl: &wgpu::BindGroupLayout| {
            device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some(label),
                bind_group_layouts: &[Some(bgl)],
                ..Default::default()
            })
        };

        let vst_layout = layout(device, "tf_vst", &[uniform(true), STORAGE_BUFFER]);
        let warp_layout = layout(
            device,
            "tf_warp",
            &[
                uniform(true),
                STORAGE_BUFFER_READ,
                STORAGE_BUFFER_READ,
                STORAGE_BUFFER,
            ],
        );
        let two_buf_layout = layout(
            device,
            "tf_two_buf",
            &[uniform(true), STORAGE_BUFFER_READ, STORAGE_BUFFER],
        );
        let bm_layout = layout(
            device,
            "tf_bm",
            &[
                uniform(true),
                STORAGE_BUFFER_READ,
                STORAGE_BUFFER_READ,
                STORAGE_BUFFER_READ,
                STORAGE_BUFFER_READ,
                STORAGE_BUFFER,
            ],
        );
        let lk_layout = layout(
            device,
            "tf_lk",
            &[
                uniform(true),
                STORAGE_BUFFER_READ,
                STORAGE_BUFFER_READ,
                STORAGE_BUFFER_READ,
                STORAGE_BUFFER_READ,
                STORAGE_BUFFER_READ,
                STORAGE_BUFFER,
            ],
        );
        let arb_layout = layout(
            device,
            "tf_arb",
            &[
                uniform(true),
                STORAGE_BUFFER_READ,
                STORAGE_BUFFER_READ,
                STORAGE_BUFFER_READ,
                STORAGE_BUFFER,
                STORAGE_BUFFER,
            ],
        );
        let reg_layout = layout(
            device,
            "tf_reg",
            &[
                uniform(true),
                STORAGE_BUFFER_READ,
                STORAGE_BUFFER_READ,
                STORAGE_BUFFER_READ,
                STORAGE_BUFFER,
                STORAGE_BUFFER,
            ],
        );
        let nconv_layout = layout(
            device,
            "tf_nconv",
            &[
                uniform(true),
                STORAGE_BUFFER_READ,
                STORAGE_BUFFER_READ,
                STORAGE_BUFFER,
                STORAGE_BUFFER,
            ],
        );

        let pl_vst = make_pl("tf_vst", &vst_layout);
        let pl_warp = make_pl("tf_warp", &warp_layout);
        let pl_two = make_pl("tf_two_buf", &two_buf_layout);
        let pl_bm = make_pl("tf_bm", &bm_layout);
        let pl_lk = make_pl("tf_lk", &lk_layout);
        let pl_arb = make_pl("tf_arb", &arb_layout);
        let pl_reg = make_pl("tf_reg", &reg_layout);
        let pl_nc = make_pl("tf_nconv", &nconv_layout);

        Self {
            alt_vst_inplace: pipeline(device, &module, &pl_vst, "alt_vst_inplace"),
            lanczos3_warp: pipeline(device, &module, &pl_warp, "lanczos3_warp"),
            box_downsample: pipeline(device, &module, &pl_two, "box_downsample"),
            upsample_flow: pipeline(device, &module, &pl_two, "upsample_flow"),
            block_match: pipeline(device, &module, &pl_bm, "block_match"),
            block_match_fine: pipeline(device, &module, &pl_bm, "block_match_fine"),
            median_filter_flow: pipeline(device, &module, &pl_two, "median_filter_flow"),
            lk_refine: pipeline(device, &module, &pl_lk, "lk_refine"),
            arbitrate_global: pipeline(device, &module, &pl_arb, "arbitrate_global"),
            reg_mag_prior: pipeline(device, &module, &pl_reg, "reg_mag_prior"),
            reg_outlier_damp: pipeline(device, &module, &pl_reg, "reg_outlier_damp"),
            reg_blend: pipeline(device, &module, &pl_reg, "reg_blend"),
            nconv_h: pipeline(device, &module, &pl_nc, "nconv_h"),
            nconv_v: pipeline(device, &module, &pl_nc, "nconv_v"),
            vst_layout,
            warp_layout,
            two_buf_layout,
            bm_layout,
            lk_layout,
            arb_layout,
            reg_layout,
            nconv_layout,
        }
    }
}

/// Persistent GPU session for estimating local tile flow across all alternate
/// frames of one burst against a cached reference frame.
pub struct GpuTileFlow {
    device: wgpu::Device,
    queue: wgpu::Queue,
    adapter_name: String,
    lost: Arc<AtomicBool>,
    pipes: Pipelines,
    bw: usize,
    bh: usize,
    bin: usize,
    tile_size: usize,
    step: usize,
    gw: usize,
    gh: usize,
    params: TileFlowParams,
    uniform_stride: u32,
    vram_bytes: u64,
    // Exposure/noise key currently uploaded into `ref_pyr`, `lk_tiles_buf`, `conf_raw_buf`.
    uploaded_exposure: f64,
    uploaded_a_luma: f32,
    uploaded_b_luma: f32,
    uploaded_vst_var: f32,
    // Persistent reference pyramid & tile metadata.
    ref_pyr: Vec<(usize, usize, wgpu::Buffer)>,
    lk_tiles_buf: wgpu::Buffer,
    conf_raw_buf: wgpu::Buffer,
    // Reusable per-frame scratch buffers.
    alt_luma_buf: wgpu::Buffer,
    alt_pyr: Vec<(usize, usize, wgpu::Buffer)>,
    flow_a: wgpu::Buffer,
    flow_b: wgpu::Buffer,
    flow_c: wgpu::Buffer,
    conf_work: wgpu::Buffer,
    conf_reg: wgpu::Buffer,
    nconv_tmp: wgpu::Buffer,
    uniform_buf: wgpu::Buffer,
    stage_flow: wgpu::Buffer,
    stage_conf: wgpu::Buffer,
}

impl Context {
    fn burst_tileflow_pipelines(&self) -> Result<&Pipelines> {
        crate::build_once(
            &self.burst_tileflow,
            &self.device,
            "building the burst tileflow pipelines",
            || Pipelines::new(&self.device),
        )
    }

    /// Build a persistent [`GpuTileFlow`] session on this context's GPU from a
    /// precomputed [`TileFlowRef`].
    pub fn burst_tile_flow(
        &self,
        cached: &TileFlowRef,
        params: TileFlowParams,
    ) -> Result<GpuTileFlow> {
        let pipes = self.burst_tileflow_pipelines()?.clone();
        build_session(
            self.device.clone(),
            self.queue.clone(),
            self.name.clone(),
            self.lost.clone(),
            pipes,
            cached,
            params,
        )
    }
}

impl GpuTileFlow {
    /// Open a lightweight standalone GPU tile-flow session without compiling
    /// viewport shaders, using the same DX12-safe adapter selection as
    /// [`GpuSplatAccumulator::for_export`].
    pub fn for_export(
        cached: &TileFlowRef,
        params: TileFlowParams,
        software: bool,
    ) -> Result<Self> {
        let adapter = burst_adapter()?;
        let info = adapter.get_info();
        if !crate::takes(info.device_type, software) {
            log::info!(
                "greycard-gpu burst tileflow: {} declined, a software adapter",
                info.name
            );
            return Err(Error::NoAdapter);
        }
        let (device, queue) = burst_device_on(&adapter)?;
        let lost = Arc::new(AtomicBool::new(false));
        let lost_cb = lost.clone();
        device.set_device_lost_callback(move |reason, message| {
            lost_cb.store(true, Ordering::Release);
            log::warn!("greycard-gpu burst tileflow: the device was lost ({reason:?}): {message}");
        });
        let pipes = scoped_device(
            &device,
            &lost,
            "building the burst tileflow pipelines",
            || Ok(Pipelines::new(&device)),
        )?;
        build_session(device, queue, info.name, lost, pipes, cached, params)
    }

    /// Name of the GPU adapter executing this session.
    pub fn adapter_name(&self) -> &str {
        &self.adapter_name
    }

    /// Estimated total GPU memory held by this session (bytes).
    pub fn vram_bytes(&self) -> u64 {
        self.vram_bytes
    }

    /// Estimate the local residual [`TileFlowField`] for one alternate frame
    /// against `cached` / `ref_bin`, matching
    /// [`greycard_core::merge::burst::tileflow::estimate_tile_flow_with_ref_optional_homography`].
    #[allow(clippy::too_many_arguments)]
    pub fn estimate(
        &mut self,
        cached: &TileFlowRef,
        ref_bin: &BinnedPlane,
        alt_bin: &BinnedPlane,
        global: &Transform,
        global_homography: Option<&Homography>,
        exposure: f64,
        noise: &NoiseModel,
        gains: [f32; 3],
    ) -> Result<TileFlowField> {
        if (ref_bin.width, ref_bin.height) != (self.bw, self.bh)
            || (alt_bin.width, alt_bin.height) != (self.bw, self.bh)
            || ref_bin.bin != self.bin
            || alt_bin.luma.len() < self.bw * self.bh
        {
            return Err(Error::Unsupported(format!(
                "GpuTileFlow geometry mismatch: session {}x{} (bin {}), got ref {}x{} / alt {}x{}",
                self.bw,
                self.bh,
                self.bin,
                ref_bin.width,
                ref_bin.height,
                alt_bin.width,
                alt_bin.height
            )));
        }

        // Ensure the GPU holds the reference pyramid, LK inverse matrices, and
        // `conf_raw` matching `(exposure, noise, gains)`. For uniform bursts
        // (`exposure == 1.0`) this is a no-op after construction.
        self.ensure_ref_uploaded(cached, ref_bin, exposure, noise, gains)?;

        let a_luma = self.uploaded_a_luma;
        let b_luma = self.uploaded_b_luma;
        let vst_var = self.uploaded_vst_var;
        let e = exposure.max(1e-6) as f32;
        let hi = KNEE * (1.0 / e).min(1.0);
        let lo = (LOW * (1.0 / e).max(1.0)).min(hi * 0.5);
        let use_vst = u32::from(a_luma > 1e-10);
        let vst_offset = if a_luma > 1e-10 {
            (b_luma / a_luma).max(1e-6)
        } else {
            0.0
        };

        // Pre-compute binned global transform / homography in f64 with
        // `dm0 = m0 - 1.0`, `dm4 = m4 - 1.0` for full f32 coordinate precision.
        let (has_homography, m0, m1, m2) = if let Some(h) = global_homography {
            let hb = raw_to_bin_homography(h, self.bin);
            if !hb.m.iter().all(|v| v.is_finite()) {
                return Err(Error::Unsupported("non-finite binned homography".into()));
            }
            (
                1u32,
                [
                    (hb.m[0] - 1.0) as f32,
                    hb.m[1] as f32,
                    hb.m[2] as f32,
                    hb.m[3] as f32,
                ],
                [
                    (hb.m[4] - 1.0) as f32,
                    hb.m[5] as f32,
                    hb.m[6] as f32,
                    hb.m[7] as f32,
                ],
                [hb.m[8] as f32, 0.0, 0.0, 0.0],
            )
        } else {
            let tb = raw_to_bin_transform(global, self.bin);
            if !tb.m.iter().all(|v| v.is_finite()) {
                return Err(Error::Unsupported("non-finite binned transform".into()));
            }
            (
                0u32,
                [
                    (tb.m[0] - 1.0) as f32,
                    tb.m[1] as f32,
                    tb.m[2] as f32,
                    tb.m[3] as f32,
                ],
                [(tb.m[4] - 1.0) as f32, tb.m[5] as f32, 0.0, 0.0],
                [1.0, 0.0, 0.0, 0.0],
            )
        };

        let levels = self.ref_pyr.len();
        let t = self.tile_size;
        let step = self.step;
        let stride = self.uniform_stride as usize;
        let mut uniform_stage = vec![0u8; MAX_UNIFORM_SLOTS * stride];
        let mut slot_idx = 0usize;
        let mut push_uniform = |u: Uniforms| -> u32 {
            assert!(slot_idx < MAX_UNIFORM_SLOTS, "exceeded MAX_UNIFORM_SLOTS");
            let off = slot_idx * stride;
            uniform_stage[off..off + std::mem::size_of::<Uniforms>()]
                .copy_from_slice(bytemuck::bytes_of(&u));
            slot_idx += 1;
            off as u32
        };

        // 1. Uniforms for VST + Lanczos-3 warp + box pyramid.
        let off_vst = push_uniform(Uniforms {
            u0: [self.bw as u32, self.bh as u32, 0, 0],
            u1: [0, 0, 0, use_vst],
            f0: [1.0 / e, lo, hi, vst_offset],
            ..Default::default()
        });
        let off_warp = push_uniform(Uniforms {
            u0: [self.bw as u32, self.bh as u32, 0, 0],
            u1: [0, 0, has_homography, 0],
            m0,
            m1,
            m2,
            ..Default::default()
        });
        let mut off_downs = Vec::with_capacity(levels.saturating_sub(1));
        for lvl in 1..levels {
            let (pw, _, _) = self.alt_pyr[lvl - 1];
            let (nw, nh, _) = self.alt_pyr[lvl];
            off_downs.push(push_uniform(Uniforms {
                u0: [nw as u32, nh as u32, pw as u32, 0],
                ..Default::default()
            }));
        }

        // 2. Plan coarse-to-fine levels and their dynamic uniform offsets.
        struct LevelPlan {
            lvl: usize,
            gw: usize,
            gh: usize,
            use_fine_1t: bool,
            off_up: u32,
            off_bm: u32,
            off_med: Option<u32>,
            /// Buffer holding `bm` input prior (0 = flow_a, 1 = flow_b).
            prior_in: usize,
            /// Buffer holding `bm` output.
            bm_out: usize,
            /// Buffer holding final output of this level (after optional median).
            lvl_out: usize,
        }

        let mut level_plans = Vec::with_capacity(levels);
        let mut cur_gw = 0usize;
        let mut cur_gh = 0usize;
        let mut cur_flow_buf = 0usize; // 0 = flow_a, 1 = flow_b

        for lvl in (0..levels).rev() {
            let (lw, lh, _) = self.ref_pyr[lvl];
            let ngw = (lw.saturating_sub(t) / step + 1).max(1);
            let ngh = (lh.saturating_sub(t) / step + 1).max(1);
            let is_coarsest = level_plans.is_empty();
            let radius = if is_coarsest {
                self.params.search_coarse
            } else {
                self.params.search_fine
            };
            let side = (2 * radius + 1) as u32;
            let n_cands = side * side;
            let min_n = ((t * t) / 2) as u32;
            let parabolic = u32::from(lvl == 0);
            let use_conf = u32::from(lvl == 0 && ngw == self.gw && ngh == self.gh);
            let use_shared = u32::from(t <= 16 && (t as isize + 2 * radius) <= 24);
            let flags = parabolic | (use_shared << 1);

            let prior_dst = 1 - cur_flow_buf;
            let off_up = push_uniform(Uniforms {
                u0: [lw as u32, lh as u32, ngw as u32, ngh as u32],
                u1: [t as u32, step as u32, cur_gw as u32, cur_gh as u32],
                u2: [u32::from(is_coarsest), 0, 0, 0],
                f0: [(t as f32 - 1.0) * 0.5, step as f32, 1.0 / step as f32, 0.0],
                ..Default::default()
            });
            let bm_dst = 1 - prior_dst;
            let off_bm = push_uniform(Uniforms {
                u0: [lw as u32, lh as u32, ngw as u32, ngh as u32],
                u1: [t as u32, step as u32, radius as u32, side],
                u2: [n_cands, min_n, use_conf, flags],
                ..Default::default()
            });

            let do_median = lvl > 0 && ngw >= 3 && ngh >= 3;
            let (off_med, lvl_out) = if do_median {
                let off = push_uniform(Uniforms {
                    u0: [0, 0, ngw as u32, ngh as u32],
                    ..Default::default()
                });
                (Some(off), 1 - bm_dst)
            } else {
                (None, bm_dst)
            };

            level_plans.push(LevelPlan {
                lvl,
                gw: ngw,
                gh: ngh,
                use_fine_1t: radius <= 1,
                off_up,
                off_bm,
                off_med,
                prior_in: prior_dst,
                bm_out: bm_dst,
                lvl_out,
            });
            cur_gw = ngw;
            cur_gh = ngh;
            cur_flow_buf = lvl_out;
        }

        // 3. Uniforms for LK, pre-reg arbitration, regularization, post-reg arbitration.
        // `lk_refine` reads `cur_flow_buf` (0 or 1) and writes `flow_lk_buf`.
        let flow_lk_buf = 1 - cur_flow_buf; // 0 = flow_a, 1 = flow_b
        let flow_smooth_buf = 1 - flow_lk_buf;

        let off_lk = push_uniform(Uniforms {
            u0: [
                self.bw as u32,
                self.bh as u32,
                self.gw as u32,
                self.gh as u32,
            ],
            u1: [
                t as u32,
                step as u32,
                self.params.lk_iters as u32,
                u32::from(t <= 16),
            ],
            f0: [self.params.max_flow_bin, 0.0, 0.0, 0.0],
            ..Default::default()
        });

        let bin_filter_factor = if self.bin == 2 { 0.390_625f32 } else { 1.0f32 };
        let ref_arb_var = vst_var * bin_filter_factor;
        let e_safe = if exposure.is_finite() {
            (exposure as f32).clamp(0.1, 16.0)
        } else {
            1.0
        };
        let alt_arb_var = ref_arb_var / e_safe;

        let off_arb_pre = push_uniform(Uniforms {
            u0: [
                self.bw as u32,
                self.bh as u32,
                self.gw as u32,
                self.gh as u32,
            ],
            u1: [t as u32, step as u32, 0, 0],
            f0: [ref_arb_var, alt_arb_var, 0.0, 0.0],
            ..Default::default()
        });
        let off_reg = push_uniform(Uniforms {
            u0: [
                self.bw as u32,
                self.bh as u32,
                self.gw as u32,
                self.gh as u32,
            ],
            ..Default::default()
        });
        let off_arb_post = push_uniform(Uniforms {
            u0: [
                self.bw as u32,
                self.bh as u32,
                self.gw as u32,
                self.gh as u32,
            ],
            u1: [t as u32, step as u32, 1, 0],
            f0: [ref_arb_var, alt_arb_var, 0.0, 0.0],
            ..Default::default()
        });

        let uniform_bytes = slot_idx * stride;
        let flow_bytes = (self.gw * self.gh * 8) as u64;
        let conf_bytes = (self.gw * self.gh * 4) as u64;

        let pick_flow =
            |id: usize| -> &wgpu::Buffer { if id == 0 { &self.flow_a } else { &self.flow_b } };

        let uniform_binding = || {
            wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                buffer: &self.uniform_buf,
                offset: 0,
                size: std::num::NonZeroU64::new(std::mem::size_of::<Uniforms>() as u64),
            })
        };

        scoped_device(
            &self.device,
            &self.lost,
            "running GPU burst tileflow",
            || {
                self.queue.write_buffer(
                    &self.alt_luma_buf,
                    0,
                    bytemuck::cast_slice(&alt_bin.luma[..self.bw * self.bh]),
                );
                self.queue
                    .write_buffer(&self.uniform_buf, 0, &uniform_stage[..uniform_bytes]);

                let mut enc = self
                    .device
                    .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                        label: Some("burst_tileflow"),
                    });

                // Copy `conf_raw` -> `conf_work` for pre-reg arbitration.
                enc.copy_buffer_to_buffer(&self.conf_raw_buf, 0, &self.conf_work, 0, conf_bytes);

                // Pass 1: alt_vst_inplace
                {
                    let bg = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                        label: Some("tf_vst"),
                        layout: &self.pipes.vst_layout,
                        entries: &[
                            wgpu::BindGroupEntry {
                                binding: 0,
                                resource: uniform_binding(),
                            },
                            wgpu::BindGroupEntry {
                                binding: 1,
                                resource: self.alt_luma_buf.as_entire_binding(),
                            },
                        ],
                    });
                    let mut pass = enc.begin_compute_pass(&Default::default());
                    pass.set_pipeline(&self.pipes.alt_vst_inplace);
                    pass.set_bind_group(0, &bg, &[off_vst]);
                    pass.dispatch_workgroups(
                        groups(self.bw as u32, GROUP_2D),
                        groups(self.bh as u32, GROUP_2D),
                        1,
                    );
                }

                // Pass 2: lanczos3_warp -> alt_pyr[0]
                {
                    let bg = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                        label: Some("tf_warp"),
                        layout: &self.pipes.warp_layout,
                        entries: &[
                            wgpu::BindGroupEntry {
                                binding: 0,
                                resource: uniform_binding(),
                            },
                            wgpu::BindGroupEntry {
                                binding: 1,
                                resource: self.alt_luma_buf.as_entire_binding(),
                            },
                            wgpu::BindGroupEntry {
                                binding: 2,
                                resource: self.ref_pyr[0].2.as_entire_binding(),
                            },
                            wgpu::BindGroupEntry {
                                binding: 3,
                                resource: self.alt_pyr[0].2.as_entire_binding(),
                            },
                        ],
                    });
                    let mut pass = enc.begin_compute_pass(&Default::default());
                    pass.set_pipeline(&self.pipes.lanczos3_warp);
                    pass.set_bind_group(0, &bg, &[off_warp]);
                    pass.dispatch_workgroups(
                        groups(self.bw as u32, GROUP_2D),
                        groups(self.bh as u32, GROUP_2D),
                        1,
                    );
                }

                // Pass 3: box_downsample for levels 1..levels
                for (i, lvl) in (1..levels).enumerate() {
                    let (nw, nh, ref dst_buf) = self.alt_pyr[lvl];
                    let bg = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                        label: Some("tf_down"),
                        layout: &self.pipes.two_buf_layout,
                        entries: &[
                            wgpu::BindGroupEntry {
                                binding: 0,
                                resource: uniform_binding(),
                            },
                            wgpu::BindGroupEntry {
                                binding: 1,
                                resource: self.alt_pyr[lvl - 1].2.as_entire_binding(),
                            },
                            wgpu::BindGroupEntry {
                                binding: 2,
                                resource: dst_buf.as_entire_binding(),
                            },
                        ],
                    });
                    let mut pass = enc.begin_compute_pass(&Default::default());
                    pass.set_pipeline(&self.pipes.box_downsample);
                    pass.set_bind_group(0, &bg, &[off_downs[i]]);
                    pass.dispatch_workgroups(
                        groups(nw as u32, GROUP_2D),
                        groups(nh as u32, GROUP_2D),
                        1,
                    );
                }

                // Pass 4..6: Coarse-to-fine upsample + block_match + median_filter_flow
                for plan in &level_plans {
                    let prior_src = pick_flow(1 - plan.prior_in);
                    let prior_dst = pick_flow(plan.prior_in);
                    {
                        let bg = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                            label: Some("tf_up"),
                            layout: &self.pipes.two_buf_layout,
                            entries: &[
                                wgpu::BindGroupEntry {
                                    binding: 0,
                                    resource: uniform_binding(),
                                },
                                wgpu::BindGroupEntry {
                                    binding: 1,
                                    resource: prior_src.as_entire_binding(),
                                },
                                wgpu::BindGroupEntry {
                                    binding: 2,
                                    resource: prior_dst.as_entire_binding(),
                                },
                            ],
                        });
                        let mut pass = enc.begin_compute_pass(&Default::default());
                        pass.set_pipeline(&self.pipes.upsample_flow);
                        pass.set_bind_group(0, &bg, &[plan.off_up]);
                        pass.dispatch_workgroups(
                            groups(plan.gw as u32, GROUP_2D),
                            groups(plan.gh as u32, GROUP_2D),
                            1,
                        );
                    }

                    let bm_dst = pick_flow(plan.bm_out);
                    {
                        let bg = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                            label: Some("tf_bm"),
                            layout: &self.pipes.bm_layout,
                            entries: &[
                                wgpu::BindGroupEntry {
                                    binding: 0,
                                    resource: uniform_binding(),
                                },
                                wgpu::BindGroupEntry {
                                    binding: 1,
                                    resource: self.ref_pyr[plan.lvl].2.as_entire_binding(),
                                },
                                wgpu::BindGroupEntry {
                                    binding: 2,
                                    resource: self.alt_pyr[plan.lvl].2.as_entire_binding(),
                                },
                                wgpu::BindGroupEntry {
                                    binding: 3,
                                    resource: prior_dst.as_entire_binding(),
                                },
                                wgpu::BindGroupEntry {
                                    binding: 4,
                                    resource: self.conf_raw_buf.as_entire_binding(),
                                },
                                wgpu::BindGroupEntry {
                                    binding: 5,
                                    resource: bm_dst.as_entire_binding(),
                                },
                            ],
                        });
                        let mut pass = enc.begin_compute_pass(&Default::default());
                        if plan.use_fine_1t {
                            pass.set_pipeline(&self.pipes.block_match_fine);
                            pass.set_bind_group(0, &bg, &[plan.off_bm]);
                            pass.dispatch_workgroups(
                                groups(plan.gw as u32, GROUP_2D),
                                groups(plan.gh as u32, GROUP_2D),
                                1,
                            );
                        } else {
                            pass.set_pipeline(&self.pipes.block_match);
                            pass.set_bind_group(0, &bg, &[plan.off_bm]);
                            pass.dispatch_workgroups(plan.gw as u32, plan.gh as u32, 1);
                        }
                    }

                    if let Some(off_med) = plan.off_med {
                        let med_dst = pick_flow(plan.lvl_out);
                        let bg = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                            label: Some("tf_med"),
                            layout: &self.pipes.two_buf_layout,
                            entries: &[
                                wgpu::BindGroupEntry {
                                    binding: 0,
                                    resource: uniform_binding(),
                                },
                                wgpu::BindGroupEntry {
                                    binding: 1,
                                    resource: bm_dst.as_entire_binding(),
                                },
                                wgpu::BindGroupEntry {
                                    binding: 2,
                                    resource: med_dst.as_entire_binding(),
                                },
                            ],
                        });
                        let mut pass = enc.begin_compute_pass(&Default::default());
                        pass.set_pipeline(&self.pipes.median_filter_flow);
                        pass.set_bind_group(0, &bg, &[off_med]);
                        pass.dispatch_workgroups(
                            groups(plan.gw as u32, GROUP_2D),
                            groups(plan.gh as u32, GROUP_2D),
                            1,
                        );
                    }
                }

                // Pass 7: lk_refine (`pick_flow(cur_flow_buf)` -> `pick_flow(flow_lk_buf)`)
                let flow_lk = pick_flow(flow_lk_buf);
                let flow_smooth = pick_flow(flow_smooth_buf);
                {
                    let bg = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                        label: Some("tf_lk"),
                        layout: &self.pipes.lk_layout,
                        entries: &[
                            wgpu::BindGroupEntry {
                                binding: 0,
                                resource: uniform_binding(),
                            },
                            wgpu::BindGroupEntry {
                                binding: 1,
                                resource: self.ref_pyr[0].2.as_entire_binding(),
                            },
                            wgpu::BindGroupEntry {
                                binding: 2,
                                resource: self.alt_pyr[0].2.as_entire_binding(),
                            },
                            wgpu::BindGroupEntry {
                                binding: 3,
                                resource: self.lk_tiles_buf.as_entire_binding(),
                            },
                            wgpu::BindGroupEntry {
                                binding: 4,
                                resource: self.conf_raw_buf.as_entire_binding(),
                            },
                            wgpu::BindGroupEntry {
                                binding: 5,
                                resource: flow_smooth.as_entire_binding(),
                            },
                            wgpu::BindGroupEntry {
                                binding: 6,
                                resource: flow_lk.as_entire_binding(),
                            },
                        ],
                    });
                    let mut pass = enc.begin_compute_pass(&Default::default());
                    pass.set_pipeline(&self.pipes.lk_refine);
                    pass.set_bind_group(0, &bg, &[off_lk]);
                    pass.dispatch_workgroups(
                        groups(self.gw as u32, GROUP_2D),
                        groups(self.gh as u32, GROUP_2D),
                        1,
                    );
                }

                // Pass 8a: Pre-regularization arbitration (`flow_lk`, `conf_work`)
                {
                    let bg = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                        label: Some("tf_arb_pre"),
                        layout: &self.pipes.arb_layout,
                        entries: &[
                            wgpu::BindGroupEntry {
                                binding: 0,
                                resource: uniform_binding(),
                            },
                            wgpu::BindGroupEntry {
                                binding: 1,
                                resource: self.ref_pyr[0].2.as_entire_binding(),
                            },
                            wgpu::BindGroupEntry {
                                binding: 2,
                                resource: self.alt_pyr[0].2.as_entire_binding(),
                            },
                            wgpu::BindGroupEntry {
                                binding: 3,
                                resource: self.conf_raw_buf.as_entire_binding(),
                            },
                            wgpu::BindGroupEntry {
                                binding: 4,
                                resource: flow_lk.as_entire_binding(),
                            },
                            wgpu::BindGroupEntry {
                                binding: 5,
                                resource: self.conf_work.as_entire_binding(),
                            },
                        ],
                    });
                    let mut pass = enc.begin_compute_pass(&Default::default());
                    pass.set_pipeline(&self.pipes.arbitrate_global);
                    pass.set_bind_group(0, &bg, &[off_arb_pre]);
                    pass.dispatch_workgroups(
                        groups(self.gw as u32, GROUP_2D),
                        groups(self.gh as u32, GROUP_2D),
                        1,
                    );
                }

                // Pass 9: regularize_flow
                let g_wx = groups(self.gw as u32, GROUP_2D);
                let g_wy = groups(self.gh as u32, GROUP_2D);
                // 9a. reg_mag_prior: conf_work -> conf_reg
                {
                    let bg = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                        label: Some("tf_reg_mag"),
                        layout: &self.pipes.reg_layout,
                        entries: &[
                            wgpu::BindGroupEntry {
                                binding: 0,
                                resource: uniform_binding(),
                            },
                            wgpu::BindGroupEntry {
                                binding: 1,
                                resource: flow_lk.as_entire_binding(),
                            },
                            wgpu::BindGroupEntry {
                                binding: 2,
                                resource: flow_smooth.as_entire_binding(),
                            },
                            wgpu::BindGroupEntry {
                                binding: 3,
                                resource: self.conf_work.as_entire_binding(),
                            },
                            wgpu::BindGroupEntry {
                                binding: 4,
                                resource: self.flow_c.as_entire_binding(),
                            },
                            wgpu::BindGroupEntry {
                                binding: 5,
                                resource: self.conf_reg.as_entire_binding(),
                            },
                        ],
                    });
                    let mut pass = enc.begin_compute_pass(&Default::default());
                    pass.set_pipeline(&self.pipes.reg_mag_prior);
                    pass.set_bind_group(0, &bg, &[off_reg]);
                    pass.dispatch_workgroups(g_wx, g_wy, 1);
                }

                // 9b. nconv pass 1: (flow_lk, conf_reg) -> flow_smooth
                let bg_nconv = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("tf_nconv"),
                    layout: &self.pipes.nconv_layout,
                    entries: &[
                        wgpu::BindGroupEntry {
                            binding: 0,
                            resource: uniform_binding(),
                        },
                        wgpu::BindGroupEntry {
                            binding: 1,
                            resource: flow_lk.as_entire_binding(),
                        },
                        wgpu::BindGroupEntry {
                            binding: 2,
                            resource: self.conf_reg.as_entire_binding(),
                        },
                        wgpu::BindGroupEntry {
                            binding: 3,
                            resource: self.nconv_tmp.as_entire_binding(),
                        },
                        wgpu::BindGroupEntry {
                            binding: 4,
                            resource: flow_smooth.as_entire_binding(),
                        },
                    ],
                });
                {
                    let mut pass = enc.begin_compute_pass(&Default::default());
                    pass.set_pipeline(&self.pipes.nconv_h);
                    pass.set_bind_group(0, &bg_nconv, &[off_reg]);
                    pass.dispatch_workgroups(g_wx, g_wy, 1);
                }
                {
                    let mut pass = enc.begin_compute_pass(&Default::default());
                    pass.set_pipeline(&self.pipes.nconv_v);
                    pass.set_bind_group(0, &bg_nconv, &[off_reg]);
                    pass.dispatch_workgroups(g_wx, g_wy, 1);
                }

                // 9c. reg_outlier_damp: in-place on conf_reg using (flow_lk, flow_smooth)
                {
                    let bg = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                        label: Some("tf_reg_out"),
                        layout: &self.pipes.reg_layout,
                        entries: &[
                            wgpu::BindGroupEntry {
                                binding: 0,
                                resource: uniform_binding(),
                            },
                            wgpu::BindGroupEntry {
                                binding: 1,
                                resource: flow_lk.as_entire_binding(),
                            },
                            wgpu::BindGroupEntry {
                                binding: 2,
                                resource: flow_smooth.as_entire_binding(),
                            },
                            wgpu::BindGroupEntry {
                                binding: 3,
                                resource: self.conf_work.as_entire_binding(),
                            },
                            wgpu::BindGroupEntry {
                                binding: 4,
                                resource: self.flow_c.as_entire_binding(),
                            },
                            wgpu::BindGroupEntry {
                                binding: 5,
                                resource: self.conf_reg.as_entire_binding(),
                            },
                        ],
                    });
                    let mut pass = enc.begin_compute_pass(&Default::default());
                    pass.set_pipeline(&self.pipes.reg_outlier_damp);
                    pass.set_bind_group(0, &bg, &[off_reg]);
                    pass.dispatch_workgroups(g_wx, g_wy, 1);
                }

                // 9d. nconv pass 2: (flow_lk, conf_reg) -> flow_smooth (`fill`)
                {
                    let mut pass = enc.begin_compute_pass(&Default::default());
                    pass.set_pipeline(&self.pipes.nconv_h);
                    pass.set_bind_group(0, &bg_nconv, &[off_reg]);
                    pass.dispatch_workgroups(g_wx, g_wy, 1);
                }
                {
                    let mut pass = enc.begin_compute_pass(&Default::default());
                    pass.set_pipeline(&self.pipes.nconv_v);
                    pass.set_bind_group(0, &bg_nconv, &[off_reg]);
                    pass.dispatch_workgroups(g_wx, g_wy, 1);
                }

                // 9e. reg_blend: (flow_lk, flow_smooth, conf_reg) -> flow_c
                {
                    let bg = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                        label: Some("tf_reg_blend"),
                        layout: &self.pipes.reg_layout,
                        entries: &[
                            wgpu::BindGroupEntry {
                                binding: 0,
                                resource: uniform_binding(),
                            },
                            wgpu::BindGroupEntry {
                                binding: 1,
                                resource: flow_lk.as_entire_binding(),
                            },
                            wgpu::BindGroupEntry {
                                binding: 2,
                                resource: flow_smooth.as_entire_binding(),
                            },
                            wgpu::BindGroupEntry {
                                binding: 3,
                                resource: self.conf_reg.as_entire_binding(),
                            },
                            wgpu::BindGroupEntry {
                                binding: 4,
                                resource: self.flow_c.as_entire_binding(),
                            },
                            wgpu::BindGroupEntry {
                                binding: 5,
                                resource: self.conf_work.as_entire_binding(),
                            },
                        ],
                    });
                    let mut pass = enc.begin_compute_pass(&Default::default());
                    pass.set_pipeline(&self.pipes.reg_blend);
                    pass.set_bind_group(0, &bg, &[off_reg]);
                    pass.dispatch_workgroups(g_wx, g_wy, 1);
                }

                // Pass 8b: Post-regularization arbitration (`flow_c`, `conf_reg`, textured mask ON)
                {
                    let bg = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                        label: Some("tf_arb_post"),
                        layout: &self.pipes.arb_layout,
                        entries: &[
                            wgpu::BindGroupEntry {
                                binding: 0,
                                resource: uniform_binding(),
                            },
                            wgpu::BindGroupEntry {
                                binding: 1,
                                resource: self.ref_pyr[0].2.as_entire_binding(),
                            },
                            wgpu::BindGroupEntry {
                                binding: 2,
                                resource: self.alt_pyr[0].2.as_entire_binding(),
                            },
                            wgpu::BindGroupEntry {
                                binding: 3,
                                resource: self.conf_raw_buf.as_entire_binding(),
                            },
                            wgpu::BindGroupEntry {
                                binding: 4,
                                resource: self.flow_c.as_entire_binding(),
                            },
                            wgpu::BindGroupEntry {
                                binding: 5,
                                resource: self.conf_reg.as_entire_binding(),
                            },
                        ],
                    });
                    let mut pass = enc.begin_compute_pass(&Default::default());
                    pass.set_pipeline(&self.pipes.arbitrate_global);
                    pass.set_bind_group(0, &bg, &[off_arb_post]);
                    pass.dispatch_workgroups(g_wx, g_wy, 1);
                }

                // Copy compact tile grid to readback staging buffers.
                enc.copy_buffer_to_buffer(&self.flow_c, 0, &self.stage_flow, 0, flow_bytes);
                enc.copy_buffer_to_buffer(&self.conf_reg, 0, &self.stage_conf, 0, conf_bytes);

                let sub = self.queue.submit(Some(enc.finish()));

                let slice_f = self.stage_flow.slice(..flow_bytes);
                let slice_c = self.stage_conf.slice(..conf_bytes);
                let (tx_f, rx_f) = std::sync::mpsc::channel();
                let (tx_c, rx_c) = std::sync::mpsc::channel();
                slice_f.map_async(wgpu::MapMode::Read, move |r| {
                    let _ = tx_f.send(r);
                });
                slice_c.map_async(wgpu::MapMode::Read, move |r| {
                    let _ = tx_c.send(r);
                });

                // RAII guard guarantees both staging buffers are unmapped even
                // if `wait_on_until`, `wait_mapped`, or `get_mapped_range`
                // returns early with an error.
                struct UnmapGuard<'a> {
                    a: &'a wgpu::Buffer,
                    b: &'a wgpu::Buffer,
                }
                impl Drop for UnmapGuard<'_> {
                    fn drop(&mut self) {
                        self.a.unmap();
                        self.b.unmap();
                    }
                }
                let _unmap_guard = UnmapGuard {
                    a: &self.stage_flow,
                    b: &self.stage_conf,
                };

                crate::wait_on_until(&self.device, &self.lost, Some(sub))?;
                wait_mapped(&self.device, &self.lost, &rx_f, slice_f)?;
                wait_mapped(&self.device, &self.lost, &rx_c, slice_c)?;

                let (flow_raw, conf_out) = {
                    let view_f = slice_f
                        .get_mapped_range()
                        .map_err(|e| Error::ReadBack(e.to_string()))?;
                    let view_c = slice_c
                        .get_mapped_range()
                        .map_err(|e| Error::ReadBack(e.to_string()))?;
                    let binned_flow: &[[f32; 2]] = bytemuck::cast_slice(&view_f);
                    let conf_slice: &[f32] = bytemuck::cast_slice(&view_c);
                    let bin_f32 = self.bin as f32;
                    let flow_raw: Vec<[f32; 2]> = binned_flow
                        .iter()
                        .map(|&[u, v]| [u * bin_f32, v * bin_f32])
                        .collect();
                    let conf_out = conf_slice.to_vec();
                    (flow_raw, conf_out)
                };

                drop(_unmap_guard);

                let bin_f64 = self.bin as f64;
                let half_bin = (self.bin - 1) as f64 * 0.5;
                let origin = bin_f64 * ((self.tile_size - 1) as f64 * 0.5) + half_bin;

                Ok(TileFlowField {
                    flow: flow_raw,
                    confidence: conf_out,
                    gw: self.gw,
                    gh: self.gh,
                    origin_x: origin,
                    origin_y: origin,
                    step: self.step as f64 * bin_f64,
                })
            },
        )
    }

    fn ensure_ref_uploaded(
        &mut self,
        cached: &TileFlowRef,
        ref_bin: &BinnedPlane,
        exposure: f64,
        noise: &NoiseModel,
        gains: [f32; 3],
    ) -> Result<()> {
        let (a_luma, b_luma, vst_var) = luma_vst_noise(noise, gains, ref_bin.bin);

        // Hit for both uniform 1.0x bursts and repeated non-1.0x HDR bracket
        // frames (e.g., multiple -2 EV shots) already resident on GPU.
        if (exposure - self.uploaded_exposure).abs() < 1e-4
            && (a_luma - self.uploaded_a_luma).abs() <= 1e-12
            && (b_luma - self.uploaded_b_luma).abs() <= 1e-12
        {
            return Ok(());
        }

        // Fast path: returning to exposure == 1.0 when `cached` matches directly.
        if cached.matches_cached(ref_bin, exposure, noise, gains, self.params) {
            let conf_raw = compute_conf_raw(
                cached.lk_tiles(),
                cached.alias_guard(),
                vst_var,
                self.tile_size,
                self.params,
            );
            let packed_lk = pack_lk_tiles(cached.lk_tiles());
            self.upload_ref_buffers(cached.pyramid(), &packed_lk, &conf_raw)?;
            self.uploaded_exposure = 1.0;
            self.uploaded_a_luma = a_luma;
            self.uploaded_b_luma = b_luma;
            self.uploaded_vst_var = vst_var;
            return Ok(());
        }

        // Exposure-bracket path: rebuild exposure-matched ref VST pyramid + LK
        // matrices on CPU (reusing `cached.alias_guard`) and upload to GPU.
        let prep = cached
            .prepare_ref_state_for_exposure(ref_bin, exposure, noise, gains, self.params)
            .ok_or_else(|| {
                Error::Unsupported("failed to build exposure-matched TileFlow ref".into())
            })?;
        if prep.pr.len() != self.ref_pyr.len()
            || prep.gw != self.gw
            || prep.gh != self.gh
            || prep.bw != self.bw
            || prep.bh != self.bh
        {
            return Err(Error::Unsupported(
                "exposure-matched TileFlow pyramid shape mismatch".into(),
            ));
        }
        let packed_lk = pack_lk_tiles(&prep.lk_tiles);
        self.upload_ref_buffers(&prep.pr, &packed_lk, &prep.conf_raw)?;
        self.uploaded_exposure = exposure;
        self.uploaded_a_luma = prep.a_luma;
        self.uploaded_b_luma = prep.b_luma;
        self.uploaded_vst_var = prep.vst_var;
        Ok(())
    }

    fn upload_ref_buffers(
        &self,
        pr: &[(usize, usize, Vec<f32>)],
        packed_lk: &[LkTilePacked],
        conf_raw: &[f32],
    ) -> Result<()> {
        scoped_device(
            &self.device,
            &self.lost,
            "uploading burst tileflow reference buffers",
            || {
                for (gpu_lvl, cpu_lvl) in self.ref_pyr.iter().zip(pr) {
                    self.queue
                        .write_buffer(&gpu_lvl.2, 0, bytemuck::cast_slice(&cpu_lvl.2));
                }
                self.queue
                    .write_buffer(&self.lk_tiles_buf, 0, bytemuck::cast_slice(packed_lk));
                self.queue
                    .write_buffer(&self.conf_raw_buf, 0, bytemuck::cast_slice(conf_raw));
                Ok(())
            },
        )
    }
}

fn pack_lk_tiles(lk_tiles: &[(f32, Option<[[f64; 3]; 3]>)]) -> Vec<LkTilePacked> {
    lk_tiles
        .par_iter()
        .map(|&(_, minv)| match minv {
            Some(m) => LkTilePacked {
                m0: [
                    m[0][0] as f32,
                    m[0][1] as f32,
                    m[0][2] as f32,
                    m[1][0] as f32,
                ],
                m1: [m[1][1] as f32, m[1][2] as f32, 1.0, 0.0],
            },
            None => LkTilePacked::default(),
        })
        .collect()
}

fn build_session(
    device: wgpu::Device,
    queue: wgpu::Queue,
    adapter_name: String,
    lost: Arc<AtomicBool>,
    pipes: Pipelines,
    cached: &TileFlowRef,
    params: TileFlowParams,
) -> Result<GpuTileFlow> {
    let (bw, bh) = cached.dimensions();
    let bin = cached.bin();
    let tile_size = cached.tile_size();
    let step = cached.step();
    let (gw, gh) = cached.grid_shape();
    let pr = cached.pyramid();

    if params.search_coarse < 0
        || params.search_fine < 0
        || params.search_coarse > MAX_SEARCH_RADIUS
        || params.search_fine > MAX_SEARCH_RADIUS
    {
        return Err(Error::Unsupported(format!(
            "GPU TileFlow supports search radius <= {MAX_SEARCH_RADIUS}, got coarse={} fine={}",
            params.search_coarse, params.search_fine
        )));
    }
    if tile_size != params.tile_size.max(8)
        || cached.max_levels() != params.max_levels
        || pr.is_empty()
    {
        return Err(Error::Unsupported(
            "TileFlowRef tile_size, max_levels, or pyramid does not match params".into(),
        ));
    }

    let limits = device.limits();
    let max_binding = limits.max_storage_buffer_binding_size;
    let max_workgroups = limits.max_compute_workgroups_per_dimension;
    let uniform_stride = limits
        .min_uniform_buffer_offset_alignment
        .max(std::mem::size_of::<Uniforms>() as u32);

    let plane0_bytes = (bw as u64).saturating_mul(bh as u64).saturating_mul(4);
    let lk_bytes = (gw as u64).saturating_mul(gh as u64).saturating_mul(32);
    let flow_bytes = (gw as u64).saturating_mul(gh as u64).saturating_mul(8);
    let conf_bytes = (gw as u64).saturating_mul(gh as u64).saturating_mul(4);
    let nconv_bytes = (gw as u64).saturating_mul(gh as u64).saturating_mul(16);
    if plane0_bytes > max_binding
        || lk_bytes > max_binding
        || nconv_bytes > max_binding
        || gw as u32 > max_workgroups
        || gh as u32 > max_workgroups
        || groups(bw as u32, GROUP_2D) > max_workgroups
        || groups(bh as u32, GROUP_2D) > max_workgroups
    {
        return Err(Error::Unsupported(format!(
            "GPU TileFlow plane {bw}x{bh} ({plane0_bytes} B) or grid {gw}x{gh} exceeds device limits"
        )));
    }

    let (a_luma, b_luma, vst_var) = cached.vst_params();
    let conf_raw = compute_conf_raw(
        cached.lk_tiles(),
        cached.alias_guard(),
        vst_var,
        tile_size,
        params,
    );
    let packed_lk = pack_lk_tiles(cached.lk_tiles());

    let mut total_vram = 0u64;
    let (
        ref_pyr,
        alt_pyr,
        lk_tiles_buf,
        conf_raw_buf,
        alt_luma_buf,
        flow_a,
        flow_b,
        flow_c,
        conf_work,
        conf_reg,
        nconv_tmp,
        uniform_buf,
        stage_flow,
        stage_conf,
    ) = scoped_device(
        &device,
        &lost,
        "allocating burst tileflow GPU buffers",
        || {
            use wgpu::BufferUsages as U;
            let mut make_buf = |label: &str, size: u64, usage: U| {
                let sz = size.max(16);
                total_vram = total_vram.saturating_add(sz);
                device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some(label),
                    size: sz,
                    usage,
                    mapped_at_creation: false,
                })
            };

            let mut ref_pyr = Vec::with_capacity(pr.len());
            let mut alt_pyr = Vec::with_capacity(pr.len());
            for (lvl, &(lw, lh, ref data)) in pr.iter().enumerate() {
                let sz = (lw as u64).saturating_mul(lh as u64).saturating_mul(4);
                let rb = make_buf(&format!("tf_ref_p{lvl}"), sz, U::STORAGE | U::COPY_DST);
                queue.write_buffer(&rb, 0, bytemuck::cast_slice(data));
                let ab = make_buf(&format!("tf_alt_p{lvl}"), sz, U::STORAGE);
                ref_pyr.push((lw, lh, rb));
                alt_pyr.push((lw, lh, ab));
            }

            let lk_tiles_buf = make_buf("tf_lk_tiles", lk_bytes, U::STORAGE | U::COPY_DST);
            queue.write_buffer(&lk_tiles_buf, 0, bytemuck::cast_slice(&packed_lk));

            let conf_raw_buf = make_buf(
                "tf_conf_raw",
                conf_bytes,
                U::STORAGE | U::COPY_DST | U::COPY_SRC,
            );
            queue.write_buffer(&conf_raw_buf, 0, bytemuck::cast_slice(&conf_raw));

            let alt_luma_buf = make_buf("tf_alt_luma", plane0_bytes, U::STORAGE | U::COPY_DST);
            let flow_a = make_buf("tf_flow_a", flow_bytes, U::STORAGE);
            let flow_b = make_buf("tf_flow_b", flow_bytes, U::STORAGE);
            let flow_c = make_buf("tf_flow_c", flow_bytes, U::STORAGE | U::COPY_SRC);
            let conf_work = make_buf("tf_conf_work", conf_bytes, U::STORAGE | U::COPY_DST);
            let conf_reg = make_buf("tf_conf_reg", conf_bytes, U::STORAGE | U::COPY_SRC);
            let nconv_tmp = make_buf("tf_nconv_tmp", nconv_bytes, U::STORAGE);
            let uniform_buf = make_buf(
                "tf_uniforms",
                (MAX_UNIFORM_SLOTS * uniform_stride as usize) as u64,
                U::UNIFORM | U::COPY_DST,
            );
            let stage_flow = make_buf("tf_stage_flow", flow_bytes, U::MAP_READ | U::COPY_DST);
            let stage_conf = make_buf("tf_stage_conf", conf_bytes, U::MAP_READ | U::COPY_DST);

            let sub = queue.submit(std::iter::empty());
            crate::wait_on_until(&device, &lost, Some(sub))?;

            Ok((
                ref_pyr,
                alt_pyr,
                lk_tiles_buf,
                conf_raw_buf,
                alt_luma_buf,
                flow_a,
                flow_b,
                flow_c,
                conf_work,
                conf_reg,
                nconv_tmp,
                uniform_buf,
                stage_flow,
                stage_conf,
            ))
        },
    )?;

    Ok(GpuTileFlow {
        device,
        queue,
        adapter_name,
        lost,
        pipes,
        bw,
        bh,
        bin,
        tile_size,
        step,
        gw,
        gh,
        params,
        uniform_stride,
        vram_bytes: total_vram,
        uploaded_exposure: 1.0,
        uploaded_a_luma: a_luma,
        uploaded_b_luma: b_luma,
        uploaded_vst_var: vst_var,
        ref_pyr,
        lk_tiles_buf,
        conf_raw_buf,
        alt_luma_buf,
        alt_pyr,
        flow_a,
        flow_b,
        flow_c,
        conf_work,
        conf_reg,
        nconv_tmp,
        uniform_buf,
        stage_flow,
        stage_conf,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use greycard_core::merge::burst::tileflow::estimate_tile_flow_with_ref_optional_homography;

    fn make_test_plane(
        bw: usize,
        bh: usize,
        bin: usize,
        f: impl Fn(f64, f64) -> f32,
    ) -> BinnedPlane {
        let mut luma = vec![0.0f32; bw * bh];
        let mut rgb = vec![0.0f32; bw * bh * 3];
        for y in 0..bh {
            for x in 0..bw {
                let v = f(x as f64, y as f64);
                let i = y * bw + x;
                luma[i] = v;
                rgb[i * 3] = v;
                rgb[i * 3 + 1] = v;
                rgb[i * 3 + 2] = v;
            }
        }
        BinnedPlane {
            width: bw,
            height: bh,
            bin,
            rgb,
            luma,
            hf_var: vec![1e-6; bw * bh],
            clipped: vec![false; bw * bh],
        }
    }

    fn require_gpu_ctx() -> Option<Context> {
        let require = std::env::var_os("GREYCARD_REQUIRE_GPU").is_some();
        match Context::own() {
            Ok(c) => Some(c),
            Err(e) if require => panic!("GREYCARD_REQUIRE_GPU set but GPU failed: {e}"),
            Err(_) => None,
        }
    }

    fn assert_field_parity(label: &str, cpu: &TileFlowField, gpu: &TileFlowField) {
        assert_eq!((cpu.gw, cpu.gh), (gpu.gw, gpu.gh), "{label}: grid mismatch");
        assert!((cpu.origin_x - gpu.origin_x).abs() < 1e-6);
        assert!((cpu.origin_y - gpu.origin_y).abs() < 1e-6);
        assert!((cpu.step - gpu.step).abs() < 1e-6);

        let mut max_flow_err = 0.0f32;
        let mut sum_sq = 0.0f64;
        let mut max_conf_err = 0.0f32;
        for (c, g) in cpu.flow.iter().zip(&gpu.flow) {
            let err = (c[0] - g[0]).hypot(c[1] - g[1]);
            max_flow_err = max_flow_err.max(err);
            sum_sq += f64::from(err) * f64::from(err);
        }
        for (&c, &g) in cpu.confidence.iter().zip(&gpu.confidence) {
            max_conf_err = max_conf_err.max((c - g).abs());
        }
        let rmse = (sum_sq / cpu.flow.len().max(1) as f64).sqrt();
        assert!(
            rmse < 2e-2 && max_flow_err < 0.15 && max_conf_err < 2e-2,
            "{label}: CPU vs GPU mismatch: rmse={rmse:.6} px, max_flow={max_flow_err:.6} px, max_conf={max_conf_err:.6}"
        );
    }

    #[test]
    fn gpu_tileflow_matches_cpu_on_local_warp_homography_hdr_and_stripes() {
        let Some(ctx) = require_gpu_ctx() else {
            return;
        };
        let (bw, bh, bin) = (160usize, 128usize, 2usize);
        let noise = NoiseModel {
            a: [2e-5; 3],
            b: [5e-6; 3],
        };
        let gains = [1.6, 1.0, 1.4];
        let params = TileFlowParams::default();

        // Rich multi-frequency scene + periodic stripe patch on top-left to
        // exercise block_match, LK, arbitration, and regularization together.
        let scene = |x: f64, y: f64| -> f32 {
            let base = if x < 64.0 && y < 64.0 {
                // Periodic stripes with 6-px period (tests Global vs TileFlow arbitration)
                0.28 + 0.16 * (x * std::f64::consts::TAU / 6.0).sin()
            } else {
                0.22 + 0.10 * (x * 0.19).sin() * (y * 0.17).cos()
                    + 0.07 * ((x * 0.31 + y * 0.13).cos())
                    + 0.05 * ((x * 0.07 - y * 0.23).sin())
            };
            base.clamp(0.02, 0.90) as f32
        };

        let ref_bin = make_test_plane(bw, bh, bin, scene);
        let tf_ref = TileFlowRef::new(&ref_bin, &noise, gains, params).expect("ref");
        let mut gpu = ctx.burst_tile_flow(&tf_ref, params).expect("gpu tileflow");

        // Case 1: Local smooth parallax + moving block + global shift (exposure 1.0)
        let alt_local = make_test_plane(bw, bh, bin, |x, y| {
            let (dx, dy) = if x > 90.0 && y > 60.0 {
                (2.35, -1.75)
            } else {
                (0.45 * (y / bh as f64), -0.35 * (x / bw as f64))
            };
            scene(x + dx + 1.2, y + dy - 0.8)
        });
        let global = Transform::translation(2.4, -1.6);
        let cpu1 = estimate_tile_flow_with_ref_optional_homography(
            &tf_ref, &ref_bin, &alt_local, &global, None, 1.0, &noise, gains, params,
        )
        .expect("cpu1");
        let gpu1 = gpu
            .estimate(
                &tf_ref, &ref_bin, &alt_local, &global, None, 1.0, &noise, gains,
            )
            .expect("gpu1");
        assert_field_parity("local_parallax_1x", &cpu1, &gpu1);

        // Case 2: Projective homography global pre-alignment
        let h_raw = Homography {
            m: [1.003, -0.004, 3.2, 0.005, 0.997, -2.1, 2e-5, -1.5e-5, 1.0],
        };
        let alt_homog = make_test_plane(bw, bh, bin, |x, y| {
            let px = x * 2.0 + 0.5;
            let py = y * 2.0 + 0.5;
            let (qx, qy) = h_raw.apply(px, py);
            scene((qx - 0.5) * 0.5 + 0.4, (qy - 0.5) * 0.5 - 0.3)
        });
        let cpu2 = estimate_tile_flow_with_ref_optional_homography(
            &tf_ref,
            &ref_bin,
            &alt_homog,
            &Transform::IDENTITY,
            Some(&h_raw),
            1.0,
            &noise,
            gains,
            params,
        )
        .expect("cpu2");
        let gpu2 = gpu
            .estimate(
                &tf_ref,
                &ref_bin,
                &alt_homog,
                &Transform::IDENTITY,
                Some(&h_raw),
                1.0,
                &noise,
                gains,
            )
            .expect("gpu2");
        assert_field_parity("homography_1x", &cpu2, &gpu2);

        // Case 3: HDR bracket frame (exposure = 0.25x, triggers dynamic ref rebuild)
        let alt_hdr = make_test_plane(bw, bh, bin, |x, y| scene(x + 1.1, y - 0.6) * 0.25);
        let cpu3 = estimate_tile_flow_with_ref_optional_homography(
            &tf_ref,
            &ref_bin,
            &alt_hdr,
            &Transform::IDENTITY,
            None,
            0.25,
            &noise,
            gains,
            params,
        )
        .expect("cpu3");
        let gpu3 = gpu
            .estimate(
                &tf_ref,
                &ref_bin,
                &alt_hdr,
                &Transform::IDENTITY,
                None,
                0.25,
                &noise,
                gains,
            )
            .expect("gpu3");
        assert_field_parity("hdr_0.25x", &cpu3, &gpu3);

        // Case 4: Back to exposure = 1.0 verifies clean cached ref restore.
        let gpu4 = gpu
            .estimate(
                &tf_ref, &ref_bin, &alt_local, &global, None, 1.0, &noise, gains,
            )
            .expect("gpu4");
        assert_field_parity("restore_1x", &cpu1, &gpu4);
    }

    #[test]
    #[ignore]
    fn bench_32mp_gpu_vs_cpu_tileflow() {
        let ctx = Context::own().expect("gpu context");
        let (bw, bh, bin) = (3480usize, 2320usize, 2usize);
        let noise = NoiseModel {
            a: [2e-5; 3],
            b: [5e-6; 3],
        };
        let gains = [1.8, 1.0, 1.5];
        let params = TileFlowParams::default();
        let ref_bin = make_test_plane(bw, bh, bin, |x, y| {
            (0.25 + 0.12 * (x * 0.17).sin() * (y * 0.13).cos()).clamp(0.02, 0.9) as f32
        });
        let alt_bin = make_test_plane(bw, bh, bin, |x, y| {
            (0.25 + 0.12 * ((x + 1.4) * 0.17).sin() * ((y - 0.9) * 0.13).cos()).clamp(0.02, 0.9)
                as f32
        });
        let tf_ref = TileFlowRef::new(&ref_bin, &noise, gains, params).expect("ref");
        let mut gpu = ctx.burst_tile_flow(&tf_ref, params).expect("gpu");
        let global = Transform::translation(1.0, -0.5);

        let t0 = std::time::Instant::now();
        let cpu = estimate_tile_flow_with_ref_optional_homography(
            &tf_ref, &ref_bin, &alt_bin, &global, None, 1.0, &noise, gains, params,
        )
        .expect("cpu");
        let cpu_ms = t0.elapsed().as_secs_f64() * 1e3;

        // Warmup + timed GPU run.
        let _ = gpu
            .estimate(
                &tf_ref, &ref_bin, &alt_bin, &global, None, 1.0, &noise, gains,
            )
            .expect("gpu warmup");
        let t1 = std::time::Instant::now();
        let gpu_out = gpu
            .estimate(
                &tf_ref, &ref_bin, &alt_bin, &global, None, 1.0, &noise, gains,
            )
            .expect("gpu timed");
        let gpu_ms = t1.elapsed().as_secs_f64() * 1e3;

        eprintln!(
            "32 MP TileFlow ({}x{} binned, {}x{} tiles) on {}: CPU={cpu_ms:.1} ms, GPU={gpu_ms:.1} ms ({:.1}x speedup)",
            bw,
            bh,
            cpu.gw,
            cpu.gh,
            gpu.adapter_name(),
            cpu_ms / gpu_ms.max(0.1)
        );
        assert_field_parity("32mp_bench", &cpu, &gpu_out);
    }
}
