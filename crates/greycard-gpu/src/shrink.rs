//! The viewport's texture shrunk by a whole factor on the GPU before it
//! is read back: `greycard_render::reduce::reduce_halves` over the whole
//! texture, a thread an output pixel in `shrink.wgsl`. The edit's
//! pictures are made from the developed picture at about 2048 on its
//! long edge; read back whole, a 40 MP frame's halves are 320 MB over
//! the bus for a picture of 35 MB, and the shrink on the CPU after.
//! Shrunk here, the read back is the reduced picture in full floats.

use greycard_core::image::WorkingImage;

use crate::plumbing::{
    PICTURE_OUT, SAMPLED, Uniforms, groups, layout, picture_texture, pipeline, uniform,
};
use crate::{Context, Error, Result};

/// The shader's uniform, laid out as WGSL lays it out.
#[repr(C)]
#[derive(Clone, Copy, Default, bytemuck::Pod, bytemuck::Zeroable)]
struct Params {
    size: [u32; 2],
    factor: u32,
    _pad: u32,
}

/// The op's pipeline, built once per device.
pub(crate) struct Pipelines {
    layout: wgpu::BindGroupLayout,
    shrink: wgpu::ComputePipeline,
}

impl Pipelines {
    pub(crate) fn new(device: &wgpu::Device) -> Self {
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("shrink"),
            source: wgpu::ShaderSource::Wgsl(include_str!("shrink.wgsl").into()),
        });
        let layout = layout(device, "shrink", &[uniform(true), SAMPLED, PICTURE_OUT]);
        let pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("shrink"),
            bind_group_layouts: &[Some(&layout)],
            ..Default::default()
        });
        Self {
            shrink: pipeline(device, &module, &pl, "shrink"),
            layout,
        }
    }
}

impl Context {
    /// A texture made by [`viewport_texture`](Self::viewport_texture)
    /// box-averaged by `factor` each way and read back, its alpha
    /// dropped: what reading it whole with
    /// [`read_viewport_rows`](Self::read_viewport_rows) and averaging
    /// it with `greycard_render::reduce::reduce_halves` gives, to
    /// rounding. The sides are the texture's over `factor`, rounded
    /// down; the texels past the last whole block are left out.
    pub fn read_viewport_shrunk(
        &self,
        texture: &wgpu::Texture,
        factor: u32,
    ) -> Result<WorkingImage> {
        let factor = factor.max(1);
        let (w, h) = (texture.width() / factor, texture.height() / factor);
        if w == 0 || h == 0 {
            return Err(Error::Unsupported(format!(
                "a {}x{} picture shrunk by {factor}",
                texture.width(),
                texture.height()
            )));
        }
        let (w, h) = self.fits(w as usize, h as usize)?;
        let pipelines = build_pipelines(self)?;
        let shrunk = self.scoped("shrinking the viewport's picture", || {
            let shrunk = picture_texture(
                &self.device,
                "the viewport's picture, shrunk",
                (w, h),
                wgpu::TextureUsages::STORAGE_BINDING | wgpu::TextureUsages::COPY_SRC,
            );
            let uniforms = Uniforms::new(&self.device, "shrink params", 1);
            let slot = uniforms.push(
                &self.queue,
                &Params {
                    size: [w, h],
                    factor,
                    _pad: 0,
                },
            );
            let src = texture.create_view(&Default::default());
            let dst = crate::plumbing::picture_view(&shrunk);
            let bind = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("shrink"),
                layout: &pipelines.layout,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: uniforms.binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::TextureView(&src),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: wgpu::BindingResource::TextureView(&dst),
                    },
                ],
            });
            let mut encoder = self.encoder("shrink");
            {
                let mut pass = encoder.begin_compute_pass(&Default::default());
                pass.set_pipeline(&pipelines.shrink);
                pass.set_bind_group(0, &bind, &[slot]);
                pass.dispatch_workgroups(groups(w, 16), groups(h, 16), 1);
            }
            self.queue.submit(Some(encoder.finish()));
            Ok(shrunk)
        })?;
        let mut data = vec![0f32; w as usize * h as usize * 3];
        self.read_rows_into(&shrunk, w, 0, &mut data)?;
        WorkingImage::from_data(w as usize, h as usize, data)
            .map_err(|e| Error::ReadBack(e.to_string()))
    }
}

fn build_pipelines(ctx: &Context) -> Result<&Pipelines> {
    crate::build_once(
        &ctx.shrink,
        &ctx.device,
        "building the shrink's pipeline",
        || Pipelines::new(&ctx.device),
    )
}

#[cfg(test)]
mod tests {
    /// The shader parses and validates without a device.
    #[test]
    fn the_shader_parses_and_validates() {
        let source = include_str!("shrink.wgsl");
        let module = naga::front::wgsl::parse_str(source)
            .unwrap_or_else(|e| panic!("shrink.wgsl:\n{}", e.emit_to_string(source)));
        naga::valid::Validator::new(
            naga::valid::ValidationFlags::all(),
            naga::valid::Capabilities::all(),
        )
        .validate(&module)
        .unwrap_or_else(|e| panic!("shrink.wgsl: {e:?}"));
    }

    /// The uniform sits where the WGSL puts it.
    #[test]
    fn the_params_are_laid_out_as_the_shader_reads_them() {
        use super::Params;
        use std::mem::offset_of;
        assert_eq!(offset_of!(Params, size), 0);
        assert_eq!(offset_of!(Params, factor), 8);
        assert_eq!(std::mem::size_of::<Params>(), 16);
    }
}
