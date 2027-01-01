//! The viewport renderer: the engine's image as an `Rgba16Float` texture
//! on Slint's device, drawn through the shader in `viewport.wgsl` into
//! a display-sized texture that Slint shows as an image.

use std::sync::Arc;

use crate::display::Lut3d;
use anyhow::{Context, Result};
use greycard_render::halves::Halves;

use crate::Rgba8;
use crate::scope::{self, ClipEnd, Scope};
use greycard_core::lut;
use greycard_edit::curve::LUT_SIZE;
use greycard_edit::mask::{LinearRamp, Shape};
use greycard_edit::{
    BlackWhite, Color, CurveLut, Grain, Light, Mixer, OutputSharpen, Tint, Vignette,
};
use greycard_gpu::wgpu as gpu;
use greycard_render::finish::{DepthRef, Local, MAX_LOCALS, RasterRef, Source};

mod draw;
mod edges;
pub use edges::PastEdge;
#[cfg(test)]
mod edges_tests;
mod follow;
mod grain_field;
mod inputs;
mod lend;
#[cfg(test)]
mod lend_tests;
mod locals;
#[cfg(test)]
mod magnified_tests;
pub mod magnify;
pub(crate) mod minify;
mod osharp;
#[cfg(test)]
mod sibling_tests;
pub use lend::STAND_IN_SIDE;
mod peaking;
pub mod reduce;
#[cfg(test)]
mod reduced_tests;
mod sample;
mod scopes;
#[cfg(test)]
mod spent_exposure_tests;
#[cfg(test)]
mod tests;
mod variants;
pub use variants::VariantBuild;
#[cfg(test)]
mod variants_tests;
#[cfg(test)]
mod vignette_tests;
#[cfg(test)]
mod whites_pole_tests;
mod wide_mean;

use self::locals::{Brushes, LocalsGpu, locals_gpu, range_reads};

pub use self::scopes::Tap;

pub use self::peaking::{MOST_RECTS, shown_rect};
pub use self::sample::{SAMPLE_SIZES, sample_reach, sample_size, texel_of};

/// The canvas's five levels, by name, index matching `app.slint`'s
/// `canvas-colors` swatches and the shader's `canvas` uniform:
/// black, three greys, the third about 18% grey as displayed, and
/// white.
pub const CANVAS_NAMES: [&str; 5] = ["Black", "Dark grey", "Mid grey", "Light grey", "White"];

/// The same five levels' encoded sRGB fractions: the hex `app.slint`
/// paints the Rectangle behind the viewport with (#0f0f0f, #262626,
/// #2e2e2e, #444444, #ffffff), so the shader's margin agrees with it
/// exactly.
const CANVAS_LEVELS: [f32; 5] = [15.0 / 255.0, 38.0 / 255.0, 46.0 / 255.0, 68.0 / 255.0, 1.0];

fn canvas_index(choice: i32) -> usize {
    (choice.max(0) as usize).min(CANVAS_LEVELS.len() - 1)
}

/// A canvas choice's color, encoded sRGB, for the shader's uniform.
pub fn canvas_rgb(choice: i32) -> [f32; 3] {
    let v = CANVAS_LEVELS[canvas_index(choice)];
    [v, v, v]
}

/// A canvas choice's name, for the settings file.
pub fn canvas_name(choice: i32) -> &'static str {
    CANVAS_NAMES[canvas_index(choice)]
}

/// A name from the settings file back to its choice, the first
/// (black) when it names none of the five.
pub fn canvas_choice(name: &str) -> i32 {
    CANVAS_NAMES.iter().position(|n| *n == name).unwrap_or(0) as i32
}

/// Eight band values as two vec4s.
fn halves(v: &[f32; 8]) -> [[f32; 4]; 2] {
    [[v[0], v[1], v[2], v[3]], [v[4], v[5], v[6], v[7]]]
}

/// The clipping warnings: which ends of the output to paint over in
/// the viewport, the shadows blue and the highlights red, where a
/// channel lands in the histogram's end bins (`scope::Clipping`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Warn {
    pub shadows: bool,
    pub highlights: bool,
}

impl Warn {
    /// As the shader takes it: bit 1 the shadows, bit 2 the highlights.
    fn bits(self) -> u32 {
        (self.shadows as u32) | ((self.highlights as u32) << 1)
    }
}

/// What one frame of the viewport shows of the edit.
#[derive(Debug, Clone, PartialEq)]
pub struct View {
    /// Target pixels, which are physical pixels, a frame pixel.
    pub zoom: f32,
    /// A picture pixel's side in frame pixels: 1 where the view is
    /// in the picture's own pixels, less for a copy smaller than the
    /// picture it stands for (the loupe's `tile_view`). Past 1:1 of
    /// these the view draws each as a block (`magnify`); 0 for a draw
    /// that reads between pixels at any zoom (the scopes' analysis).
    pub pixel: f32,
    /// The setting that draws picture pixels as blocks past 1:1, at a
    /// whole zoom only (`magnify::blocked`); off, the view past 1:1 is
    /// the bilinear, as below it.
    pub blocks: bool,
    pub center: (f32, f32),
    /// Whether the center is drawn put on the target's pixel grid
    /// (`magnify::aligned_center`), so a pan moves the picture by whole
    /// target pixels: the window's views. Off, the center is drawn
    /// where it is, between pixels as it falls.
    pub on_grid: bool,
    pub light: Light,
    pub mixer: Mixer,
    /// Global vibrance and saturation, in the same pass as the mixer.
    pub color: Color,
    /// The conversion to black and white, in that pass after them.
    pub bw: BlackWhite,
    /// The global look's tint, last in that pass.
    pub tint: Tint,
    /// The picture's orientation, turn and perspective: the
    /// plane-to-source matrix (`Geometry::matrix`), the perspective's
    /// row (`Geometry::perspective`), the plane's size, and whether a
    /// plane pixel lands between source pixels.
    pub matrix: [[f32; 2]; 2],
    pub persp: [f32; 2],
    pub plane: (f32, f32),
    pub cubic: bool,
    /// The frame may reach past the picture's edge
    /// (`Geometry::past_edge`), and what of it the picture does not
    /// cover is drawn black, as the export writes it, not as the
    /// canvas. Off while cropping, where the frame is the bounds and
    /// the canvas shows past the picture as it always has.
    pub empty_black: bool,
    /// What fills the part of the frame past the picture's edge
    /// (`Geometry::fills_edge`), over the black of `empty_black` and,
    /// while cropping, within the crop.
    pub past: PastEdge,
    /// The crop in the frame's pixels, left, top, right, and bottom,
    /// where the frame is the bounds and `past` is shown within the crop
    /// alone; none where it is shown wherever the frame reaches.
    pub past_within: Option<[f32; 4]>,
    /// The rectangle of the leveled plane the view shows, source
    /// pixels: the crop, or the turned source's bounds while cropping.
    pub frame_origin: (f32, f32),
    pub frame_size: (f32, f32),
    /// The point curves, baked.
    pub curves: CurveLut,
    /// Working-space matrix, rows, for the white balance preview.
    pub white: [[f32; 3]; 3],
    /// The local adjustments, baked, in the edit's order.
    pub locals: Vec<Local>,
    /// A mask to paint over the picture, by index.
    pub show_mask: Option<usize>,
    /// Paint the sharpen's blend mask, which the worker put in the
    /// picture's alpha.
    pub show_sharpen: bool,
    /// Paint where the output sharpen acts: the share of the
    /// difference from the blur its threshold passes
    /// (`output_sharpen::passed`), worked out in the sharpen's last
    /// draw.
    pub show_output_sharpen: bool,
    /// Draw the shown mask's weight alone, as grey, rather than the
    /// picture under it: what the GPU check reads back.
    pub mask_alone: bool,
    /// Write this local's mask coverage into the alpha, for the
    /// scopes to weigh by (`scope.wgsl`). Only the analysis draw of
    /// [`Renderer::analyze`] sets it; the alpha is 1 otherwise.
    pub weigh_by: Option<usize>,
    /// Write into the alpha the share of each pixel the picture covers
    /// where the frame reaches past its edge (`empty_black`), and leave
    /// the pixel the picture's own color, for the scopes to weigh by
    /// as they do by a mask: they count the picture, not the black
    /// beside it. Only the analysis draw of [`Renderer::analyze`] sets
    /// it.
    pub weigh_share: bool,
    pub vignette: Vignette,
    pub grain: Grain,
    /// What the film lays of its grain, its brightness and its color
    /// (`Edit::film`): where any of it shows on a film's print
    /// ([`Source::Film`]) it stands in for [`View::grain`]
    /// ([`View::picture_grain`]).
    pub film_grain: greycard_edit::GrainLaid,
    /// The unsharp mask on the finished picture, its radius in the
    /// window's pixels under 1:1 and the full-size picture's past it
    /// (`osharp`).
    pub output_sharpen: OutputSharpen,
    /// The clipping warnings to paint over the picture.
    pub warn: Warn,
    /// Replace the rendered picture with a per-channel clipping view for this
    /// end ([`Clipping::view`](crate::scope::Clipping::view)): clipped highlights
    /// on black, or clipped shadows on white. Overrides all other overlays.
    pub clipping: Option<ClipEnd>,
    /// Focus peaking: the sharpest parts of the picture as displayed
    /// painted over it in this color, encoded (`crate::peaking`).
    pub peaking: Option<[f32; 3]>,
    /// The canvas outside the frame, encoded sRGB: the panel's
    /// choice, matching what the Rectangle behind the viewport
    /// paints (`app.slint`'s `canvas-colors`), so the two agree.
    pub canvas: [f32; 3],
    /// A raw's scene or a picture already rendered: whether the
    /// baseline and the display curve apply (`finish::Source`).
    pub source: Source,
    /// The display curve per channel or AgX, for a scene.
    pub display_curve: greycard_edit::DisplayCurve,
    /// The camera profile's own tone curve in the display curve's
    /// place, for a scene (`greycard_render::profile_tone`).
    pub profile_tone: Option<greycard_render::profile_tone::ProfileTone>,
    /// Quarter turns clockwise the frame has been turned since the
    /// picture on the GPU was developed: the view is of the turned
    /// source, and the shader reads the texture through the turn, so
    /// a frame turned shows turned at once, masks and all, while its
    /// develop is still on the way.
    pub source_turn: u8,
}

/// The look table on the GPU, and what the shader needs beside it.
///
/// The table it holds is remembered so that a strength moved on the
/// slider does not send the whole of it again; it is let go of, with
/// the texture, the moment the edit names no table (`set_look(None)`).
#[derive(Clone)]
struct LookTable {
    texture: gpu::Texture,
    /// The table the texture holds, to tell a new one from the same
    /// one at another strength. `None` when the texture is the
    /// identity placeholder.
    of: Option<Arc<lut::Lut3d>>,
    /// Strength, nodes an axis, which transfer function, a gamma.
    params: [f32; 4],
    min: [f32; 4],
    max: [f32; 4],
    to_lut: [[f32; 4]; 3],
    from_lut: [[f32; 4]; 3],
}

/// One picture of the compare view: an encoded texture, the view of
/// it, and the rectangle of the target it is drawn into.
pub struct Tile<'a> {
    pub texture: &'a gpu::Texture,
    /// The picture's size the view is in: the texture's, or more where
    /// [`Renderer::encoded_texture`] made it smaller to fit the device.
    pub full: (u32, u32),
    pub view: View,
    pub rect: (u32, u32, u32, u32),
}

impl View {
    /// A view of nothing at the identity everywhere: what a clear
    /// draws under, and what an encoded picture, which the look never
    /// touches, is drawn with.
    pub fn blank() -> Self {
        View {
            zoom: 1.0,
            pixel: 1.0,
            blocks: false,
            center: (0.0, 0.0),
            on_grid: false,
            light: Light::default(),
            mixer: Mixer::default(),
            color: Color::default(),
            bw: BlackWhite::OFF,
            tint: Tint::default(),
            matrix: [[1.0, 0.0], [0.0, 1.0]],
            persp: [0.0, 0.0],
            plane: (1.0, 1.0),
            cubic: false,
            empty_black: false,
            past: PastEdge::Empty,
            past_within: None,
            frame_origin: (0.0, 0.0),
            frame_size: (1.0, 1.0),
            curves: greycard_edit::Curves::default().bake(),
            white: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
            locals: Vec::new(),
            show_mask: None,
            show_sharpen: false,
            show_output_sharpen: false,
            mask_alone: false,
            weigh_by: None,
            weigh_share: false,
            vignette: Vignette::default(),
            grain: Grain::default(),
            film_grain: Default::default(),
            output_sharpen: OutputSharpen::default(),
            warn: Warn::default(),
            clipping: None,
            peaking: None,
            canvas: [0.0; 3],
            source: Source::SCENE,
            display_curve: greycard_edit::DisplayCurve::Channels,
            profile_tone: None,
            source_turn: 0,
        }
    }

    /// A blank view with `edit`'s look on it, as the viewport shows it:
    /// the light through its switch, the mixer as the black and white
    /// leaves it, the curves with the grading baked in, the vignette
    /// and the grain. The one place the viewport reads them from an
    /// edit, so the parity test reads them the same way.
    pub fn with_look(edit: &greycard_edit::Edit) -> Self {
        View {
            light: edit.light.effective(),
            mixer: edit.acting_mixer(),
            color: edit.color,
            bw: edit.bw,
            tint: edit.tint,
            curves: edit.curves.bake_with(&edit.grading),
            display_curve: edit.display_curve,
            vignette: edit.vignette,
            grain: edit.grain,
            film_grain: edit.film.grain_laid(),
            output_sharpen: edit.output_sharpen,
            ..View::blank()
        }
    }

    /// The picture's own grain as the view draws it: none on a film's
    /// print whose film lays its own on (`finish::film_grain`).
    pub fn picture_grain(&self) -> Grain {
        greycard_render::finish::film_grain(self.grain, self.source, self.film_grain)
    }

    /// This view as its pixels depend on it: over a film's print, whose
    /// film spent the Exposure ([`Source::baseline`] cancels it), at no
    /// Exposure, so a move of it is the same view until the print it
    /// asks for lands. As it is where a mask's shape reads the picture
    /// (a range window, over lightness or color): the shader reads it at
    /// the Exposure (`Params::range`), whatever the source. A refined
    /// mask's raster is made at the Exposure too, and is in
    /// [`View::locals`].
    fn as_drawn(&self) -> std::borrow::Cow<'_, View> {
        if self.source.is_film() && self.light.exposure != 0.0 && range_reads(&self.locals) == 0.0 {
            let light = Light {
                exposure: 0.0,
                ..self.light
            };
            return std::borrow::Cow::Owned(View {
                light,
                ..self.clone()
            });
        }
        std::borrow::Cow::Borrowed(self)
    }
}

pub struct Renderer {
    device: gpu::Device,
    queue: gpu::Queue,
    /// The full shader's pipeline: every part in, the reference the
    /// variants are held to, and what draws until one is built.
    pipeline: gpu::RenderPipeline,
    /// The shader compiled for the kind of edit ([`variants`]).
    variants: std::sync::Mutex<variants::Variants>,
    /// Under [`VariantBuild::Checked`], each draw through a variant
    /// as the target held it after, and the same draw through the full
    /// shader, to compare.
    #[cfg(test)]
    checks: std::sync::Mutex<Vec<(gpu::Texture, gpu::Texture)>>,
    layout: gpu::BindGroupLayout,
    sampler: gpu::Sampler,
    source: Option<gpu::Texture>,
    /// The source's own size, as its texture stands (not turned by
    /// `View::source_turn`): the texture's, unless the picture was past
    /// the device's textures and went up reduced ([`reduce`]). The view
    /// is in these pixels whatever the texture holds.
    full: (u32, u32),
    /// The device's largest texture side, which nothing made from a
    /// picture's size may pass.
    most_side: u32,
    /// The largest a target the size of a view is made, a side: the
    /// device's.
    most_target: u32,
    /// The last reduced picture said in the log, its size and factor,
    /// so a develop of the same frame again is not said again; none
    /// once a picture that fits went up.
    reduced_said: Option<((u32, u32), u32)>,
    /// The last picture size the card had no room to put up, and the
    /// while one as large goes up reduced at once ([`Self::upload`]).
    shortage: greycard_gpu::Shortage,
    /// The texels the card last had room for, after it had none for a
    /// picture: while the shortage holds, a picture as large goes up no
    /// larger than this, whatever its own size.
    short_fit: u64,
    /// The picture's own size and the factor it went up reduced by for
    /// want of room, past what the device's side asks: what the planes
    /// beside it are reduced by too ([`Self::source_factor`]).
    stepped: Option<((u32, u32), u32)>,
    /// A test's card that refuses an upload of this many texels or
    /// more, its texture asked past the device's side; none at zero.
    #[cfg(any(test, feature = "testing"))]
    refuse_upload_from: u64,
    /// The source holds encoded sRGB bytes rather than the engine's
    /// linear picture: the camera's JPEG, shown through the monitor's
    /// table alone.
    encoded: bool,
    target: Option<gpu::Texture>,
    lut: gpu::Texture,
    /// The table an encoded picture goes through: sRGB in, the
    /// monitor's RGB out, no output space and no proof, since the
    /// camera's JPEG is sRGB whatever the export sheet says.
    lut_encoded: gpu::Texture,
    lut_sampler: gpu::Sampler,
    brushes: Brushes,
    /// The wide rasters, a Sky's past the raster rule, in an array of
    /// their own.
    wide: Brushes,
    /// The tone equalizer's guide plane, its cells before the filter,
    /// and how the read is held there, Rgba16Float: a stop is a stop, so
    /// half floats hold it to a thousandth of one, and at a texel to
    /// every few dozen source pixels the whole is a few megabytes.
    guide: gpu::Texture,
    /// Its `Params::guide`: the source pixels the texture covers, and
    /// whether there is a plane to read.
    guide_cover: [f32; 4],
    /// The masks' detail planes, Rgba16Float at the source's size:
    /// texture, clarity, haze, and structure
    /// (`greycard_render::detail::DetailPlanes`). A texel of nothing when there
    /// are none.
    detail: gpu::Texture,
    /// The sharpen's delta, R16Float at the source's size
    /// (`DetailPlanes::sharpen`); a texel of nothing when there is
    /// none.
    sharpen: gpu::Texture,
    /// The bands and the delta it holds, and what came with them, to
    /// know them again (`set_detail`).
    detail_of: Option<HeldPlanes>,
    /// The picture the range masks read, from before the Detail
    /// section, Rgba16Float at the source's size
    /// (`DetailPlanes::sample`): 192 MB at 24 MP, 360 MB at 45 MP, up
    /// only while a drawn mask reads it ([`Renderer::sync_sample`]). A
    /// texel of nothing otherwise, and the masks read the source.
    sample: gpu::Texture,
    /// The picture it holds, to know it again, and whether it holds
    /// one (`Params::range_sample`).
    sample_of: Option<std::sync::Weak<greycard_core::image::WorkingImage>>,
    /// The picture the last develop handed on for it, shared with the
    /// engine's base, which goes up when a drawn mask reads it.
    sample_held: Option<Arc<greycard_core::image::WorkingImage>>,
    /// Its `Params::detail` and `Params::detail_clip`.
    detail_meta: [f32; 4],
    detail_clip: [f32; 4],
    /// Its `Params::frame_range`.
    frame_range: [f32; 4],
    /// The look table the picture finishes through.
    look: LookTable,
    /// Working space to the output's, rows: the export's space, so
    /// the viewport shows what the export will hold.
    output: [[f32; 3]; 3],
    oklab: greycard_render::finish::Oklab,
    scopes: Scopes,
    /// What the target holds: the size and the view it was drawn
    /// for. `render` draws again only for another view or size, or
    /// after the source or a table changed underneath (`redraw`),
    /// so a window at rest costs no frame.
    drawn: Option<(u32, u32, View)>,
    redraw: bool,
    /// The last change of what the pictures are drawn from (the source,
    /// its planes, a table), numbered across every renderer, and the
    /// change of another's this one last took up ([`Renderer::follow`]).
    change: u64,
    followed: Option<u64>,
    /// The peaking passes, made the first time peaking is on.
    peaking: Option<peaking::Peaking>,
    /// The display table carries the proof's gamut marks.
    gamut_marks: bool,
    /// The most taps a side the view averages over a pixel below 1:1
    /// (`minify::MOST_TAPS`); one draws the single tap at its center
    /// at every zoom, which the tests compare against.
    most_taps: u32,
    /// The output sharpen's passes and targets.
    osharp: osharp::OutputSharpen,
    /// The black and white's wide mean, up while the view reads it:
    /// 8 bytes a texel of the source, 360 MB at 45 MP
    /// ([`Renderer::sync_wide`]).
    wide_mean: wide_mean::WideMean,
    /// The grain past 1:1, drawn ahead once a picture pixel of what
    /// the view shows ([`grain_field`]).
    grain_field: grain_field::GrainField,
    /// What is past the picture's edge, up while the view shows it
    /// ([`edges`]).
    edges: edges::EdgeStrips,
    /// The developed picture in memory while its texture is lent to the
    /// card for a model's run, a stand-in drawn meanwhile
    /// ([`Renderer::lend`]).
    lent: Option<lend::Lent>,
}

/// The scopes: the whole image drawn small through the same shader,
/// binned by a compute pass, read back a frame later. The bins are
/// the histogram and then, when the panel asks for one, the waveform
/// or the vectorscope; see [`crate::scope`].
struct Scopes {
    pipeline: gpu::ComputePipeline,
    layout: gpu::BindGroupLayout,
    /// The scopes' analysis: the whole frame drawn small to the export
    /// space's encoded values, which the bins and the readout read.
    main: scopes::Readback,
    /// A histogram taken short of the look's end
    /// ([`Renderer::histogram_at`]), its own read back beside the
    /// scopes'.
    tap: scopes::Readback,
    /// The same frame through the monitor's table, for the navigator.
    navigator: Option<gpu::Texture>,
    /// The analysis picture and the navigator's, read back beside the
    /// bins: their staging buffer, the two one after the other at the
    /// pictures' height, the read on its way, and the last navigator
    /// picture read, not yet taken.
    picture_staging: Option<gpu::Buffer>,
    picture_in_flight: Option<std::sync::mpsc::Receiver<Result<(), gpu::BufferAsyncError>>>,
    picture: Option<Rgba8>,
    /// The last picture read, kept: what the readout under the
    /// pointer reads, so it lands on the scopes' own traces.
    pixels: Option<Rgba8>,
    /// A new source came in since the picture in flight was taken:
    /// that picture is the last image's, perhaps at another shape,
    /// and is not kept for the readout.
    source_changed: bool,
    /// How many frames have been opened.
    pictures: u64,
    /// `pictures` when the source came in: the frame it is of. A
    /// tapped histogram is tagged with it, and one of an earlier frame
    /// is let go.
    source_picture: u64,
}

impl Renderer {
    /// A renderer drawing through the full shader alone until
    /// [`Self::set_variant_build`] says when to build its variants.
    pub fn new(device: &gpu::Device, queue: &gpu::Queue) -> Self {
        Self::with_shader(device, queue, include_str!("../viewport.wgsl"))
    }

    /// When the shader's variants for the kind of edit are built
    /// ([`VariantBuild`]): the caller's choice, so a window builds them
    /// behind its frames and a test draws as it says, not as the
    /// timing falls.
    pub fn set_variant_build(&mut self, build: VariantBuild) {
        self.variants
            .get_mut()
            .unwrap_or_else(|e| e.into_inner())
            .build = build;
    }

    /// A second renderer on this one's device and queue, building its
    /// variants as this one does: for a picture drawn beside this
    /// one's (the before and after view), with its own source, guide,
    /// planes, look, and target.
    pub fn sibling(&self) -> Self {
        let build = self
            .variants
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .build;
        let mut sibling = Self::new(&self.device, &self.queue);
        sibling.set_variant_build(build);
        sibling
    }

    /// Under [`VariantBuild::Checked`]: every draw through a variant
    /// since the last check, as the target held it, is the full
    /// shader's: to the byte where the driver compiles the two alike,
    /// within a level's rounding where it does not.
    #[cfg(test)]
    pub(crate) fn check_variants(&self) {
        let checks = std::mem::take(&mut *self.checks.lock().unwrap());
        for (drawn, full) in checks {
            let (drawn, full) = (
                self.read_texture(&drawn).expect("read the variant's draw"),
                self.read_texture(&full).expect("read the full shader's"),
            );
            variants::assert_the_same_picture(
                drawn.as_raw(),
                full.as_raw(),
                "a variant's draw against the full shader's",
            );
        }
    }

    /// [`Self::new`] drawing through `wgsl` in the viewport shader's
    /// place: for the tests, which hold the shader to a variant of it.
    pub(crate) fn with_shader(device: &gpu::Device, queue: &gpu::Queue, wgsl: &str) -> Self {
        let shader = device.create_shader_module(gpu::ShaderModuleDescriptor {
            label: Some("viewport"),
            source: gpu::ShaderSource::Wgsl(wgsl.into()),
        });
        let layout = device.create_bind_group_layout(&gpu::BindGroupLayoutDescriptor {
            label: Some("viewport"),
            entries: &[
                gpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: gpu::ShaderStages::FRAGMENT,
                    ty: gpu::BindingType::Buffer {
                        ty: gpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                gpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: gpu::ShaderStages::FRAGMENT,
                    ty: gpu::BindingType::Texture {
                        sample_type: gpu::TextureSampleType::Float { filterable: true },
                        view_dimension: gpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                gpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: gpu::ShaderStages::FRAGMENT,
                    ty: gpu::BindingType::Sampler(gpu::SamplerBindingType::Filtering),
                    count: None,
                },
                gpu::BindGroupLayoutEntry {
                    binding: 3,
                    visibility: gpu::ShaderStages::FRAGMENT,
                    ty: gpu::BindingType::Texture {
                        sample_type: gpu::TextureSampleType::Float { filterable: true },
                        view_dimension: gpu::TextureViewDimension::D3,
                        multisampled: false,
                    },
                    count: None,
                },
                gpu::BindGroupLayoutEntry {
                    binding: 4,
                    visibility: gpu::ShaderStages::FRAGMENT,
                    ty: gpu::BindingType::Sampler(gpu::SamplerBindingType::Filtering),
                    count: None,
                },
                gpu::BindGroupLayoutEntry {
                    binding: 5,
                    visibility: gpu::ShaderStages::FRAGMENT,
                    ty: gpu::BindingType::Buffer {
                        ty: gpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                // The locals, their tables and their shapes.
                gpu::BindGroupLayoutEntry {
                    binding: 6,
                    visibility: gpu::ShaderStages::FRAGMENT,
                    ty: gpu::BindingType::Buffer {
                        ty: gpu::BufferBindingType::Storage { read_only: true },
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                gpu::BindGroupLayoutEntry {
                    binding: 7,
                    visibility: gpu::ShaderStages::FRAGMENT,
                    ty: gpu::BindingType::Buffer {
                        ty: gpu::BufferBindingType::Storage { read_only: true },
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                gpu::BindGroupLayoutEntry {
                    binding: 8,
                    visibility: gpu::ShaderStages::FRAGMENT,
                    ty: gpu::BindingType::Buffer {
                        ty: gpu::BufferBindingType::Storage { read_only: true },
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                // The camera profile's tone curve, as its table.
                gpu::BindGroupLayoutEntry {
                    binding: 17,
                    visibility: gpu::ShaderStages::FRAGMENT,
                    ty: gpu::BindingType::Buffer {
                        ty: gpu::BufferBindingType::Storage { read_only: true },
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                // The black and white's wide mean, full floats read by
                // load.
                gpu::BindGroupLayoutEntry {
                    binding: 18,
                    visibility: gpu::ShaderStages::FRAGMENT,
                    ty: gpu::BindingType::Texture {
                        sample_type: gpu::TextureSampleType::Float { filterable: false },
                        view_dimension: gpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                // The grain past 1:1 drawn ahead, half floats read by
                // load.
                gpu::BindGroupLayoutEntry {
                    binding: 19,
                    visibility: gpu::ShaderStages::FRAGMENT,
                    ty: gpu::BindingType::Texture {
                        sample_type: gpu::TextureSampleType::Float { filterable: false },
                        view_dimension: gpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                // The strips past the picture's edge, half floats read by
                // load.
                gpu::BindGroupLayoutEntry {
                    binding: 20,
                    visibility: gpu::ShaderStages::FRAGMENT,
                    ty: gpu::BindingType::Texture {
                        sample_type: gpu::TextureSampleType::Float { filterable: false },
                        view_dimension: gpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                // The brushes, a layer each.
                gpu::BindGroupLayoutEntry {
                    binding: 9,
                    visibility: gpu::ShaderStages::FRAGMENT,
                    ty: gpu::BindingType::Texture {
                        sample_type: gpu::TextureSampleType::Float { filterable: true },
                        view_dimension: gpu::TextureViewDimension::D2Array,
                        multisampled: false,
                    },
                    count: None,
                },
                // The tone equalizer's guide plane.
                gpu::BindGroupLayoutEntry {
                    binding: 10,
                    visibility: gpu::ShaderStages::FRAGMENT,
                    ty: gpu::BindingType::Texture {
                        sample_type: gpu::TextureSampleType::Float { filterable: true },
                        view_dimension: gpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                // The masks' detail planes.
                gpu::BindGroupLayoutEntry {
                    binding: 12,
                    visibility: gpu::ShaderStages::FRAGMENT,
                    ty: gpu::BindingType::Texture {
                        sample_type: gpu::TextureSampleType::Float { filterable: true },
                        view_dimension: gpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                // The sharpen's delta for the masks' Sharpen.
                gpu::BindGroupLayoutEntry {
                    binding: 14,
                    visibility: gpu::ShaderStages::FRAGMENT,
                    ty: gpu::BindingType::Texture {
                        sample_type: gpu::TextureSampleType::Float { filterable: true },
                        view_dimension: gpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                // The range masks' picture from before the Detail section.
                gpu::BindGroupLayoutEntry {
                    binding: 15,
                    visibility: gpu::ShaderStages::FRAGMENT,
                    ty: gpu::BindingType::Texture {
                        sample_type: gpu::TextureSampleType::Float { filterable: true },
                        view_dimension: gpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                // The wide rasters, a layer each.
                gpu::BindGroupLayoutEntry {
                    binding: 13,
                    visibility: gpu::ShaderStages::FRAGMENT,
                    ty: gpu::BindingType::Texture {
                        sample_type: gpu::TextureSampleType::Float { filterable: true },
                        view_dimension: gpu::TextureViewDimension::D2Array,
                        multisampled: false,
                    },
                    count: None,
                },
                // The output sharpen's luminance blurred across, full
                // floats read by load, a layer a radius.
                gpu::BindGroupLayoutEntry {
                    binding: 16,
                    visibility: gpu::ShaderStages::FRAGMENT,
                    ty: gpu::BindingType::Texture {
                        sample_type: gpu::TextureSampleType::Float { filterable: false },
                        view_dimension: gpu::TextureViewDimension::D2Array,
                        multisampled: false,
                    },
                    count: None,
                },
                // The look table. Read by node, not sampled: the
                // interpolation is tetrahedral, so it needs no
                // sampler and takes no filtering.
                gpu::BindGroupLayoutEntry {
                    binding: 11,
                    visibility: gpu::ShaderStages::FRAGMENT,
                    ty: gpu::BindingType::Texture {
                        sample_type: gpu::TextureSampleType::Float { filterable: true },
                        view_dimension: gpu::TextureViewDimension::D3,
                        multisampled: false,
                    },
                    count: None,
                },
            ],
        });
        let pipeline_layout = device.create_pipeline_layout(&gpu::PipelineLayoutDescriptor {
            label: Some("viewport"),
            bind_group_layouts: &[Some(&layout)],
            ..Default::default()
        });
        let pipeline = viewport_pipeline(device, &pipeline_layout, &shader, "viewport");
        // The full shader alone until the caller says otherwise; this
        // crate's tests hold every draw's variant to it.
        #[cfg(not(test))]
        let build = VariantBuild::Off;
        #[cfg(test)]
        let build = VariantBuild::Checked;
        let variants = variants::Variants::new(wgsl, &pipeline_layout, build);
        let osharp = osharp::OutputSharpen::new(device, &shader, &pipeline_layout);
        let wide_mean = wide_mean::WideMean::new(device, &shader);
        let grain_field = grain_field::GrainField::new(device, &shader);
        let sampler = device.create_sampler(&gpu::SamplerDescriptor {
            label: Some("viewport"),
            mag_filter: gpu::FilterMode::Linear,
            min_filter: gpu::FilterMode::Linear,
            ..Default::default()
        });
        let lut_sampler = device.create_sampler(&gpu::SamplerDescriptor {
            label: Some("display lut"),
            mag_filter: gpu::FilterMode::Linear,
            min_filter: gpu::FilterMode::Linear,
            address_mode_u: gpu::AddressMode::ClampToEdge,
            address_mode_v: gpu::AddressMode::ClampToEdge,
            address_mode_w: gpu::AddressMode::ClampToEdge,
            ..Default::default()
        });
        let lut = Self::lut_texture(device, queue, &Lut3d::identity());
        let lut_encoded = Self::lut_texture(device, queue, &Lut3d::identity());
        // Two nodes an axis of identity, so the binding always has a
        // texture; a strength of zero is what makes it do nothing.
        let look = LookTable {
            texture: Self::look_texture(device, queue, &lut::Lut3d::identity(2)),
            of: None,
            params: [0.0, 2.0, 0.0, 0.0],
            min: [0.0; 4],
            max: [1.0, 1.0, 1.0, 0.0],
            to_lut: [
                [1.0, 0.0, 0.0, 0.0],
                [0.0, 1.0, 0.0, 0.0],
                [0.0, 0.0, 1.0, 0.0],
            ],
            from_lut: [
                [1.0, 0.0, 0.0, 0.0],
                [0.0, 1.0, 0.0, 0.0],
                [0.0, 0.0, 1.0, 0.0],
            ],
        };
        let guide = Self::guide_texture(device, 1, 1);
        let detail = Self::detail_texture(device, 1, 1);
        let sharpen = Self::sharpen_texture(device, 1, 1);
        let output = greycard_render::export::Space::Srgb.matrix();
        Self {
            scopes: Scopes::new(device),
            drawn: None,
            redraw: true,
            change: follow::next_change(),
            followed: None,
            peaking: None,
            gamut_marks: false,
            most_taps: minify::MOST_TAPS,
            osharp,
            wide_mean,
            grain_field,
            edges: edges::EdgeStrips::new(device),
            lent: None,
            device: device.clone(),
            queue: queue.clone(),
            pipeline,
            variants: std::sync::Mutex::new(variants),
            #[cfg(test)]
            checks: Default::default(),
            layout,
            sampler,
            source: None,
            full: (1, 1),
            most_side: device.limits().max_texture_dimension_2d.max(1),
            most_target: device.limits().max_texture_dimension_2d.max(1),
            reduced_said: None,
            shortage: Default::default(),
            short_fit: u64::MAX,
            stepped: None,
            #[cfg(any(test, feature = "testing"))]
            refuse_upload_from: 0,
            encoded: false,
            target: None,
            lut,
            lut_encoded,
            lut_sampler,
            brushes: Brushes::empty(device, "brushes"),
            wide: Brushes::empty(device, "wide rasters"),
            guide,
            guide_cover: [1.0, 1.0, 0.0, 0.0],
            detail,
            sharpen,
            detail_of: None,
            sample: Self::sample_texture(device, 1, 1),
            sample_of: None,
            sample_held: None,
            detail_meta: [1.0, 1.0, 1.0, 0.0],
            detail_clip: [-1.0, 0.0, 0.0, 0.0],
            frame_range: Self::TYPICAL_RANGE,
            look,
            output,
            oklab: greycard_render::finish::Oklab::for_working_space(),
        }
    }
}

#[cfg(test)]
impl Drop for Renderer {
    /// The draws through a variant not yet checked, checked.
    fn drop(&mut self) {
        if !std::thread::panicking() && !crate::lost::lost() {
            self.check_variants();
        }
    }
}

/// The viewport's pipeline of `shader`'s `fs_main` into the display
/// texture: the full shader's, and each variant's.
fn viewport_pipeline(
    device: &gpu::Device,
    layout: &gpu::PipelineLayout,
    shader: &gpu::ShaderModule,
    label: &str,
) -> gpu::RenderPipeline {
    device.create_render_pipeline(&gpu::RenderPipelineDescriptor {
        label: Some(label),
        layout: Some(layout),
        vertex: gpu::VertexState {
            module: shader,
            entry_point: Some("vs_main"),
            buffers: &[],
            compilation_options: Default::default(),
        },
        fragment: Some(gpu::FragmentState {
            module: shader,
            entry_point: Some("fs_main"),
            compilation_options: Default::default(),
            targets: &[Some(TARGET_FORMAT.into())],
        }),
        primitive: gpu::PrimitiveState::default(),
        depth_stencil: None,
        multisample: gpu::MultisampleState::default(),
        multiview_mask: None,
        cache: None,
    })
}

/// The planes' bands and delta on the GPU, by the allocations they
/// came in, and what came with them.
type HeldPlanes = (
    std::sync::Weak<[half::f16]>,
    Option<std::sync::Weak<[half::f16]>>,
    greycard_render::detail::DetailMeta,
);

/// The display texture's format: plain bytes, encoded by the shader,
/// because Slint's renderer shows every texture's bytes as they are.
const TARGET_FORMAT: gpu::TextureFormat = gpu::TextureFormat::Rgba8Unorm;

/// The shortest long side a developed picture is taken down to for want
/// of the card's room: about a laptop screen's width, so a reduced
/// picture still fills the window at fit. A card with no room even then
/// keeps the picture it had up.
pub const FLOOR_SIDE: u32 = 1024;
