//! The X-Trans blend on the GPU: bilinear blended into a detail
//! demosaic (the device's Markesteijn or Mimizan) where the
//! picture is flat, `greycard_core::develop::dual::blend_xtrans_bilinear`
//! and `blend_mimizan_bilinear` with the same mask, opening and floor.
//! The mask is the Bayer dual's, after RawTherapee's `buildBlendMask`
//! (Ingo Weyrich, GPL-3.0-or-later): its kernels are `dual.wgsl`'s,
//! the same module, and only the opening, the X-Trans bilinear and the
//! blend are this op's own (`xtrans_blend.wgsl`).
//!
//! Markesteijn's result stays on the device for the blend
//! ([`Context::demosaic_markesteijn_bilinear`]) where the threshold does
//! not read it: its tiles go into a [`Frame`], whole rows of the
//! frame, its border (the CPU's, as [`Context::demosaic_markesteijn`]
//! has it) goes up beside it in strips, 2.5 MB at 40 MP,
//! and each band starts from a copy of its rows of the frame with the
//! border laid over them. Only the mosaic goes up and the blend comes
//! back: at 40 MP that is half the time of Markesteijn read back
//! and its result sent up again, the frame 12 bytes a pixel on the
//! device beside the bands' 256 MB. Otherwise (Mimizan's result, or
//! the automatic search, which reads the detail on the host) the
//! detail comes up from the host with the mosaic, a band at a time,
//! and the blend comes back. Each band has [`HALO`] rows
//! above and below that are computed and thrown away: an interior
//! value reads the detail 12 rows away (the contrast 2, the opening's
//! minimum 1 and maximum 3, the blur 6), and what a band's own edges
//! do differently from the frame's (the mask copied out to its edge
//! and the clamps of the opening and the blur) reaches no further than
//! 12 rows in, so the bands are the frame's to the bit. The bands come
//! back into a picture of their own, which takes the detail's place
//! only once all have landed: whatever the device does, declining or
//! failing half way, the detail is as it came and the CPU's blend can
//! take it, which the callers here do for every error but a lost
//! device. That picture is 12 bytes a pixel in memory beside the
//! detail, as the CPU's blend holds its mask's planes.
//!
//! The threshold is the CPU's: the noise model's table or the fixed
//! one, or the search over the detail result, which is on the host
//! already. Where the GPU can differ is the mask's, as for the Bayer
//! dual (`demosaic.rs`): the cube root, WGSL's division and square
//! root in the sigmoid, and a lightness on a half unit of L* taking
//! the next entry of the table. Bilinear's sums are pinned to the
//! reference's order and only its division can round apart.

use std::collections::VecDeque;

use greycard_core::develop::dual::{
    DualContrast, MASK_BLUR_SIGMA, MIMIZAN_FLOOR, Threshold, XTRANS_GROW, blend_xtrans_bilinear,
    blur_kernel, threshold_for, threshold_reads_detail,
};
use greycard_core::develop::xtrans::{MIN_SIZE, Passes, fill_border};
use greycard_core::raw::CfaPattern;

use crate::demosaic::Frame;
use crate::plumbing::{STORAGE_BUFFER, STORAGE_BUFFER_READ, groups, layout_at, pipeline, uniform};
use crate::{Context, Error, Result};

/// Where a run's bands take the detail result from.
enum Source<'a> {
    /// The host's interleaved RGB, a band of it up at a time.
    Host(&'a [f32]),
    /// A frame kept on the device.
    Kept(Kept<'a>),
}

/// A detail result kept on the device for the bands to start from, and
/// its border, which its tiles never wrote ([`border_strips`]).
struct Kept<'a> {
    frame: &'a Frame,
    strips: &'a [f32],
    border: usize,
}

/// The border of `rgb` as `xtrans_blend.wgsl`'s `xtrans_border` reads
/// it: the top `border` rows whole, the bottom ones, then `border`
/// pixels at the left and at the right of every row.
fn border_strips(rgb: &[f32], width: usize, height: usize, border: usize) -> Vec<f32> {
    let row = width * 3;
    let side = border * 3;
    let mut out = Vec::with_capacity(2 * border * row + height * 2 * side);
    out.extend_from_slice(&rgb[..border * row]);
    out.extend_from_slice(&rgb[(height - border) * row..]);
    for line in rgb.chunks_exact(row) {
        out.extend_from_slice(&line[..side]);
        out.extend_from_slice(&line[row - side..]);
    }
    out
}

/// Rows computed above and below each band's own and thrown away:
/// past the 24 that a band's edges and the reads reach together (see
/// the module doc).
const HALO: usize = 32;

/// The most a band's working buffers take on the device.
const BAND_BYTES: u64 = 256 << 20;

/// Floats a site across the band's buffers: the mosaic, three planes,
/// and the detail's three.
const FLOATS_A_SITE: u64 = 7;

/// The smallest side worked here; a smaller frame is the CPU's.
const MIN_SIDE: usize = 16;

/// Taps of the mask's blur, the center first, as `dual.wgsl` unrolls
/// them.
const KERNEL_TAPS: usize = 7;

/// The shader's uniform, laid out as WGSL lays it out.
#[repr(C)]
#[derive(Clone, Copy, Default, bytemuck::Pod, bytemuck::Zeroable)]
struct Params {
    size: [u32; 2],
    floor: f32,
    grow: u32,
    top: u32,
    frame_h: u32,
    border: u32,
    pad: u32,
    colors: [[u32; 4]; 9],
}

const _: () = assert!(std::mem::size_of::<Params>() == 176);

/// The module: this op's bindings and kernels, then the dual's mask.
pub(crate) fn source() -> String {
    [include_str!("xtrans_blend.wgsl"), include_str!("dual.wgsl")].join("\n")
}

/// The op's pipelines, built once per device.
pub(crate) struct Pipelines {
    layout: wgpu::BindGroupLayout,
    /// In order: the lightness and the sigmoid, the opening's four
    /// passes, the blur's two, and the blend.
    passes: [wgpu::ComputePipeline; 9],
    /// The border laid over a band of a detail result kept on the
    /// device, before the passes.
    border: wgpu::ComputePipeline,
}

impl Pipelines {
    pub(crate) fn new(device: &wgpu::Device) -> Self {
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("xtrans blend"),
            source: wgpu::ShaderSource::Wgsl(source().into()),
        });
        let layout = layout_at(
            device,
            "xtrans blend",
            &[
                (0, uniform(false)),
                (1, STORAGE_BUFFER_READ),
                (2, STORAGE_BUFFER),
                (3, STORAGE_BUFFER),
                (4, STORAGE_BUFFER),
                (5, STORAGE_BUFFER),
                (6, STORAGE_BUFFER_READ),
                (7, STORAGE_BUFFER_READ),
            ],
        );
        let pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("xtrans blend"),
            bind_group_layouts: &[Some(&layout)],
            ..Default::default()
        });
        let make = |entry: &str| pipeline(device, &module, &pl, entry);
        Self {
            passes: [
                "dual_lightness",
                "dual_mask",
                "xtrans_shrink_rows",
                "xtrans_shrink_columns",
                "xtrans_grow_rows",
                "xtrans_grow_columns",
                "dual_blur_rows",
                "dual_blur_columns",
                "xtrans_blend",
            ]
            .map(make),
            border: make("xtrans_border"),
            layout,
        }
    }
}

impl Context {
    /// [`greycard_core::develop::dual::blend_xtrans_bilinear`] on the
    /// GPU: bilinear blended into `detail`, an X-Trans demosaic's
    /// interleaved RGB of `samples`, where the picture is flat, by
    /// `contrast` as the reference takes it. A frame under 16 a side,
    /// or one whose bands the device cannot hold, is
    /// [`Error::Unsupported`]. The blend is made into a picture of its
    /// own that takes `detail`'s place at the end, so after any error
    /// `detail` is as it came, for the caller to run the reference on.
    pub fn blend_xtrans_bilinear(
        &self,
        detail: &mut Vec<f32>,
        samples: &[f32],
        width: usize,
        height: usize,
        pattern: &CfaPattern,
        contrast: DualContrast,
    ) -> Result<()> {
        self.blend_xtrans_floored(detail, samples, width, height, pattern, contrast, 0.0)
    }

    /// [`greycard_core::develop::dual::blend_mimizan_bilinear`] on the
    /// GPU: [`Context::blend_xtrans_bilinear`] into Mimizan's result,
    /// with Mimizan's floor.
    pub fn blend_mimizan_bilinear(
        &self,
        mimizan: &mut Vec<f32>,
        samples: &[f32],
        width: usize,
        height: usize,
        pattern: &CfaPattern,
        contrast: DualContrast,
    ) -> Result<()> {
        self.blend_xtrans_floored(
            mimizan,
            samples,
            width,
            height,
            pattern,
            contrast,
            MIMIZAN_FLOOR,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn blend_xtrans_floored(
        &self,
        detail: &mut Vec<f32>,
        samples: &[f32],
        width: usize,
        height: usize,
        pattern: &CfaPattern,
        contrast: DualContrast,
        floor: f32,
    ) -> Result<()> {
        if !pattern.is_xtrans() {
            return Err(Error::Unsupported(format!(
                "the X-Trans blend takes an X-Trans mosaic, not {pattern}"
            )));
        }
        if samples.len() != width * height || detail.len() != width * height * 3 {
            return Err(Error::Unsupported(format!(
                "a {width}x{height} blend given {} samples and {} values",
                samples.len(),
                detail.len()
            )));
        }
        if width < MIN_SIDE || height < MIN_SIDE {
            return Err(Error::Unsupported(format!(
                "a {width}x{height} blend is the CPU's"
            )));
        }
        let (threshold, _) = threshold_for(contrast, detail, width, height);
        if threshold.is_zero() || floor >= 1.0 {
            return Ok(());
        }
        self.memory.room(width, height)?;
        let rows = self.blend_rows(width, height)?;
        // Into a picture of its own, which takes the detail's place only
        // once every band has landed: on any error the detail is as it
        // came, for the reference's blend.
        let mut out = vec![0f32; detail.len()];
        self.scoped("blending the X-Trans demosaic", || {
            self.blend_bands(
                Source::Host(detail),
                &mut out,
                samples,
                width,
                height,
                pattern,
                &threshold,
                floor,
                rows,
            )
        })?;
        *detail = out;
        Ok(())
    }

    /// [`greycard_core::develop::dual::demosaic_markesteijn_bilinear`]
    /// on the GPU: Markesteijn's three passes ([`Context::demosaic_markesteijn`],
    /// the reference's to the bit), then the blend into them
    /// ([`Context::blend_xtrans_bilinear`]). Under a threshold that
    /// does not read the detail, Markesteijn's result stays on the
    /// device and the blend's bands start from it, its border (the
    /// CPU's, [`fill_border`]) sent up beside it: only the blend comes
    /// back. Under the automatic search the detail comes back for it,
    /// and goes up again with the blend.
    ///
    /// Short of what the frame kept on the device takes, or failing
    /// there in any way but a lost device, Markesteijn runs again and
    /// comes back for the blend; and where the device's blend into it
    /// declines or fails in any way but a lost device, the reference's
    /// takes Markesteijn's result as it came. Only Markesteijn's own
    /// errors on the way back, and a lost device, are the caller's.
    pub fn demosaic_markesteijn_bilinear(
        &self,
        samples: &[f32],
        width: usize,
        height: usize,
        pattern: &CfaPattern,
        contrast: DualContrast,
    ) -> Result<Vec<f32>> {
        let on_host = || -> Result<Vec<f32>> {
            let mut rgb =
                self.demosaic_markesteijn(samples, width, height, pattern, Passes::Three)?;
            self.blend_or_reference(&mut rgb, samples, width, height, pattern, contrast)?;
            Ok(rgb)
        };
        if threshold_reads_detail(contrast)
            || !pattern.is_xtrans()
            || samples.len() != width * height
            || width.min(height) < MIN_SIDE.max(MIN_SIZE)
        {
            return on_host();
        }
        let (threshold, _) = threshold_for(contrast, &[], width, height);
        if threshold.is_zero() {
            return self.demosaic_markesteijn(samples, width, height, pattern, Passes::Three);
        }
        // What can decline does so before Markesteijn runs, so it never
        // runs twice for it: the bands' rows, and the blend's pipelines,
        // whose build failing is the reference's blend's as a decline is.
        let rows = match self.blend_rows(width, height) {
            Ok(rows) => rows,
            Err(e) => return self.read_back_after(e, on_host),
        };
        if let Err(e) = self.xtrans_blend_pipelines() {
            return self.read_back_after(e, on_host);
        }
        let border = Passes::Three.border();
        let mut out = vec![0f32; width * height * 3];
        fill_border(samples, width, height, pattern, Passes::Three, &mut out);
        let strips = border_strips(&out, width, height, border);
        // The frame is let go of at the scope's end, before any retry.
        let kept = self.scoped("demosaicing with Markesteijn and blending", || {
            let frame = self.frame(width, height);
            self.markesteijn_into_frame(samples, width, height, pattern, &frame)?;
            self.blend_bands(
                Source::Kept(Kept {
                    frame: &frame,
                    strips: &strips,
                    border,
                }),
                &mut out,
                samples,
                width,
                height,
                pattern,
                &threshold,
                0.0,
                rows,
            )
        });
        match kept {
            Ok(()) => Ok(out),
            Err(e) => self.read_back_after(e, on_host),
        }
    }

    /// The read-back way after the kept one declined or failed with
    /// `e`; a lost device is the caller's.
    fn read_back_after(
        &self,
        e: Error,
        on_host: impl FnOnce() -> Result<Vec<f32>>,
    ) -> Result<Vec<f32>> {
        match e {
            Error::Lost(_) => Err(e),
            Error::Unsupported(why) => {
                log::debug!("Markesteijn's result back to the host for the blend: {why}");
                on_host()
            }
            e => {
                log::info!("Markesteijn's result back to the host for the blend: {e}");
                on_host()
            }
        }
    }

    /// The device's blend into `rgb`, or the reference's where the
    /// device declines it or fails in any way but a lost device, which
    /// leaves `rgb` as it came ([`Context::blend_xtrans_bilinear`]).
    fn blend_or_reference(
        &self,
        rgb: &mut Vec<f32>,
        samples: &[f32],
        width: usize,
        height: usize,
        pattern: &CfaPattern,
        contrast: DualContrast,
    ) -> Result<()> {
        match self.blend_xtrans_bilinear(rgb, samples, width, height, pattern, contrast) {
            Ok(()) => return Ok(()),
            Err(e @ Error::Lost(_)) => return Err(e),
            Err(Error::Unsupported(why)) => log::debug!("the X-Trans blend on the CPU: {why}"),
            Err(e) => log::info!("the X-Trans blend on the CPU: {e}"),
        }
        blend_xtrans_bilinear(rgb, samples, width, height, pattern, contrast)
            .map(drop)
            .map_err(|e| Error::Unsupported(e.to_string()))
    }

    /// The rows a band holds, its halo with it, as the Bayer
    /// demosaic's bands are sized; [`Context::limit_demosaic_bands`]
    /// limits these too.
    fn blend_rows(&self, width: usize, height: usize) -> Result<usize> {
        let limits = self.device.limits();
        let binding = limits
            .max_storage_buffer_binding_size
            .min(limits.max_buffer_size);
        let w = width as u64;
        let most = match self
            .demosaic_rows
            .load(std::sync::atomic::Ordering::Relaxed)
        {
            r if r > 2 * HALO => r as u64,
            _ => u64::MAX,
        };
        let rows = (binding / (w * 12))
            .min(BAND_BYTES / (w * 4 * FLOATS_A_SITE))
            .min(most)
            .min(height as u64) as usize;
        if rows < height && rows < 2 * HALO + 1 {
            return Err(Error::Unsupported(format!(
                "a {width}x{height} blend: {rows} rows a band is too few for the halo"
            )));
        }
        Ok(rows)
    }

    /// The bands of one run from `source` into `out`, the whole frame's
    /// interleaved RGB.
    #[allow(clippy::too_many_arguments)]
    fn blend_bands(
        &self,
        source: Source,
        out: &mut [f32],
        samples: &[f32],
        width: usize,
        height: usize,
        pattern: &CfaPattern,
        threshold: &Threshold,
        floor: f32,
        rows: usize,
    ) -> Result<()> {
        let kept = match &source {
            Source::Host(_) => None,
            Source::Kept(kept) => Some(kept),
        };
        let p = self.xtrans_blend_pipelines()?;
        let kernel = blur_kernel(MASK_BLUR_SIGMA);
        debug_assert_eq!(kernel.len(), KERNEL_TAPS);
        let consts: Vec<f32> = kernel.iter().chain(&threshold.table()).copied().collect();
        let rgb_index = |y: usize, x: usize| {
            pattern
                .color_at(y, x)
                .rgb_index()
                .expect("an X-Trans pattern is RGB") as u32
        };

        let n = (width * rows) as u64;
        let buffer = |label: &str, size: u64, usage: wgpu::BufferUsages| {
            self.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(label),
                size: size.max(4),
                usage,
                mapped_at_creation: false,
            })
        };
        use wgpu::BufferUsages as U;
        let params = buffer(
            "xtrans blend params",
            std::mem::size_of::<Params>() as u64,
            U::UNIFORM | U::COPY_DST,
        );
        let mosaic = buffer("xtrans blend mosaic", n * 4, U::STORAGE | U::COPY_DST);
        let planes = ["xtrans blend a", "xtrans blend b", "xtrans blend d"]
            .map(|label| buffer(label, n * 4, U::STORAGE));
        let rgb = buffer(
            "xtrans blend rgb",
            n * 12,
            U::STORAGE | U::COPY_SRC | U::COPY_DST,
        );
        let consts_buf = buffer(
            "xtrans blend consts",
            (consts.len() * 4) as u64,
            U::STORAGE | U::COPY_DST,
        );
        self.queue
            .write_buffer(&consts_buf, 0, bytemuck::cast_slice(&consts));
        // The border of a detail result kept on the device; a float
        // unread otherwise.
        let strips = kept.as_ref().map_or(&[0.0f32][..], |k| k.strips);
        let border_buf = buffer(
            "xtrans blend border",
            (strips.len() * 4) as u64,
            U::STORAGE | U::COPY_DST,
        );
        self.queue
            .write_buffer(&border_buf, 0, bytemuck::cast_slice(strips));
        fn whole(binding: u32, b: &wgpu::Buffer) -> wgpu::BindGroupEntry<'_> {
            wgpu::BindGroupEntry {
                binding,
                resource: b.as_entire_binding(),
            }
        }
        let bind = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("xtrans blend"),
            layout: &p.layout,
            entries: &[
                whole(0, &params),
                whole(1, &mosaic),
                whole(2, &planes[0]),
                whole(3, &planes[1]),
                whole(4, &planes[2]),
                whole(5, &rgb),
                whole(6, &consts_buf),
                whole(7, &border_buf),
            ],
        });

        let row = width * 3;
        let row_bytes = (row * 4) as u64;
        let step = if rows == height {
            height
        } else {
            rows - 2 * HALO
        };
        let bands: Vec<(usize, usize)> = (0..height)
            .step_by(step)
            .map(|y0| (y0, (y0 + step).min(height)))
            .collect();
        let top_of = |k: usize| bands[k].0.saturating_sub(HALO);
        // Two staging buffers for a band's interior, so a band runs
        // while the one before it is unpacked.
        let staging: [wgpu::Buffer; 2] = std::array::from_fn(|_| {
            buffer(
                "xtrans blend read back",
                step as u64 * row_bytes,
                U::COPY_DST | U::MAP_READ,
            )
        });
        let mut up = 0u64;
        let submit = |k: usize, up: &mut u64| {
            let (y0, y1) = bands[k];
            let (top, bottom) = (top_of(k), (y1 + HALO).min(height));
            let band = bottom - top;
            self.queue.write_buffer(
                &mosaic,
                0,
                bytemuck::cast_slice(&samples[top * width..bottom * width]),
            );
            let mut encoder = self.encoder("xtrans blend");
            match &source {
                Source::Kept(kept) => {
                    kept.frame.copy_out(&mut encoder, top, bottom, &rgb, 0);
                    *up += (band * width * 4) as u64;
                }
                Source::Host(detail) => {
                    self.queue.write_buffer(
                        &rgb,
                        0,
                        bytemuck::cast_slice(&detail[top * row..bottom * row]),
                    );
                    *up += (band * width * 16) as u64;
                }
            }
            let mut colors = [[0u32; 4]; 9];
            for (i, c) in colors.as_flattened_mut().iter_mut().enumerate() {
                *c = rgb_index(top + i / 6, i % 6);
            }
            self.queue.write_buffer(
                &params,
                0,
                bytemuck::bytes_of(&Params {
                    size: [width as u32, band as u32],
                    floor,
                    grow: XTRANS_GROW as u32,
                    top: top as u32,
                    frame_h: height as u32,
                    border: kept.as_ref().map_or(0, |k| k.border as u32),
                    pad: 0,
                    colors,
                }),
            );
            {
                let mut pass = encoder.begin_compute_pass(&Default::default());
                pass.set_bind_group(0, &bind, &[]);
                let (gx, gy) = (groups(width as u32, 16), groups(band as u32, 16));
                if kept.is_some() {
                    pass.set_pipeline(&p.border);
                    pass.dispatch_workgroups(gx, gy, 1);
                }
                for kernel in &p.passes {
                    pass.set_pipeline(kernel);
                    pass.dispatch_workgroups(gx, gy, 1);
                }
            }
            let (offset, bytes) = ((y0 - top) as u64 * row_bytes, (y1 - y0) as u64 * row_bytes);
            encoder.copy_buffer_to_buffer(&rgb, offset, &staging[k % 2], 0, bytes);
            let submitted = self.queue.submit(Some(encoder.finish()));
            let (tx, rx) = std::sync::mpsc::channel();
            staging[k % 2]
                .slice(..bytes)
                .map_async(wgpu::MapMode::Read, move |r| {
                    let _ = tx.send(r);
                });
            (submitted, rx)
        };

        let mut pending = VecDeque::with_capacity(2);
        for k in 0..2.min(bands.len()) {
            pending.push_back(submit(k, &mut up));
        }
        for k in 0..bands.len() {
            let (submitted, landed) = pending.pop_front().expect("band in flight");
            self.wait_for(submitted)?;
            let (y0, y1) = bands[k];
            let staged = &staging[k % 2];
            let bytes = (y1 - y0) as u64 * row_bytes;
            self.landed(&landed, staged.slice(..bytes))?
                .map_err(|e| Error::ReadBack(e.to_string()))?;
            let data = staged
                .slice(..bytes)
                .get_mapped_range()
                .map_err(|e| Error::ReadBack(e.to_string()))?;
            crate::demosaic::copy_back(&mut out[y0 * row..y1 * row], bytemuck::cast_slice(&data));
            drop(data);
            staged.unmap();
            if k + 2 < bands.len() {
                pending.push_back(submit(k + 2, &mut up));
            }
        }
        self.count_demosaic_traffic(false, up);
        self.count_demosaic_traffic(true, (out.len() * 4) as u64);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    /// The module parses and validates without a device.
    #[test]
    fn the_shader_parses_and_validates() {
        let source = super::source();
        let module = naga::front::wgsl::parse_str(&source)
            .unwrap_or_else(|e| panic!("xtrans blend:\n{}", e.emit_to_string(&source)));
        naga::valid::Validator::new(
            naga::valid::ValidationFlags::all(),
            naga::valid::Capabilities::all(),
        )
        .validate(&module)
        .unwrap_or_else(|e| panic!("xtrans blend: {e:?}"));
    }

    /// The uniform sits where the WGSL puts it.
    #[test]
    fn the_params_are_laid_out_as_the_shader_reads_them() {
        use super::Params;
        use std::mem::offset_of;
        assert_eq!(offset_of!(Params, size), 0);
        assert_eq!(offset_of!(Params, floor), 8);
        assert_eq!(offset_of!(Params, grow), 12);
        assert_eq!(offset_of!(Params, top), 16);
        assert_eq!(offset_of!(Params, frame_h), 20);
        assert_eq!(offset_of!(Params, border), 24);
        assert_eq!(offset_of!(Params, colors), 32);
    }

    /// The blur kernel has the taps `dual.wgsl` unrolls.
    #[test]
    fn the_mask_s_blur_has_the_shader_s_taps() {
        let kernel = super::blur_kernel(super::MASK_BLUR_SIGMA);
        assert_eq!(kernel.len(), super::KERNEL_TAPS);
    }
}
