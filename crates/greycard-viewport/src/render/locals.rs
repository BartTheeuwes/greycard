//! The local adjustments and their masks' shapes as the shader takes them.
//!
//! The curvature model of the linear gradient (edge distance
//! `d = y0 - c * x0^2`) is the idea used by darktable's gradient mask;
//! the formula alone, no code of it.

use super::*;

/// What of the picture the view's masks read, as `Params::range.x`
/// has it: switched on or not, since a switched-off adjustment's mask
/// can still be shown, and its weight is made whatever its switch.
pub(super) fn range_reads(locals: &[Local]) -> f32 {
    let locals = &locals[..locals.len().min(MAX_LOCALS)];
    if locals.iter().any(|l| l.mask.reads_color()) {
        2.0
    } else if locals.iter().any(|l| l.mask.reads_picture()) {
        1.0
    } else {
        0.0
    }
}

/// A local adjustment as the shader has it.
#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
pub(super) struct LocalGpu {
    exposure: f32,
    contrast: f32,
    highlights: f32,
    shadows: f32,
    whites: f32,
    blacks: f32,
    mixer: f32,
    shaded: f32,
    shapes_start: u32,
    shapes_count: u32,
    invert: u32,
    enabled: u32,
    color: f32,
    saturation: f32,
    vibrance: f32,
    /// Its own Sharpen, the share of the sharpen's delta it puts on
    /// (`Baked::detail`'s last); in the slot that keeps what follows
    /// 16-byte aligned.
    sharpen: f32,
    /// This adjustment's tint as a vector, in x and y; its grain
    /// Amount (`Baked::grain`) in z.
    tint: [f32; 4],
    /// Its own Texture, Clarity, Dehaze, and Structure amounts
    /// (`Baked::detail`), put on from the detail planes.
    detail: [f32; 4],
    /// Its own white balance's matrix, rows, in the first three of
    /// each; the first row's fourth is one when it has one.
    white: [[f32; 4]; 3],
    mix_hue: [[f32; 4]; 2],
    mix_sat: [[f32; 4]; 2],
    mix_lum: [[f32; 4]; 2],
    /// Its own midtones, in x; its Opacity (`Local::opacity`), in y;
    /// its share of the output sharpen (`Baked::output_share`), in z;
    /// and in w the sharpen's term its share goes to (`Plan::term_of`).
    tone: [f32; 4],
}

/// A mask's shape as the shader has it. A linear gradient has its ends
/// in `a` and its bend in `b.x` (`LinearRamp::bend`, after the idea of
/// darktable's gradient mask). A brush is a layer of the
/// brush texture array (kind 2), with its raster's aspect in `b.x`;
/// a brush that paints on the mask and has cut anything is kind 6,
/// its paint in its layer and its cut in the next (`Mask::at_cut`);
/// a raster shape still waiting for its raster is kind 3, nothing,
/// and holds no layer. A luminance window is kind 4, its low, high
/// and their feathers in `a`; a color window kind 5, its hue, half
/// its width, its hue feather and its chroma floor in `a` and the
/// floor's feather in `b.x`. A depth window is kind 7, its near, far
/// and their feathers in `a` and the map read as a raster is, from two
/// layers, its high bytes and then its low ones (`ShapeGpu::depth`).
/// The whole frame is kind 8, one everywhere.
#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
pub(super) struct ShapeGpu {
    kind: u32,
    flags: u32,
    layer: u32,
    /// 1 when the layer is in the wide rasters' array, 0 when in the
    /// narrow ones'.
    wide: u32,
    a: [f32; 4],
    pub(super) b: [f32; 4],
}

impl ShapeGpu {
    /// A depth window over the frame's map `d`, whose two layers start
    /// at `layer` (its high bytes, then its low ones): the shader puts
    /// the sixteen bits together again and reads the window as
    /// `Shape::of_depth` does, its ends in order.
    fn depth(
        c: &greycard_edit::mask::Component,
        d: &DepthRef,
        layer: u32,
        wide: bool,
        most: u32,
    ) -> Self {
        let Shape::Depth {
            near,
            far,
            near_feather,
            far_feather,
        } = c.shape.clone().normalized()
        else {
            return Self::of(c, 1.0, None, 0, false, most);
        };
        let (w, h) = size_within(d.0.width, d.0.height, most);
        Self {
            kind: 7,
            flags: c.mode as u32 | ((c.invert as u32) << 2),
            layer,
            wide: wide as u32,
            a: [near, far, near_feather.max(0.0), far_feather.max(0.0)],
            b: [d.0.aspect, w as f32, h as f32, 0.0],
        }
    }

    /// `aspect` is the picture's, which a linear's curvature reads.
    fn of(
        c: &greycard_edit::mask::Component,
        aspect: f32,
        raster: Option<&RasterRef>,
        layer: u32,
        wide: bool,
        most: u32,
    ) -> Self {
        if let Some(r) = raster
            && cuts(c, r)
        {
            return Self {
                kind: 6,
                flags: 0,
                layer,
                wide: wide as u32,
                a: [0.0; 4],
                b: raster_b(r, most),
            };
        }
        let flags = c.mode as u32 | ((c.invert as u32) << 2);
        match &c.shape {
            Shape::Linear {
                from,
                to,
                curvature,
            } => Self {
                kind: 0,
                flags,
                layer: 0,
                wide: 0,
                a: [from[0], from[1], to[0], to[1]],
                // What the square of a point's cross product with the
                // axis takes off the ramp: nothing for a straight one.
                b: [
                    LinearRamp::new(*from, *to, *curvature, aspect).map_or(0.0, |r| r.bend),
                    0.0,
                    0.0,
                    0.0,
                ],
            },
            Shape::Radial {
                center,
                radius,
                angle,
                feather,
            } => Self {
                kind: 1,
                flags,
                layer: 0,
                wide: 0,
                a: [center[0], center[1], radius[0], radius[1]],
                b: [angle.to_radians(), *feather, 0.0, 0.0],
            },
            Shape::Luminance {
                low,
                high,
                low_feather,
                high_feather,
            } => Self {
                kind: 4,
                flags,
                layer: 0,
                wide: 0,
                a: [*low, *high, low_feather.max(0.0), high_feather.max(0.0)],
                b: [0.0; 4],
            },
            Shape::Color {
                hue,
                width,
                hue_feather,
                chroma,
                chroma_feather,
            } => Self {
                kind: 5,
                flags,
                layer: 0,
                wide: 0,
                a: [*hue, (width * 0.5).max(0.0), hue_feather.max(0.0), *chroma],
                b: [chroma_feather.max(0.0), 0.0, 0.0, 0.0],
            },
            Shape::FillFrame {} => Self {
                kind: 8,
                flags,
                layer: 0,
                wide: 0,
                a: [0.0; 4],
                b: [0.0; 4],
            },
            // Never uploaded (`Mask::live` leaves it out); nothing if
            // it were. A depth window here has no map yet
            // (`ShapeGpu::depth` has one): nothing, as on the CPU, and
            // no layer.
            Shape::Unknown | Shape::Depth { .. } => Self {
                kind: 3,
                flags,
                layer: 0,
                wide: 0,
                a: [0.0; 4],
                b: [0.0; 4],
            },
            Shape::Brush { .. }
            | Shape::Subject { .. }
            | Shape::Background { .. }
            | Shape::Sky { .. }
            | Shape::Landscape { .. }
            | Shape::Object { .. }
            | Shape::Part { .. } => match raster {
                Some(r) => Self {
                    kind: 2,
                    flags,
                    layer,
                    wide: wide as u32,
                    a: [0.0; 4],
                    b: raster_b(r, most),
                },
                None => Self {
                    kind: 3,
                    flags,
                    layer: 0,
                    wide: 0,
                    a: [0.0; 4],
                    b: [0.0; 4],
                },
            },
        }
    }
}

/// A raster's size as it goes on a device whose textures stop at
/// `most` a side: its own where it fits, as it always went up, else
/// reduced by the least whole factor that fits. A raster is
/// `RASTER_WIDTH` wide (or the wide one's) and as tall as the
/// picture's shape makes it, so a frame tall enough asks past the
/// device. A reduced one covers the picture edge to edge as its source
/// does ([`reduce::bytes_spread`](super::reduce::bytes_spread)), which
/// is how the shader reads a raster (`raster_at`).
pub(super) fn raster_size(raster: &greycard_edit::brush::Raster, most: u32) -> (u32, u32) {
    size_within(raster.width, raster.height, most)
}

/// A raster `width` by `height` as it goes on the device, as
/// [`raster_size`] has it.
fn size_within(width: usize, height: usize, most: u32) -> (u32, u32) {
    let (w, h) = (width as u32, height as u32);
    super::reduce::reduced_size(w, h, super::reduce::factor(w, h, most))
}

/// A raster shape's `b`: its picture's aspect and its layer's size on
/// the device, which the shader reads it within.
fn raster_b(r: &RasterRef, most: u32) -> [f32; 4] {
    let (w, h) = raster_size(&r.0, most);
    [r.0.aspect, w as f32, h as f32, 0.0]
}

/// Whether `c`, with its raster `r`, is a brush the shader joins by
/// its paint and its cut: one that paints on the mask and has cut.
fn cuts(c: &greycard_edit::mask::Component, r: &RasterRef) -> bool {
    c.paints_on_mask() && r.0.cut().is_some()
}

/// What a layer of a rasters' array holds.
#[derive(Clone)]
pub(super) enum Plane {
    /// A raster's paint.
    Paint(RasterRef),
    /// A brush's cut.
    Cut(RasterRef),
    /// The frame's depth map's high bytes (true) or its low ones. Two
    /// eight-bit layers rather than one 16-bit texture: `R16Unorm` is
    /// not on every device (a WebGPU feature, not core), and an
    /// `R32Float` texture would want a binding and an array of its own
    /// at twice the memory. In the arrays every raster is already in,
    /// read by texel and interpolated in f32 (`raster_at`), the two
    /// interpolate apart and add up to the 16-bit map's own bilinear,
    /// on lavapipe and the software fallback as on any card.
    Depth(DepthRef, bool),
}

/// A layer of a rasters' array: a raster's paint, a brush's cut, or a
/// half of the depth map.
#[derive(Clone)]
pub(super) struct Layer {
    pub(super) plane: Plane,
    /// Its size on the device ([`raster_size`]).
    pub(super) size: (u32, u32),
}

impl Layer {
    fn paint(raster: &RasterRef, most: u32) -> Self {
        Self {
            plane: Plane::Paint(raster.clone()),
            size: raster_size(&raster.0, most),
        }
    }

    fn depth(map: &DepthRef, high: bool, most: u32) -> Self {
        Self {
            plane: Plane::Depth(map.clone(), high),
            size: size_within(map.0.width, map.0.height, most),
        }
    }

    /// Which plane of its raster the layer is: 0 its paint, 1 its cut,
    /// 2 and 3 a depth map's low bytes and high ones.
    fn plane_index(&self) -> u8 {
        match &self.plane {
            Plane::Paint(_) => 0,
            Plane::Cut(_) => 1,
            Plane::Depth(_, high) => 2 + *high as u8,
        }
    }

    /// Its raster's version.
    fn version(&self) -> u64 {
        match &self.plane {
            Plane::Paint(r) | Plane::Cut(r) => r.0.version,
            Plane::Depth(d, _) => d.0.version,
        }
    }

    /// Its texels, row by row, as they go on the device: the raster's
    /// own, or spread to [`Self::size`] where that is less. A depth
    /// map is spread at sixteen bits before it is split.
    fn data(&self) -> std::borrow::Cow<'_, [u8]> {
        let (w, h) = (self.size.0 as usize, self.size.1 as usize);
        let r = match &self.plane {
            Plane::Paint(r) | Plane::Cut(r) => &r.0,
            Plane::Depth(d, high) => {
                let d = &d.0;
                let words: std::borrow::Cow<'_, [u16]> = if (w, h) == (d.width, d.height) {
                    d.data().into()
                } else {
                    super::reduce::words_spread(d.data(), d.width, d.height, w, h).into()
                };
                let byte = |v: &u16| {
                    if *high {
                        (v >> 8) as u8
                    } else {
                        (v & 0xff) as u8
                    }
                };
                return words.iter().map(byte).collect::<Vec<u8>>().into();
            }
        };
        let data = match (&self.plane, r.cut()) {
            (Plane::Cut(_), Some(cut)) => cut,
            _ => r.data(),
        };
        if (w, h) == (r.width, r.height) {
            data.into()
        } else {
            super::reduce::bytes_spread(data, r.width, r.height, w, h).into()
        }
    }
}

/// The locals as the shader takes them.
pub(super) struct LocalsGpu {
    pub(super) params: Vec<LocalGpu>,
    pub(super) tables: Vec<[f32; 4]>,
    pub(super) shapes: Vec<ShapeGpu>,
    /// The narrow rasters (a brush's, a learned mask's at
    /// `RASTER_WIDTH`), in the order of their layers: a brush that
    /// cuts takes two, its paint and its cut.
    pub(super) rasters: Vec<Layer>,
    /// The wide ones (a Sky's past the rule), in the order of theirs.
    pub(super) wide: Vec<Layer>,
}

/// The locals' buffers: their parameters, their tables and their
/// shapes, never empty since a storage buffer cannot be; and their
/// rasters, a layer each, the narrow ones in one array and the wide ones
/// (wider than `RASTER_WIDTH`) in another.
/// `most`: the device's largest texture side, which no raster's layer
/// passes ([`raster_size`]). `osharp`: the output sharpen's plan, which
/// says the term each local's share goes to (none when it does not run).
pub(super) fn locals_gpu(
    locals: &[Local],
    most: u32,
    osharp: Option<&greycard_render::output_sharpen::Plan>,
) -> LocalsGpu {
    let mut params = Vec::new();
    let mut tables = Vec::new();
    let mut shapes = Vec::new();
    let mut rasters: Vec<Layer> = Vec::new();
    let mut wide: Vec<Layer> = Vec::new();
    // The depth map's two layers, once for every Depth shape that reads
    // it: the map, the first of its layers, and whether in the wide
    // array.
    let mut depth_at: Option<(DepthRef, u32, bool)> = None;
    for local in locals.iter().take(MAX_LOCALS) {
        let b = &local.baked;
        // The shapes first, so a switched-off one is simply not
        // there: the count is of what was pushed, not of what the
        // mask holds. This is the shader's side of `Mask::live`.
        let start = shapes.len() as u32;
        // A refined mask is its raster alone, added to nothing and not
        // inverted again: the shapes and the invert are in it.
        if let Some(r) = &local.refined {
            let is_wide = is_wide(&r.0);
            let layer = if is_wide { wide.len() } else { rasters.len() };
            shapes.push(ShapeGpu {
                kind: 2,
                flags: 0,
                layer: layer as u32,
                wide: is_wide as u32,
                a: [0.0; 4],
                b: raster_b(r, most),
            });
            if is_wide {
                wide.push(Layer::paint(r, most));
            } else {
                rasters.push(Layer::paint(r, most));
            }
        }
        for (i, c) in local.mask.live().filter(|_| local.refined.is_none()) {
            if let (true, Some(d)) = (c.shape.is_depth(), &local.depth) {
                let (layer, in_wide) = match &depth_at {
                    Some((had, layer, in_wide)) if had == d => (*layer, *in_wide),
                    _ => {
                        let in_wide = d.0.width > greycard_edit::brush::RASTER_WIDTH;
                        let array = if in_wide { &mut wide } else { &mut rasters };
                        let layer = array.len() as u32;
                        array.push(Layer::depth(d, true, most));
                        array.push(Layer::depth(d, false, most));
                        depth_at = Some((d.clone(), layer, in_wide));
                        (layer, in_wide)
                    }
                };
                shapes.push(ShapeGpu::depth(c, d, layer, in_wide, most));
                continue;
            }
            let raster = local.rasters.get(i).and_then(|r| r.as_ref());
            let is_wide = raster.is_some_and(|r| is_wide(&r.0));
            let layer = if is_wide { wide.len() } else { rasters.len() };
            shapes.push(ShapeGpu::of(
                c,
                local.aspect,
                raster,
                layer as u32,
                is_wide,
                most,
            ));
            if c.shape.is_raster()
                && let Some(r) = raster
            {
                let array = if is_wide { &mut wide } else { &mut rasters };
                array.push(Layer::paint(r, most));
                if cuts(c, r) {
                    array.push(Layer {
                        plane: Plane::Cut(r.clone()),
                        size: raster_size(&r.0, most),
                    });
                }
            }
        }
        params.push(LocalGpu {
            exposure: b.light.exposure,
            contrast: b.light.tone.contrast,
            highlights: b.light.tone.highlights,
            shadows: b.light.tone.shadows,
            whites: b.light.tone.whites,
            blacks: b.light.tone.blacks,
            mixer: if b.mixer.enabled { 1.0 } else { 0.0 },
            shaded: if b.curves.shaded { 1.0 } else { 0.0 },
            shapes_start: start,
            shapes_count: shapes.len() as u32 - start,
            invert: (local.mask.invert && local.refined.is_none()) as u32,
            enabled: local.enabled as u32,
            color: if b.color.enabled { 1.0 } else { 0.0 },
            saturation: b.color.saturation,
            vibrance: b.color.vibrance,
            sharpen: b.detail[4],
            tint: {
                let v = b.tint.vector();
                [v[0], v[1], b.grain, 0.0]
            },
            detail: [b.detail[0], b.detail[1], b.detail[2], b.detail[3]],
            white: match &b.white {
                Some(m) => [
                    [m[0][0], m[0][1], m[0][2], 1.0],
                    [m[1][0], m[1][1], m[1][2], 0.0],
                    [m[2][0], m[2][1], m[2][2], 0.0],
                ],
                None => [[0.0; 4]; 3],
            },
            mix_hue: halves(&b.mixer.hue),
            mix_sat: halves(&b.mixer.saturation),
            mix_lum: halves(&b.mixer.luminance),
            tone: [
                b.light.tone.midtones,
                local.opacity,
                b.output_share,
                osharp.map_or(0.0, |p| p.term_of(b) as f32),
            ],
        });
        tables.extend_from_slice(&b.curves.tone);
        tables.extend(b.curves.color.iter().map(|c| [c[0], c[1], 0.0, 0.0]));
    }
    if params.is_empty() {
        params.push(bytemuck::Zeroable::zeroed());
        tables.push([0.0; 4]);
    }
    if shapes.is_empty() {
        shapes.push(bytemuck::Zeroable::zeroed());
    }
    LocalsGpu {
        params,
        tables,
        shapes,
        rasters,
        wide,
    }
}

/// Whether `raster` goes in the wide rasters' array: wider than
/// `RASTER_WIDTH`, a Sky's on a frame past `brush::raster_width`'s rule.
/// So one wide Sky does not make every brush's and mask's layer its
/// size: the narrow array stays the narrow rasters' own.
pub(super) fn is_wide(raster: &greycard_edit::brush::Raster) -> bool {
    raster.width > greycard_edit::brush::RASTER_WIDTH
}

/// What a layer of [`Brushes`] holds on the GPU: a weak handle to its
/// raster (preventing the `Arc` address from being reused while cached,
/// while still letting its pixel buffers drop), the version uploaded,
/// and which plane of it the layer holds ([`Layer::plane_index`]).
#[derive(Clone)]
struct CachedLayer {
    raster: CachedRaster,
    version: u64,
    plane: u8,
}

/// The weak handle of a [`CachedLayer`]: a raster's, or a depth map's.
#[derive(Clone)]
enum CachedRaster {
    Bytes(std::sync::Weak<greycard_edit::brush::Raster>),
    Words(std::sync::Weak<greycard_edit::brush::Raster16>),
}

impl CachedRaster {
    #[cfg(test)]
    fn strong_count(&self) -> usize {
        match self {
            Self::Bytes(w) => w.strong_count(),
            Self::Words(w) => w.strong_count(),
        }
    }
}

impl CachedLayer {
    fn of(layer: &Layer) -> Self {
        let raster = match &layer.plane {
            Plane::Paint(r) | Plane::Cut(r) => CachedRaster::Bytes(Arc::downgrade(&r.0)),
            Plane::Depth(d, _) => CachedRaster::Words(Arc::downgrade(&d.0)),
        };
        Self {
            raster,
            version: layer.version(),
            plane: layer.plane_index(),
        }
    }

    fn matches(&self, layer: &Layer) -> bool {
        let same = match (&self.raster, &layer.plane) {
            (CachedRaster::Bytes(w), Plane::Paint(r) | Plane::Cut(r)) => {
                w.upgrade().is_some_and(|h| Arc::ptr_eq(&h, &r.0))
            }
            (CachedRaster::Words(w), Plane::Depth(d, _)) => {
                w.upgrade().is_some_and(|h| Arc::ptr_eq(&h, &d.0))
            }
            _ => false,
        };
        self.version == layer.version() && self.plane == layer.plane_index() && same
    }
}

/// Rasters on the GPU: one texture array as large as the largest of
/// them, a layer each, each raster in its layer's top left corner and
/// read inside its own size (the shape carries it), a layer written
/// again only when its raster changed. The renderer keeps two, the
/// narrow rasters' and the wide ones' ([`is_wide`]), so the narrow
/// layers are the size they always were.
pub(super) struct Brushes {
    label: &'static str,
    texture: gpu::Texture,
    /// Each layer's raster: its weak handle, version, and whether the
    /// layer is its cut. `None` while the layer has not been written.
    layers: Vec<Option<CachedLayer>>,
    /// The layer count last logged as past the device's limit; 0 while
    /// within it.
    over: usize,
}

impl Brushes {
    /// One empty layer, so the binding always has a texture.
    pub(super) fn empty(device: &gpu::Device, label: &'static str) -> Self {
        Self {
            label,
            texture: Self::texture(device, label, 1, 1, 1),
            layers: vec![None],
            over: 0,
        }
    }

    fn texture(
        device: &gpu::Device,
        label: &'static str,
        width: u32,
        height: u32,
        layers: u32,
    ) -> gpu::Texture {
        device.create_texture(&gpu::TextureDescriptor {
            label: Some(label),
            size: gpu::Extent3d {
                width,
                height,
                depth_or_array_layers: layers,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: gpu::TextureDimension::D2,
            format: gpu::TextureFormat::R8Unorm,
            usage: gpu::TextureUsages::TEXTURE_BINDING | gpu::TextureUsages::COPY_DST,
            view_formats: &[],
        })
    }

    pub(super) fn view(&self) -> gpu::TextureView {
        self.texture.create_view(&gpu::TextureViewDescriptor {
            dimension: Some(gpu::TextureViewDimension::D2Array),
            ..Default::default()
        })
    }

    /// Bring the array to `rasters`: made anew when their number or
    /// the largest size changes, each layer written when its raster
    /// did.
    pub(super) fn sync(&mut self, device: &gpu::Device, queue: &gpu::Queue, rasters: &[Layer]) {
        // More layers than the device takes would fail validation, so
        // the array stops at its limit and the log says so, once for
        // each count past it; a shape past it reads out of bounds, which
        // WGSL bounds to zero or any texel of the array.
        let most = device.limits().max_texture_array_layers as usize;
        let over = if rasters.len() > most {
            rasters.len()
        } else {
            0
        };
        if over != 0 && over != self.over {
            tracing::warn!(
                "{}: {over} raster layers, the device takes {most}; the rest are left out",
                self.label,
            );
        }
        self.over = over;
        let rasters = &rasters[..rasters.len().min(most)];
        if rasters.is_empty() {
            if self.layers.len() != 1
                || self.texture.width() != 1
                || self.texture.height() != 1
                || self.layers[0].is_some()
            {
                *self = Self::empty(device, self.label);
            }
            return;
        }
        let (w, h) = Self::size(rasters);
        if self.texture.width() != w
            || self.texture.height() != h
            || self.layers.len() != rasters.len()
        {
            self.texture = Self::texture(device, self.label, w, h, rasters.len() as u32);
            self.layers = vec![None; rasters.len()];
        }
        for (i, layer) in rasters.iter().enumerate() {
            if self.layers[i].as_ref().is_some_and(|c| c.matches(layer)) {
                continue;
            }
            let (rw, rh) = layer.size;
            queue.write_texture(
                gpu::TexelCopyTextureInfo {
                    texture: &self.texture,
                    mip_level: 0,
                    origin: gpu::Origin3d {
                        x: 0,
                        y: 0,
                        z: i as u32,
                    },
                    aspect: gpu::TextureAspect::All,
                },
                &layer.data(),
                gpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(rw),
                    rows_per_image: Some(rh),
                },
                gpu::Extent3d {
                    width: rw,
                    height: rh,
                    depth_or_array_layers: 1,
                },
            );
            self.layers[i] = Some(CachedLayer::of(layer));
        }
    }

    /// The array's size for `rasters`: the widest and the tallest.
    pub(super) fn size(rasters: &[Layer]) -> (u32, u32) {
        rasters.iter().fold((1, 1), |(w, h), l| {
            let (rw, rh) = l.size;
            (w.max(rw), h.max(rh))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use greycard_edit::mask::{Component, Mode, Shape};
    use greycard_edit::{Look, Mask};
    use greycard_render::finish::Baked;

    /// What the shader is given for a mask with a shape switched off
    /// is what it is given for the same mask without that shape at
    /// all: the CPU's `Mask::live` and this packing say the same.
    #[test]
    fn a_switched_off_shape_is_not_uploaded() {
        let disc = |center: [f32; 2], mode: Mode| Component {
            shape: Shape::Radial {
                center,
                radius: [0.2, 0.2],
                angle: 0.0,
                feather: 0.0,
            },
            mode,
            ..Default::default()
        };
        let local = |mask: Mask| Local {
            baked: Baked::of(&Look::default()),
            rasters: vec![None; mask.components.len()],
            mask,
            aspect: 1.0,
            enabled: true,
            refined: None,
            depth: None,
            opacity: 1.0,
        };
        let mut off = local(Mask {
            components: vec![
                disc([0.3, 0.5], Mode::Add),
                disc([0.4, 0.5], Mode::Subtract),
                disc([0.7, 0.5], Mode::Add),
            ],
            invert: false,
            ..Default::default()
        });
        off.mask.components[1].enabled = false;
        let without = local(Mask {
            components: vec![disc([0.3, 0.5], Mode::Add), disc([0.7, 0.5], Mode::Add)],
            invert: false,
            ..Default::default()
        });
        let (a, b) = (
            locals_gpu(&[off], 8192, None),
            locals_gpu(&[without], 8192, None),
        );
        assert_eq!(a.params[0].shapes_count, 2);
        assert_eq!(a.params[0].shapes_count, b.params[0].shapes_count);
        assert_eq!(a.params[0].shapes_start, b.params[0].shapes_start);
        assert_eq!(
            bytemuck::cast_slice::<_, u8>(&a.shapes),
            bytemuck::cast_slice::<_, u8>(&b.shapes)
        );
    }

    /// Two locals, the first with a shape off: the second's shapes
    /// still start where its own do, so nothing reads the neighbor's.
    #[test]
    fn the_second_locals_shapes_start_after_the_firsts_live_ones() {
        let disc = |center: [f32; 2]| Component {
            shape: Shape::Radial {
                center,
                radius: [0.2, 0.2],
                angle: 0.0,
                feather: 0.0,
            },
            ..Default::default()
        };
        let mut first = Mask {
            components: vec![disc([0.3, 0.5]), disc([0.4, 0.5])],
            invert: false,
            ..Default::default()
        };
        first.components[0].enabled = false;
        let second = Mask {
            components: vec![disc([0.7, 0.5])],
            invert: false,
            ..Default::default()
        };
        let locals: Vec<Local> = [first, second]
            .into_iter()
            .map(|mask| Local {
                baked: Baked::of(&Look::default()),
                rasters: vec![None; mask.components.len()],
                mask,
                aspect: 1.0,
                enabled: true,
                refined: None,
                depth: None,
                opacity: 1.0,
            })
            .collect();
        let gpu = locals_gpu(&locals, 8192, None);
        assert_eq!(
            (gpu.params[0].shapes_start, gpu.params[0].shapes_count),
            (0, 1)
        );
        assert_eq!(
            (gpu.params[1].shapes_start, gpu.params[1].shapes_count),
            (1, 1)
        );
        assert_eq!(gpu.shapes.len(), 2);
    }

    /// A raster shape still waiting for its raster takes no layer, so
    /// the raster component after it keeps its own paint. Pushed as a
    /// brush with `rasters.len()` it borrowed the next one's.
    #[test]
    fn a_raster_shape_without_its_raster_takes_no_layer() {
        let painted = std::sync::Arc::new(greycard_edit::brush::Raster::new(0.667));
        let mask = Mask {
            components: vec![
                Component {
                    shape: Shape::Subject { fine: false },
                    ..Default::default()
                },
                Component {
                    shape: Shape::Brush {
                        strokes: Vec::new(),
                    },
                    ..Default::default()
                },
            ],
            invert: false,
            ..Default::default()
        };
        let local = Local {
            baked: Baked::of(&Look::default()),
            // The subject's raster is not made yet; the brush's is.
            rasters: vec![None, Some(RasterRef(painted))],
            mask,
            aspect: 1.0,
            enabled: true,
            refined: None,
            depth: None,
            opacity: 1.0,
        };
        let gpu = locals_gpu(&[local], 8192, None);
        assert_eq!(gpu.params[0].shapes_count, 2);
        // Kind 3 is nothing and holds no layer, which is what
        // `Local::weight` reads a missing raster as; its mode and its
        // invert still act on that nothing, as they do there.
        assert_eq!(gpu.shapes[0].kind, 3);
        assert_eq!(gpu.shapes[0].layer, 0);
        // So the brush is the first and only layer, which is its own.
        assert_eq!(gpu.shapes[1].kind, 2);
        assert_eq!(gpu.shapes[1].layer, 0);
        assert_eq!(gpu.rasters.len(), 1);
    }

    /// `CachedLayer` matches only the exact live `Arc<Raster>` at the
    /// same version and plane (`cut`), and rejects both mutated rasters
    /// and freshly allocated rasters created after the cached one drops.
    #[test]
    fn cached_layer_detects_drop_version_and_cut_changes() {
        use greycard_edit::brush::{Op, Raster, Stroke};

        let r1 = RasterRef(Arc::new(Raster::from_data(1.0, 8, vec![10u8; 64])));
        let layer1 = Layer::paint(&r1, 8192);
        let cached = CachedLayer::of(&layer1);
        assert!(cached.matches(&layer1));

        let cut_layer = Layer {
            plane: Plane::Cut(r1.clone()),
            size: layer1.size,
        };
        assert!(!cached.matches(&cut_layer));

        // Dropping the strong Arc expires the cached Weak handle and
        // prevents any fresh Arc<Raster> from reusing its address while
        // the entry remains cached.
        let old_ptr = Arc::as_ptr(&r1.0);
        drop(cut_layer);
        drop(layer1);
        drop(r1);
        assert_eq!(cached.raster.strong_count(), 0);
        for _ in 0..64 {
            let fresh = RasterRef(Arc::new(Raster::from_data(1.0, 8, vec![200u8; 64])));
            assert_ne!(Arc::as_ptr(&fresh.0), old_ptr);
            assert!(!cached.matches(&Layer::paint(&fresh, 8192)));
        }

        // Updating a uniquely held brush via `Arc::make_mut` disassociates
        // the cached Weak handle and bumps `version`, forcing re-upload.
        let mut brush = Arc::new(Raster::new(1.0));
        let before = Layer::paint(&RasterRef(brush.clone()), 8192);
        let cached_brush = CachedLayer::of(&before);
        assert!(cached_brush.matches(&before));
        drop(before);
        let mut stroke = Stroke::new(Op::Add, 0.1, 0.5, 1.0);
        stroke.points = vec![[0.5, 0.5]];
        Arc::make_mut(&mut brush).update(&[stroke]);
        let after = Layer::paint(&RasterRef(brush), 8192);
        assert!(!cached_brush.matches(&after));
    }

    /// A cached half of a depth map matches only that half of that live
    /// map: never its other half, never a raster's layer, and never a
    /// map of another frame made since, though its size and version are
    /// the same; and it holds the map weakly.
    #[test]
    fn a_cached_depth_layer_matches_only_its_own_half_of_its_own_map() {
        use greycard_edit::brush::{Raster, Raster16};
        let words = |v: u16| Raster16::from_data(1.0, 8, vec![v; 64]);
        let map = DepthRef(Arc::new(words(0x1234)));
        let high = Layer::depth(&map, true, 8192);
        let low = Layer::depth(&map, false, 8192);
        let cached = CachedLayer::of(&high);
        assert!(cached.matches(&high));
        assert!(!cached.matches(&low));
        assert!(!CachedLayer::of(&low).matches(&high));
        let paint = RasterRef(Arc::new(Raster::from_data(1.0, 8, vec![0x12u8; 64])));
        assert!(!cached.matches(&Layer::paint(&paint, 8192)));
        assert!(!CachedLayer::of(&Layer::paint(&paint, 8192)).matches(&high));
        let old_ptr = Arc::as_ptr(&map.0);
        drop((high, low, map));
        assert_eq!(cached.raster.strong_count(), 0);
        for _ in 0..64 {
            let other = DepthRef(Arc::new(words(0x5678)));
            assert_ne!(Arc::as_ptr(&other.0), old_ptr);
            assert!(!cached.matches(&Layer::depth(&other, true, 8192)));
        }
    }

    /// Replacing a dropped raster with a fresh one of the same size and
    /// version must re-upload its texels even when the allocator reuses
    /// the freed `Arc` address.
    #[test]
    fn brushes_sync_uploads_a_replacement_raster_after_drop() {
        use greycard_core::image::WorkingImage;
        use greycard_edit::brush::Raster;

        let Some((device, queue)) = crate::testing::device("brushes ABA check") else {
            return;
        };
        let (w, h) = (16usize, 16usize);
        let mut image = WorkingImage::new(w, h);
        image.data.fill(0.5);
        let halves = Halves::from_image(&image, None);
        let mut renderer = Renderer::new(&device, &queue);
        renderer.upload(&halves);

        let view_with = |raster: RasterRef| {
            let mut v = View::blank();
            v.center = (w as f32 / 2.0, h as f32 / 2.0);
            v.plane = (w as f32, h as f32);
            v.frame_size = (w as f32, h as f32);
            v.locals = vec![Local {
                baked: Baked::of(&Look::default()),
                mask: Mask {
                    components: vec![Component {
                        shape: Shape::Subject { fine: false },
                        ..Default::default()
                    }],
                    invert: false,
                    ..Default::default()
                },
                aspect: 1.0,
                enabled: true,
                rasters: vec![Some(raster)],
                refined: None,
                depth: None,
                opacity: 1.0,
            }];
            v.show_mask = Some(0);
            v.mask_alone = true;
            v
        };

        for step in 0..8u8 {
            let value = if step % 2 == 0 { 0u8 } else { 255u8 };
            let raster = RasterRef(Arc::new(Raster::from_data(1.0, 64, vec![value; 64 * 64])));
            let view = view_with(raster);
            let target = renderer.render(w as u32, h as u32, &view).0;
            let shown = renderer.read_back(&target).expect("read back");
            let px = shown.get_pixel(8, 8)[0];
            assert_eq!(
                px, value,
                "step {step}: expected mask texel {value}, got stale {px}"
            );
            // Drop all strong references to this raster before allocating
            // the next one so the allocator can recycle the Arc address.
            renderer.drawn = None;
            drop(view);
        }
    }

    /// The depth map goes up once for every Depth shape that reads it,
    /// as two layers, its high bytes then its low ones, which put
    /// together are the map; spread for a small device at sixteen bits
    /// first; and a Depth shape with no map is nothing, holding no
    /// layer, as a learned shape without its raster.
    #[test]
    fn a_depth_map_goes_up_as_two_layers_that_make_it_again() {
        use greycard_edit::brush::Raster16;
        let data: Vec<u16> = (0..64 * 32).map(|i| (i * 1031 % 65536) as u16).collect();
        let map = Arc::new(Raster16::from_data(0.5, 64, data.clone()));
        let window = |near: f32, far: f32| Component {
            shape: Shape::Depth {
                near,
                far,
                near_feather: 0.1,
                far_feather: 0.1,
            },
            ..Default::default()
        };
        let local = |mask: Mask| Local {
            baked: Baked::of(&Look::default()),
            rasters: vec![None; mask.components.len()],
            mask,
            aspect: 1.0,
            enabled: true,
            refined: None,
            depth: None,
            opacity: 1.0,
        };
        let two = local(Mask {
            components: vec![window(0.0, 0.3), window(0.8, 0.6)],
            ..Default::default()
        })
        .with_depth(Some(&map));
        let gpu = locals_gpu(&[two.clone(), two.clone()], 8192, None);
        assert_eq!(gpu.rasters.len(), 2, "one map, two layers, shared");
        assert_eq!(gpu.shapes.len(), 4);
        for s in &gpu.shapes {
            assert_eq!((s.kind, s.layer, s.wide), (7, 0, 0));
        }
        // Written far before near, it goes up in order.
        assert_eq!(gpu.shapes[1].a[..2], [0.6, 0.8]);
        let join = |hi: &[u8], lo: &[u8]| -> Vec<u16> {
            hi.iter()
                .zip(lo)
                .map(|(h, l)| (u16::from(*h) << 8) | u16::from(*l))
                .collect()
        };
        assert!(matches!(gpu.rasters[0].plane, Plane::Depth(_, true)));
        assert_eq!(join(&gpu.rasters[0].data(), &gpu.rasters[1].data()), data);
        assert!(!CachedLayer::of(&gpu.rasters[0]).matches(&gpu.rasters[1]));
        // A device of 16 a side: the map spread whole, then split.
        let small = locals_gpu(std::slice::from_ref(&two), 16, None);
        let (w, h) = small.rasters[0].size;
        assert!(w <= 16 && h <= 16, "{w}x{h}");
        let spread = super::super::reduce::words_spread(&data, 64, 32, w as usize, h as usize);
        assert_eq!(
            join(&small.rasters[0].data(), &small.rasters[1].data()),
            spread
        );
        assert_eq!(small.shapes[0].b[1..3], [w as f32, h as f32]);
        // No map yet: nothing, and no layer.
        let bare = local(Mask {
            components: vec![window(0.0, 0.3)],
            ..Default::default()
        });
        let none = locals_gpu(&[bare], 8192, None);
        assert_eq!(none.shapes[0].kind, 3);
        assert!(none.rasters.is_empty());
    }
}
