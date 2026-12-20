//! Markesteijn's X-Trans demosaic on the GPU:
//! `greycard_core::develop::xtrans::demosaic_markesteijn` with the
//! same tiles, the same passes and the same order of operations, in
//! `xtrans.wgsl`. The reference is our port of RawTherapee's
//! `rtengine/xtrans_demosaic.cc` (GPL-3.0-or-later): Frank
//! Markesteijn's algorithm from Dave Coffin's dcraw, adapted to
//! RawTherapee and optimized by Ingo Weyrich; the algorithm, its
//! constants and its tiling are theirs.
//!
//! The reference's result depends on its tiles: a tile reads as zero
//! what it never wrote near its edges, and that reaches through the
//! derivatives and the homogeneity sums to the first sites it writes.
//! So the tiles are kept, 114 pixels stepping by 98: every buffer holds
//! a block a tile, a batch is a row of tiles (or as much of one as the
//! device binds), and each tile row's written rows come back as a band
//! of whole frame rows. Each of the reference's loops is a kernel with
//! a thread a site (the green bounds' loop, which keeps one entry for
//! two columns and lets the later write win, is a thread a row, as the
//! reference runs it); no loop reads what it writes itself, so the
//! threads' order does not show.
//!
//! What the GPU could do differently, it is kept from: every product
//! and sum is pinned so no compiler fuses a multiply into an add or
//! reorders a sum, and the final mean, the one division, is taken in
//! integers and rounded to nearest even, as the CPU's division rounds.
//! The rest is comparisons, minimums and maximums, exact on both. So
//! the result is the reference's to the bit, which the tests hold it
//! to. The border, a frame too small for a tile, and the ceiling are
//! the reference's own functions on the CPU.
//!
//! For the X-Trans blend the tile rows' bands can go into a frame kept
//! on the device instead of coming back (`markesteijn_into_frame`,
//! `xtrans_blend.rs`), the border then the caller's.
//!
//! The buffers are made for a call and reused across its batches:
//! 2.1 MB a tile with three passes, about 165 MB for a row of 79 tiles
//! at 40 MP, and two bands of about 10 MB to read back through.

use greycard_core::develop::xtrans::{
    MIN_SIZE, Passes, TS, TSH, ceiling, demosaic_markesteijn, fill_border, geometry, tile_starts,
    tile_writes,
};
use greycard_core::raw::CfaPattern;

use crate::plumbing::{
    SAMPLED, STORAGE_BUFFER, STORAGE_BUFFER_READ, Uniforms, groups, layout, pipeline, uniform,
};
use crate::{Context, Error, Result};

/// The shader's uniform, laid out as WGSL lays it out.
#[repr(C)]
#[derive(Clone, Copy, Default, bytemuck::Pod, bytemuck::Zeroable)]
struct Params {
    size: [u32; 2],
    top: u32,
    first: u32,
    count: u32,
    band_start: u32,
    ceiling: f32,
    ndir: u32,
    pass_index: u32,
    pad: [u32; 3],
}

const _: () = assert!(std::mem::size_of::<Params>() == 48);

/// Pixels of one direction of a tile.
const PLANE: u64 = (TS * TS) as u64;
/// A tile's derivatives' side.
const DW: u64 = TS as u64 - 10;

/// The most a batch's tile buffers take on the device, about.
const BATCH_BYTES: u64 = 320 << 20;

/// The mosaic goes up a strip at a time, between tile rows that read
/// it, and each strip ends on a multiple of this many rows. On an Apple
/// M5 Max a strip that ended elsewhere now and then left a block of the
/// texture holding values nobody wrote: at 8 rows still, at 16 and at
/// 32 never.
const STRIP_ROWS: usize = 16;

/// What a pass dispatches.
#[derive(Clone, Copy)]
enum Shape {
    /// A thread a site, 16x16 groups, z the tile.
    Sites,
    /// A thread a row, z the tile.
    Rows,
}

/// The op's pipelines, built once per device.
pub(crate) struct Pipelines {
    layout: wgpu::BindGroupLayout,
    bounds: wgpu::ComputePipeline,
    fill: wgpu::ComputePipeline,
    green: wgpu::ComputePipeline,
    copy: wgpu::ComputePipeline,
    refine: wgpu::ComputePipeline,
    solitary: wgpu::ComputePipeline,
    cross: wgpu::ComputePipeline,
    pairs: wgpu::ComputePipeline,
    derivative: wgpu::ComputePipeline,
    homogeneity: wgpu::ComputePipeline,
    output: wgpu::ComputePipeline,
}

impl Pipelines {
    pub(crate) fn new(device: &wgpu::Device) -> Self {
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("markesteijn"),
            source: wgpu::ShaderSource::Wgsl(include_str!("xtrans.wgsl").into()),
        });
        let layout = layout(
            device,
            "markesteijn",
            &[
                uniform(true),
                SAMPLED,
                STORAGE_BUFFER_READ,
                STORAGE_BUFFER,
                STORAGE_BUFFER,
                STORAGE_BUFFER,
                STORAGE_BUFFER,
                STORAGE_BUFFER,
            ],
        );
        let pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("markesteijn"),
            bind_group_layouts: &[Some(&layout)],
            ..Default::default()
        });
        let make = |entry: &str| pipeline(device, &module, &pl, entry);
        Self {
            bounds: make("bounds"),
            fill: make("fill"),
            green: make("green"),
            copy: make("copy"),
            refine: make("refine"),
            solitary: make("solitary"),
            cross: make("cross"),
            pairs: make("pairs"),
            derivative: make("derivative"),
            homogeneity: make("homogeneity"),
            output: make("output"),
            layout,
        }
    }
}

/// The geometry as the shader reads it: the 6x6 colors, the hexagons'
/// steps, the solitary green's phase, the rows with two greens.
fn geometry_words(pattern: &CfaPattern) -> Result<Vec<i32>> {
    let g = geometry(pattern).map_err(|e| Error::Unsupported(e.to_string()))?;
    let mut words = Vec::with_capacity(185);
    words.extend(g.colors.iter().flatten().map(|&c| c as i32));
    for row in &g.hex {
        for phase in row {
            for step in phase {
                words.extend(step.iter().map(|&s| s as i32));
            }
        }
    }
    words.extend([g.solitary.0 as i32, g.solitary.1 as i32]);
    words.extend(g.right_shift.iter().map(|&s| i32::from(s)));
    debug_assert_eq!(words.len(), 185);
    Ok(words)
}

/// The bytes a tile takes in each buffer: its directions of RGB, its
/// green bounds, its derivatives and its homogeneity maps.
fn tile_bytes(ndir: u64) -> [u64; 4] {
    [
        ndir * PLANE * 12,
        TS as u64 * TSH as u64 * 8,
        ndir * DW * DW * 4,
        ndir * PLANE * 4,
    ]
}

impl Context {
    /// [`greycard_core::develop::xtrans::demosaic_markesteijn`] on the
    /// GPU: the same contract and, to the bit, the same result. A
    /// pattern that is not X-Trans, or a picture larger than the device
    /// takes, is [`Error::Unsupported`]; a device error is
    /// [`Error::Gpu`].
    pub fn demosaic_markesteijn(
        &self,
        samples: &[f32],
        width: usize,
        height: usize,
        pattern: &CfaPattern,
        passes: Passes,
    ) -> Result<Vec<f32>> {
        self.demosaic_markesteijn_in_batches(samples, width, height, pattern, passes, None)
    }

    /// [`Context::demosaic_markesteijn`] at most `tiles` tiles a batch:
    /// for the tests, which check that a row of tiles split across
    /// batches meets without a seam.
    #[doc(hidden)]
    pub fn demosaic_markesteijn_in_batches(
        &self,
        samples: &[f32],
        width: usize,
        height: usize,
        pattern: &CfaPattern,
        passes: Passes,
        tiles: Option<usize>,
    ) -> Result<Vec<f32>> {
        let words = geometry_words(pattern)?;
        if samples.len() != width * height {
            return Err(Error::Unsupported(format!(
                "{width}x{height} mosaic with {} samples",
                samples.len()
            )));
        }
        if width < MIN_SIZE || height < MIN_SIZE {
            // All border: the reference's.
            return demosaic_markesteijn(samples, width, height, pattern, passes)
                .map_err(|e| Error::Unsupported(e.to_string()));
        }
        let (w, h) = self.fits(width, height)?;
        let params = Params {
            size: [w, h],
            ceiling: ceiling(samples),
            ndir: passes.directions() as u32,
            ..Default::default()
        };
        let mut out = self.scoped("demosaicing with Markesteijn", || {
            self.markesteijn_unscoped(samples, &words, params, passes, tiles, None)
        })?;
        fill_border(samples, width, height, pattern, passes, &mut out);
        Ok(out)
    }

    /// Markesteijn's three passes into `frame` on the device, nothing
    /// read back: the tiles' interior only, the border left to the
    /// caller (it is [`fill_border`]'s on the CPU). Unscoped, for a
    /// caller's scope round this and what reads the frame after.
    /// [`Error::Unsupported`] where [`Context::demosaic_markesteijn`]
    /// would run the reference or decline, before anything is asked
    /// of the device.
    pub(crate) fn markesteijn_into_frame(
        &self,
        samples: &[f32],
        width: usize,
        height: usize,
        pattern: &CfaPattern,
        frame: &crate::demosaic::Frame,
    ) -> Result<()> {
        let words = geometry_words(pattern)?;
        if samples.len() != width * height || width < MIN_SIZE || height < MIN_SIZE {
            return Err(Error::Unsupported(format!(
                "a {width}x{height} mosaic of {} samples is the reference's",
                samples.len()
            )));
        }
        let (w, h) = self.fits(width, height)?;
        let passes = Passes::Three;
        let params = Params {
            size: [w, h],
            ceiling: ceiling(samples),
            ndir: passes.directions() as u32,
            ..Default::default()
        };
        self.markesteijn_unscoped(samples, &words, params, passes, None, Some(frame))
            .map(drop)
    }

    /// The tiles' interior read back (the border left as zero), or,
    /// with `sink`, copied into it on the device and nothing read back
    /// (an empty result).
    fn markesteijn_unscoped(
        &self,
        samples: &[f32],
        words: &[i32],
        params: Params,
        passes: Passes,
        tiles: Option<usize>,
        sink: Option<&crate::demosaic::Frame>,
    ) -> Result<Vec<f32>> {
        let p = self.xtrans_pipelines()?;
        let [w, h] = params.size;
        let (width, height) = (w as usize, h as usize);
        let tops: Vec<usize> = tile_starts(height).collect();
        let across = tile_starts(width).count();
        let ndir = u64::from(params.ndir);
        let each = tile_bytes(ndir);
        let limits = self.device.limits();
        let binding_max = limits
            .max_storage_buffer_binding_size
            .min(limits.max_buffer_size);
        let fit = each
            .iter()
            .map(|&b| binding_max / b)
            .min()
            .unwrap_or(0)
            .min(BATCH_BYTES / each.iter().sum::<u64>()) as usize;
        let per_batch = tiles.unwrap_or(across).min(fit).min(across);
        if per_batch == 0 {
            return Err(Error::Unsupported(format!(
                "a Markesteijn tile takes {} MB a binding and this device binds up to {} MB",
                each[0] >> 20,
                binding_max >> 20
            )));
        }
        let chunks = across.div_ceil(per_batch);
        // The most rows a tile row writes, and so a band holds.
        let band_rows = tops
            .iter()
            .map(|&top| tile_writes(top, height).len())
            .max()
            .unwrap_or(0);
        let band_bytes = band_rows as u64 * u64::from(w) * 12;
        if band_bytes > binding_max {
            return Err(Error::Unsupported(format!(
                "a {width}-pixel-wide mosaic: a band of Markesteijn's takes {} MB and this \
                 device binds up to {} MB",
                band_bytes >> 20,
                binding_max >> 20
            )));
        }

        let buffer = |label: &str, size: u64, usage: wgpu::BufferUsages| {
            self.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(label),
                size,
                usage,
                mapped_at_creation: false,
            })
        };
        let n = per_batch as u64;
        let storage = wgpu::BufferUsages::STORAGE;
        let rgb = buffer("markesteijn directions", n * each[0], storage);
        let gb = buffer("markesteijn green bounds", n * each[1], storage);
        let drv = buffer("markesteijn derivatives", n * each[2], storage);
        let homo = buffer("markesteijn homogeneity", n * each[3], storage);
        let band = buffer(
            "markesteijn band",
            band_bytes,
            storage | wgpu::BufferUsages::COPY_SRC,
        );
        let geo = buffer(
            "markesteijn geometry",
            (words.len() * 4) as u64,
            storage | wgpu::BufferUsages::COPY_DST,
        );
        self.queue
            .write_buffer(&geo, 0, bytemuck::cast_slice(words));
        // Nothing to read back into where the result stays on the
        // device.
        let staging: Vec<wgpu::Buffer> = (0..if sink.is_some() { 0 } else { 2 })
            .map(|_| {
                buffer(
                    "markesteijn read back",
                    band_bytes,
                    wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
                )
            })
            .collect();
        let mosaic = self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("markesteijn mosaic"),
            size: wgpu::Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::R32Float,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        let view = mosaic.create_view(&Default::default());
        self.count_demosaic_traffic(false, (samples.len() * 4) as u64);
        let uploaded = std::cell::Cell::new(0usize);
        let slots = (tops.len() * chunks * passes.count()) as u64;
        let uniforms = Uniforms::new(&self.device, "markesteijn params", slots);
        let entries: Vec<wgpu::BindGroupEntry> = [
            uniforms.binding(),
            wgpu::BindingResource::TextureView(&view),
            geo.as_entire_binding(),
            rgb.as_entire_binding(),
            gb.as_entire_binding(),
            drv.as_entire_binding(),
            homo.as_entire_binding(),
            band.as_entire_binding(),
        ]
        .into_iter()
        .enumerate()
        .map(|(i, resource)| wgpu::BindGroupEntry {
            binding: i as u32,
            resource,
        })
        .collect();
        let bind = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("markesteijn"),
            layout: &p.layout,
            entries: &entries,
        });

        let rows_of = |r: usize| tile_writes(tops[r], height);
        // A tile row's batches, encoded together, and its band copied
        // out to a staging buffer to map.
        let submit = |r: usize| -> Result<(wgpu::SubmissionIndex, _)> {
            let top = tops[r];
            // A tile reads the mosaic three rows past its last.
            let reach = (top + TS + 3).next_multiple_of(STRIP_ROWS).min(height);
            if uploaded.get() < reach {
                self.upload_mosaic_rows(&mosaic, samples, w, uploaded.get(), reach)?;
                uploaded.set(reach);
            }
            let rows = rows_of(r);
            let mut encoder = self.encoder("markesteijn");
            for chunk in 0..chunks {
                let first = chunk * per_batch;
                let count = per_batch.min(across - first) as u32;
                let slot = |pass: usize| {
                    uniforms.push(
                        &self.queue,
                        &Params {
                            top: top as u32,
                            first: first as u32,
                            count,
                            band_start: rows.start as u32,
                            pass_index: pass as u32,
                            ..params
                        },
                    )
                };
                let slots: Vec<u32> = (0..passes.count()).map(slot).collect();
                let mut pass = encoder.begin_compute_pass(&Default::default());
                let sites = groups(TS as u32, 16);
                let mut run = |kernel: &wgpu::ComputePipeline, shape: Shape, slot: u32| {
                    pass.set_pipeline(kernel);
                    pass.set_bind_group(0, &bind, &[slot]);
                    match shape {
                        Shape::Sites => pass.dispatch_workgroups(sites, sites, count),
                        Shape::Rows => pass.dispatch_workgroups(groups(TS as u32, 64), 1, count),
                    }
                };
                run(&p.bounds, Shape::Rows, slots[0]);
                run(&p.fill, Shape::Sites, slots[0]);
                run(&p.green, Shape::Sites, slots[0]);
                for (k, &slot) in slots.iter().enumerate() {
                    if k == 1 {
                        run(&p.copy, Shape::Sites, slot);
                    }
                    if k > 0 {
                        run(&p.refine, Shape::Sites, slot);
                    }
                    run(&p.solitary, Shape::Sites, slot);
                    run(&p.cross, Shape::Sites, slot);
                    run(&p.pairs, Shape::Sites, slot);
                }
                run(&p.derivative, Shape::Sites, slots[0]);
                run(&p.homogeneity, Shape::Sites, slots[0]);
                run(&p.output, Shape::Sites, slots[0]);
            }
            if let Some(frame) = sink {
                frame.copy_in(&mut encoder, &band, 0, rows.start, rows.end);
                return Ok((self.queue.submit(Some(encoder.finish())), None));
            }
            let bytes = rows.len() as u64 * u64::from(w) * 12;
            encoder.copy_buffer_to_buffer(&band, 0, &staging[r % 2], 0, bytes);
            let submitted = self.queue.submit(Some(encoder.finish()));
            let (tx, rx) = std::sync::mpsc::channel();
            staging[r % 2]
                .slice(..bytes)
                .map_async(wgpu::MapMode::Read, move |m| {
                    let _ = tx.send(m);
                });
            Ok((submitted, Some(rx)))
        };

        let mut out = if sink.is_some() {
            Vec::new()
        } else {
            vec![0f32; width * height * 3]
        };
        let mut pending = std::collections::VecDeque::with_capacity(2);
        for r in 0..2.min(tops.len()) {
            pending.push_back(submit(r)?);
        }
        for r in 0..tops.len() {
            let (submitted, landed) = pending.pop_front().expect("a tile row in flight");
            self.wait_for(submitted)?;
            let Some(landed) = landed else {
                // Kept on the device: the next tile row goes in.
                if r + 2 < tops.len() {
                    pending.push_back(submit(r + 2)?);
                }
                continue;
            };
            let rows = rows_of(r);
            let bytes = rows.len() as u64 * u64::from(w) * 12;
            let buffer = &staging[r % 2];
            self.landed(&landed, buffer.slice(..bytes))?
                .map_err(|e| Error::ReadBack(e.to_string()))?;
            let data = buffer
                .slice(..bytes)
                .get_mapped_range()
                .map_err(|e| Error::ReadBack(e.to_string()))?;
            crate::demosaic::copy_back(
                &mut out[rows.start * width * 3..rows.end * width * 3],
                bytemuck::cast_slice(&data),
            );
            drop(data);
            buffer.unmap();
            if r + 2 < tops.len() {
                pending.push_back(submit(r + 2)?);
            }
        }
        self.count_demosaic_traffic(true, (out.len() * 4) as u64);
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    /// The shader parses and validates without a device.
    #[test]
    fn the_shader_parses_and_validates() {
        let source = include_str!("xtrans.wgsl");
        let module = naga::front::wgsl::parse_str(source)
            .unwrap_or_else(|e| panic!("xtrans.wgsl:\n{}", e.emit_to_string(source)));
        naga::valid::Validator::new(
            naga::valid::ValidationFlags::all(),
            naga::valid::Capabilities::all(),
        )
        .validate(&module)
        .unwrap_or_else(|e| panic!("xtrans.wgsl: {e:?}"));
    }

    /// A named integer constant of the shader.
    fn constant(module: &naga::Module, name: &str) -> i64 {
        let (_, c) = module
            .constants
            .iter()
            .find(|(_, c)| c.name.as_deref() == Some(name))
            .unwrap_or_else(|| panic!("xtrans.wgsl has no constant {name}"));
        match module.global_expressions[c.init] {
            naga::Expression::Literal(naga::Literal::I32(v)) => i64::from(v),
            naga::Expression::Literal(naga::Literal::U32(v)) => i64::from(v),
            ref e => panic!("xtrans.wgsl's {name} is {e:?}, not an integer"),
        }
    }

    /// The shader's tile is the reference's.
    #[test]
    fn the_shader_tiles_as_the_reference() {
        use super::{DW, PLANE, TS, TSH};
        use greycard_core::develop::xtrans::STEP;
        let module =
            naga::front::wgsl::parse_str(include_str!("xtrans.wgsl")).expect("xtrans.wgsl parses");
        assert_eq!(constant(&module, "TS"), TS as i64);
        assert_eq!(constant(&module, "TSH"), TSH as i64);
        assert_eq!(constant(&module, "STEP"), STEP as i64);
        assert_eq!(constant(&module, "PLANE"), PLANE as i64);
        assert_eq!(constant(&module, "DW"), DW as i64);
    }

    /// The geometry's words are where the shader reads them.
    #[test]
    fn the_geometry_is_laid_out_as_the_shader_reads_it() {
        let pattern = greycard_core::raw::CfaPattern::xtrans();
        let words = super::geometry_words(&pattern).unwrap();
        let module =
            naga::front::wgsl::parse_str(include_str!("xtrans.wgsl")).expect("xtrans.wgsl parses");
        assert_eq!(constant(&module, "HEX_AT"), 36);
        assert_eq!(constant(&module, "SG_AT"), 180);
        assert_eq!(constant(&module, "SHIFT_AT"), 182);
        assert_eq!(words.len(), 185);
        // The canonical phase: the solitary green at the block's center,
        // the outer rows of it with two greens.
        assert_eq!(&words[180..], &[1, 1, 1, 0, 1]);
        assert!(super::geometry_words(&greycard_core::raw::CfaPattern::rggb()).is_err());
    }

    /// The uniform sits where the WGSL puts it.
    #[test]
    fn the_params_are_laid_out_as_the_shader_reads_them() {
        use super::Params;
        use std::mem::offset_of;
        assert_eq!(offset_of!(Params, size), 0);
        assert_eq!(offset_of!(Params, top), 8);
        assert_eq!(offset_of!(Params, first), 12);
        assert_eq!(offset_of!(Params, count), 16);
        assert_eq!(offset_of!(Params, band_start), 20);
        assert_eq!(offset_of!(Params, ceiling), 24);
        assert_eq!(offset_of!(Params, ndir), 28);
        assert_eq!(offset_of!(Params, pass_index), 32);
    }
}
