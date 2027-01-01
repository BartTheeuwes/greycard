//! The lens correction on the GPU: `greycard_core::develop::lens::correct`
//! with the same models, the same Catmull-Rom resample, the same edges
//! and the same vignetting gain, a thread a pixel in `lens.wgsl`. The
//! magnification and the stats are the reference's own functions on
//! the CPU.
//!
//! The picture goes up in full floats, as [`Context::upload`] puts it,
//! and comes back the same: the result is the base the worker keeps on
//! the CPU, which the guide, the retouch and the export read, so there
//! are no halves on this path. The output is made a band of rows at a
//! time into a texture of about 64 MB, each band read back while the
//! next is drawn, so the run holds the input (540 MB at 45 MP) and
//! two bands rather than a second whole frame.
//!
//! Corrections one after another ([`Context::correct_lenses`]) go up
//! once and come back once: each but the last is drawn into a second
//! picture on the device, which the next reads. So a run of them holds
//! one picture more than a single one does, 12 bytes a pixel, however
//! many they are.

use greycard_core::develop::lens::{Distortion, LensCorrection, LensStats};
use greycard_core::image::WorkingImage;
use rayon::prelude::*;

use crate::plumbing::{
    PICTURE, PICTURE_OUT, Uniforms, groups, layout, layout_at, picture_texture, picture_view,
    pipeline, storage_texture, uniform,
};
use crate::{Context, Error, Result, build_once};

/// The shader's uniform, laid out as WGSL lays it out.
#[repr(C)]
#[derive(Clone, Copy, Default, bytemuck::Pod, bytemuck::Zeroable)]
struct Params {
    size: [u32; 2],
    y0: u32,
    distortion: u32,
    dims: [f32; 2],
    scale: f32,
    radius_scale: f32,
    vignetting_scale: f32,
    ca: u32,
    vignetting: u32,
    moves: u32,
    dist: [f32; 4],
    dist2: [f32; 4],
    red: [f32; 4],
    blue: [f32; 4],
    vig: [f32; 4],
}

const _: () = assert!(std::mem::size_of::<Params>() == 128);

impl Params {
    fn new(correction: &LensCorrection, width: u32, height: u32, scale: f32) -> Self {
        let mut p = Params {
            size: [width, height],
            dims: [width as f32, height as f32],
            scale,
            radius_scale: correction.radius_scale,
            vignetting_scale: correction.vignetting_scale,
            moves: u32::from(correction.moves()),
            ..Default::default()
        };
        match correction.distortion {
            None => {}
            Some(Distortion::Poly3 { k1 }) => {
                p.distortion = 1;
                p.dist[0] = k1;
            }
            Some(Distortion::Poly5 { k1, k2 }) => {
                p.distortion = 2;
                p.dist[..2].copy_from_slice(&[k1, k2]);
            }
            Some(Distortion::Ptlens { a, b, c }) => {
                p.distortion = 3;
                p.dist[..3].copy_from_slice(&[a, b, c]);
            }
            Some(Distortion::Acm { k, focal_scale }) => {
                p.distortion = 4;
                p.dist.copy_from_slice(&k[..4]);
                p.dist2[0] = k[4];
                p.dist2[1] = focal_scale;
            }
        }
        if let Some(ca) = correction.chromatic_aberration {
            p.ca = 1;
            p.red[..3].copy_from_slice(&ca.red);
            p.blue[..3].copy_from_slice(&ca.blue);
        }
        if let Some(v) = correction.vignetting {
            p.vignetting = 1;
            p.vig[..3].copy_from_slice(&v.k);
        }
        p
    }
}

/// The op's pipeline, built once per device.
pub(crate) struct Pipelines {
    layout: wgpu::BindGroupLayout,
    correct: wgpu::ComputePipeline,
}

impl Pipelines {
    pub(crate) fn new(device: &wgpu::Device) -> Self {
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("lens"),
            source: wgpu::ShaderSource::Wgsl(include_str!("lens.wgsl").into()),
        });
        let layout = layout(
            device,
            "lens",
            &[
                uniform(true),
                PICTURE,
                storage_texture(
                    wgpu::TextureFormat::Rgba32Float,
                    wgpu::StorageTextureAccess::WriteOnly,
                ),
            ],
        );
        let pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("lens"),
            bind_group_layouts: &[Some(&layout)],
            ..Default::default()
        });
        Self {
            correct: pipeline(device, &module, &pl, "correct"),
            layout,
        }
    }
}

/// The pipeline of a correction with another after it, built the first
/// time two are run at once.
pub(crate) struct Whole {
    layout: wgpu::BindGroupLayout,
    correct: wgpu::ComputePipeline,
}

impl Whole {
    fn new(device: &wgpu::Device) -> Self {
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("lens whole"),
            source: wgpu::ShaderSource::Wgsl(include_str!("lens.wgsl").into()),
        });
        let layout = layout_at(
            device,
            "lens whole",
            &[(0, uniform(true)), (1, PICTURE), (3, PICTURE_OUT)],
        );
        let pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("lens whole"),
            bind_group_layouts: &[Some(&layout)],
            ..Default::default()
        });
        Self {
            correct: pipeline(device, &module, &pl, "correct_whole"),
            layout,
        }
    }
}

/// The bytes a band of output is drawn in, about.
const BAND_BYTES: u32 = 64 << 20;

impl Context {
    /// [`greycard_core::develop::lens::correct`] on the GPU: the same
    /// signature and contract, the picture uploaded, corrected and read
    /// back. A picture wider or taller than the device takes is
    /// [`Error::Unsupported`]; a device error is [`Error::Gpu`].
    pub fn correct_lens(
        &self,
        image: &WorkingImage,
        correction: &LensCorrection,
    ) -> Result<(WorkingImage, LensStats)> {
        self.correct_lens_in_bands(image, correction, None)
    }

    /// [`Context::correct_lens`] drawn `band_rows` rows at a time
    /// rather than about 64 MB: for the tests, which check that the
    /// bands meet without a seam.
    #[doc(hidden)]
    pub fn correct_lens_in_bands(
        &self,
        image: &WorkingImage,
        correction: &LensCorrection,
        band_rows: Option<u32>,
    ) -> Result<(WorkingImage, LensStats)> {
        let (out, stats) = self.correct_lenses_at_once(image, &[*correction], band_rows)?;
        Ok((out, stats[0]))
    }

    /// `corrections` one after another, as [`Context::correct_lens`]
    /// makes each of what the one before it made, to the bit: the
    /// picture uploaded once and read back once. A card without the
    /// memory for the second picture that takes makes them one trip
    /// each. No corrections give the picture back.
    pub fn correct_lenses(
        &self,
        image: &WorkingImage,
        corrections: &[LensCorrection],
    ) -> Result<(WorkingImage, Vec<LensStats>)> {
        match self.correct_lenses_at_once(image, corrections, None) {
            Err(Error::OutOfMemory { error, .. }) if corrections.len() > 1 => {
                log::debug!(
                    "{} lens corrections at once: {error}; a trip each",
                    corrections.len()
                );
            }
            made => return made,
        }
        let mut stats = Vec::with_capacity(corrections.len());
        let mut out: Option<WorkingImage> = None;
        for c in corrections {
            let (made, s) = self.correct_lens(out.as_ref().unwrap_or(image), c)?;
            out = Some(made);
            stats.push(s);
        }
        Ok((out.expect("more than one correction"), stats))
    }

    fn correct_lenses_at_once(
        &self,
        image: &WorkingImage,
        corrections: &[LensCorrection],
        band_rows: Option<u32>,
    ) -> Result<(WorkingImage, Vec<LensStats>)> {
        if corrections.is_empty() {
            return Ok((image.clone(), Vec::new()));
        }
        let (w, h) = self.fits(image.width, image.height)?;
        // The reference's own decisions, on the CPU.
        let (wf, hf) = (image.width as f32, image.height as f32);
        let (params, stats): (Vec<Params>, Vec<LensStats>) = corrections
            .iter()
            .map(|c| {
                let scale = c.scale_for(wf, hf);
                let stats = LensStats {
                    scale,
                    resampled: c.moves(),
                    corner_gain: c.vignetting.map(|_| c.gain_at(0.0, 0.0, wf, hf)),
                };
                (Params::new(c, w, h, scale), stats)
            })
            .unzip();
        let whole = (params.len() > 1)
            .then(|| {
                build_once(
                    &self.lens_whole,
                    &self.device,
                    "building the pipeline of two lens corrections",
                    || Whole::new(&self.device),
                )
            })
            .transpose()?;
        let data = self.scoped("correcting the lens", || {
            self.correct_lens_unscoped(image, &params, whole, (w, h), band_rows)
        })?;
        let out = WorkingImage::from_data(image.width, image.height, data)
            .map_err(|e| Error::ReadBack(e.to_string()))?;
        Ok((out, stats))
    }

    /// Each of `params` but the last drawn from `input` into a second
    /// picture and back again in turn: the picture the last reads.
    fn correct_whole(
        &self,
        whole: &Whole,
        input: wgpu::Texture,
        params: &[Params],
        (w, h): (u32, u32),
        band: u32,
    ) -> Result<wgpu::Texture> {
        // Whole workgroups, so no two bands write a row.
        let band = band.next_multiple_of(16);
        let uniforms = Uniforms::new(
            &self.device,
            "lens whole params",
            params.len() as u64 * u64::from(h.div_ceil(band)),
        );
        let mut from = input;
        let mut to = picture_texture(
            &self.device,
            "lens corrected, full floats",
            (w, h),
            wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::STORAGE_BINDING,
        );
        let mut before = None;
        for params in params {
            let bind = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("lens whole"),
                layout: &whole.layout,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: uniforms.binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::TextureView(&picture_view(&from)),
                    },
                    wgpu::BindGroupEntry {
                        binding: 3,
                        resource: wgpu::BindingResource::TextureView(&picture_view(&to)),
                    },
                ],
            });
            for y0 in (0..h).step_by(band as usize) {
                let slot = uniforms.push(&self.queue, &Params { y0, ..*params });
                let mut encoder = self.encoder("lens whole");
                {
                    let mut pass = encoder.begin_compute_pass(&Default::default());
                    pass.set_pipeline(&whole.correct);
                    pass.set_bind_group(0, &bind, &[slot]);
                    pass.dispatch_workgroups(groups(w, 16), groups(band.min(h - y0), 16), 1);
                }
                let drawn = self.queue.submit(Some(encoder.finish()));
                // Two bands in hand at most, as the last correction's.
                if let Some(before) = before.replace(drawn) {
                    self.wait_for(before)?;
                }
            }
            std::mem::swap(&mut from, &mut to);
        }
        Ok(from)
    }

    fn correct_lens_unscoped(
        &self,
        image: &WorkingImage,
        params: &[Params],
        whole: Option<&Whole>,
        (w, h): (u32, u32),
        band_rows: Option<u32>,
    ) -> Result<Vec<f32>> {
        let mut usage = wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST;
        // A third correction is drawn over the upload.
        if params.len() > 2 {
            usage |= wgpu::TextureUsages::STORAGE_BINDING;
        }
        let mut input = self.upload_data(&image.data, w, h, usage)?.texture;
        let row = (w * 16).div_ceil(256) * 256;
        let band = band_rows.unwrap_or(BAND_BYTES / row).clamp(1, h);
        let bands = h.div_ceil(band);
        let (params, first) = params.split_last().expect("a correction to make");
        if let Some(whole) = whole {
            input = self.correct_whole(whole, input, first, (w, h), band)?;
        }
        let target = self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("lens band"),
            size: wgpu::Extent3d {
                width: w,
                height: band,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba32Float,
            usage: wgpu::TextureUsages::STORAGE_BINDING | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let uniforms = Uniforms::new(&self.device, "lens params", u64::from(bands));
        let src_view = picture_view(&input);
        let dst_view = target.create_view(&Default::default());
        let bind = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("lens"),
            layout: &self.lens.layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: uniforms.binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(&src_view),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::TextureView(&dst_view),
                },
            ],
        });
        // Two staging buffers, so a band is drawn and copied while the
        // one before it is unpacked.
        let staging: [wgpu::Buffer; 2] = std::array::from_fn(|_| {
            self.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("lens read back"),
                size: u64::from(row) * u64::from(band),
                usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
                mapped_at_creation: false,
            })
        });
        let width = w as usize;
        let mut out = vec![0f32; width * h as usize * 3];
        let submit = |i: u32| {
            let y0 = i * band;
            let rows = band.min(h - y0);
            let slot = uniforms.push(&self.queue, &Params { y0, ..*params });
            let mut encoder = self.encoder("lens");
            {
                let mut pass = encoder.begin_compute_pass(&Default::default());
                pass.set_pipeline(&self.lens.correct);
                pass.set_bind_group(0, &bind, &[slot]);
                pass.dispatch_workgroups(groups(w, 16), groups(rows, 16), 1);
            }
            encoder.copy_texture_to_buffer(
                wgpu::TexelCopyTextureInfo {
                    texture: &target,
                    mip_level: 0,
                    origin: wgpu::Origin3d::ZERO,
                    aspect: wgpu::TextureAspect::All,
                },
                wgpu::TexelCopyBufferInfo {
                    buffer: &staging[i as usize % 2],
                    layout: wgpu::TexelCopyBufferLayout {
                        offset: 0,
                        bytes_per_row: Some(row),
                        rows_per_image: Some(rows),
                    },
                },
                wgpu::Extent3d {
                    width: w,
                    height: rows,
                    depth_or_array_layers: 1,
                },
            );
            self.queue.submit(Some(encoder.finish()));
            let (tx, rx) = std::sync::mpsc::channel();
            staging[i as usize % 2]
                .slice(..u64::from(row) * u64::from(rows))
                .map_async(wgpu::MapMode::Read, move |r| {
                    let _ = tx.send(r);
                });
            rx
        };
        let mut pending = submit(0);
        for i in 0..bands {
            self.wait()?;
            let y0 = (i * band) as usize;
            let rows = band.min(h - i * band) as usize;
            let buffer = &staging[i as usize % 2];
            let slice = buffer.slice(..u64::from(row) * rows as u64);
            self.landed(&pending, slice)?
                .map_err(|e| Error::ReadBack(e.to_string()))?;
            // The band after this one into the other buffer, drawn
            // while this one is unpacked.
            let next = (i + 1 < bands).then(|| submit(i + 1));
            let data = slice
                .get_mapped_range()
                .map_err(|e| Error::ReadBack(e.to_string()))?;
            out[y0 * width * 3..(y0 + rows) * width * 3]
                .par_chunks_mut(width * 3)
                .zip(data.par_chunks(row as usize))
                .for_each(|(dst, src)| {
                    let src: &[f32] = bytemuck::cast_slice(&src[..width * 16]);
                    for (o, px) in dst
                        .as_chunks_mut::<3>()
                        .0
                        .iter_mut()
                        .zip(src.as_chunks::<4>().0)
                    {
                        *o = [px[0], px[1], px[2]];
                    }
                });
            drop(data);
            buffer.unmap();
            if let Some(rx) = next {
                pending = rx;
            }
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    /// The shader parses and validates without a device.
    #[test]
    fn the_shader_parses_and_validates() {
        let source = include_str!("lens.wgsl");
        let module = naga::front::wgsl::parse_str(source)
            .unwrap_or_else(|e| panic!("lens.wgsl:\n{}", e.emit_to_string(source)));
        naga::valid::Validator::new(
            naga::valid::ValidationFlags::all(),
            naga::valid::Capabilities::all(),
        )
        .validate(&module)
        .unwrap_or_else(|e| panic!("lens.wgsl: {e:?}"));
    }

    /// The uniform sits where the WGSL puts it.
    #[test]
    fn the_params_are_laid_out_as_the_shader_reads_them() {
        use super::Params;
        use std::mem::offset_of;
        let module =
            naga::front::wgsl::parse_str(include_str!("lens.wgsl")).expect("lens.wgsl parses");
        let (_, ty) = module
            .types
            .iter()
            .find(|(_, t)| t.name.as_deref() == Some("Params"))
            .expect("lens.wgsl has Params");
        let naga::TypeInner::Struct { members, span } = &ty.inner else {
            panic!("Params is not a struct");
        };
        assert_eq!(*span as usize, std::mem::size_of::<Params>());
        for (field, offset) in [
            ("size", offset_of!(Params, size)),
            ("y0", offset_of!(Params, y0)),
            ("distortion", offset_of!(Params, distortion)),
            ("dims", offset_of!(Params, dims)),
            ("scale", offset_of!(Params, scale)),
            ("radius_scale", offset_of!(Params, radius_scale)),
            ("vignetting_scale", offset_of!(Params, vignetting_scale)),
            ("ca", offset_of!(Params, ca)),
            ("vignetting", offset_of!(Params, vignetting)),
            ("moves", offset_of!(Params, moves)),
            ("dist", offset_of!(Params, dist)),
            ("dist2", offset_of!(Params, dist2)),
            ("red", offset_of!(Params, red)),
            ("blue", offset_of!(Params, blue)),
            ("vig", offset_of!(Params, vig)),
        ] {
            let member = members
                .iter()
                .find(|m| m.name.as_deref() == Some(field))
                .unwrap_or_else(|| panic!("Params.{field}"));
            assert_eq!(member.offset as usize, offset, "Params.{field}");
        }
    }
}
