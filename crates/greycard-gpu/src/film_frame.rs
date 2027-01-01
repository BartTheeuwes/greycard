//! The film simulation's whole frame on the GPU: greycard-film's
//! [`Film::render`] on [`Path::Folded`], the per-pixel model's stages
//! (film.rs) with the spatial and random passes between them in
//! upstream's order: the halation and the scatter on the film's linear
//! exposure, the couplers' spread, the grain, the glare added to the
//! scan, and the scanner's unsharp mask.
//!
//! Nothing is the GPU's own. The blurs are the reference's kernels
//! ([`Film::plans`]) to the tap, the coarse grid's gather and return
//! included, and their sums run in the reference's order; sizes are
//! microns on the film, resolved by the reference for the frame's
//! pitch, so any render size sees one print. The random numbers are the
//! reference's: the same pcg3d of the same key, pixel, and counter, and
//! the same draws on them. Those draws are f64 there and f32 here, so a
//! grain's count can tip by one where a draw lands within f32's
//! rounding of a boundary; the test says how often and by how much.
//!
//! Every dispatch is paced ([`Paced`], §922): cut into bands of
//! workgroup rows, each submission held to [`crate::SUBMIT_BUDGET`].
//! The widest blurs (the couplers' tail, the halation's bounces) run on
//! the coarse grid as they do on the CPU, past 24 pixels the
//! recursion's shape stretched (`spatial::RECURSION_MAX_SIGMA`).
//!
//! An encoded output, or a model built without the fold, is declined
//! ([`Error::Unsupported`]): its scan is the CPU's table path, which has
//! no twin here yet.
//!
//! [`Path::Folded`]: greycard_film::Path::Folded

use std::sync::OnceLock;

use greycard_core::image::WorkingImage;
use greycard_film::Film;
use greycard_film::frame::GrainColor;
use greycard_film::grain::{Rng, stream};
use greycard_film::spatial::{Blur, Mixture};

use crate::film::{FilmTables, VOLUME};
use crate::pace::{Paced, PacedRun};
use crate::plumbing::{
    PICTURE, PICTURE_OUT, SAMPLED, STORAGE_BUFFER_READ, groups, layout_at, picture_texture,
    picture_view, pipeline, storage_texture, uniform,
};
use crate::{Context, Error, Image, Result};

/// The spatial kernels' uniform, laid out as WGSL lays it out.
#[repr(C)]
#[derive(Clone, Copy, Default, bytemuck::Pod, bytemuck::Zeroable)]
struct Q {
    size: [u32; 4],
    band: [u32; 4],
    ints: [i32; 4],
    offs: [u32; 4],
    f: [f32; 4],
    g: [f32; 4],
}

const _: () = assert!(std::mem::size_of::<Q>() == 96);

const WEIGHT: u32 = 1;
const ACC: u32 = 2;
const WITH_B: u32 = 4;
const RENORM: u32 = 8;

/// The workgroup edge of every kernel.
const GROUP: u32 = 16;

/// The most points the grain's axis may have: the shader's sixteen
/// halvings.
const MAX_AXIS_POINTS: usize = 1 << 16;

/// The full-frame planes a print's busiest stage has in use at once,
/// the couplers' spread: the log exposure, the correction, and a
/// blur's sum, answer, and scratch. Planes given back are kept for the
/// next to ask while all of a run's stay within so many
/// ([`Run::plane`]).
const PLANES: u64 = 9;

/// The bytes a pixel a print holds on the card at its peak: nine
/// full-frame planes ([`PLANES`], 36). Its input picture (12) goes once
/// it is exposed, with three planes made, and its output (12) is made
/// with three left, so neither is there beside the nine. Asked with a
/// third over, for a driver that is slow to take back what is let go.
/// Held by `a_print_holds_no_more_than_it_asks_room_for` and by
/// `print_timing` at 24 MP.
const PEAK_BYTES_A_PIXEL: u64 = 48;

/// The uniform slots a submission holds before it is sent early.
const SLOTS: u64 = 512;

/// Which bindings a kernel's layout holds.
#[derive(Clone, Copy, PartialEq)]
enum Family {
    /// One plane in, one plane added to, one out, and the numbers.
    Blur,
    /// Three planes and a picture in and out.
    Io,
    /// Three and three planes in, three out, and the model's tables.
    Model,
    /// Three planes in, the viewport's texture out.
    View,
}

/// The kernels, in the order of [`KERNELS`]: the index is the pacing's.
#[derive(Clone, Copy)]
enum K {
    FirV,
    FirH,
    CoarseRows,
    CoarseCols,
    CoarseDown,
    CoarseAcross,
    CoarseBack,
    Fill,
    ScatterMix,
    HaloMix,
    Particles,
    Lognormals,
    GrainSum,
    Unsharp,
    Unpack,
    Pack,
    LogE,
    Expose,
    Couplers,
    Develop,
    PrintScan,
    ViewOut,
    GuideCells,
}

const KERNELS: [(&str, Family); 23] = [
    ("fir_v", Family::Blur),
    ("fir_h", Family::Blur),
    ("coarse_rows", Family::Blur),
    ("coarse_cols", Family::Blur),
    ("coarse_down", Family::Blur),
    ("coarse_across", Family::Blur),
    ("coarse_back", Family::Blur),
    ("fill", Family::Blur),
    ("scatter_mix", Family::Blur),
    ("halo_mix", Family::Blur),
    ("particles", Family::Blur),
    ("lognormals", Family::Blur),
    ("grain_sum", Family::Blur),
    ("unsharp", Family::Blur),
    ("unpack_in", Family::Io),
    ("pack_out", Family::Io),
    ("log_e", Family::Io),
    ("expose_raw", Family::Model),
    ("couplers", Family::Model),
    ("develop", Family::Model),
    ("print_scan", Family::Model),
    ("view_out", Family::View),
    ("guide_cells", Family::Io),
];

fn r32() -> wgpu::BindingType {
    storage_texture(
        wgpu::TextureFormat::R32Float,
        wgpu::StorageTextureAccess::WriteOnly,
    )
}

pub(crate) struct Pipelines {
    blur: wgpu::BindGroupLayout,
    io: wgpu::BindGroupLayout,
    model: wgpu::BindGroupLayout,
    view: wgpu::BindGroupLayout,
    kernels: Vec<wgpu::ComputePipeline>,
}

impl Pipelines {
    pub(crate) fn new(device: &wgpu::Device) -> Self {
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("film frame"),
            source: wgpu::ShaderSource::Wgsl(source().into()),
        });
        let q = (9, uniform(true));
        #[allow(non_snake_case)]
        let R32 = r32();
        let blur = layout_at(
            device,
            "film frame blur",
            &[
                q,
                (10, SAMPLED),
                (13, SAMPLED),
                (16, R32),
                (19, STORAGE_BUFFER_READ),
            ],
        );
        let io = layout_at(
            device,
            "film frame io",
            &[
                (1, PICTURE),
                (2, PICTURE_OUT),
                q,
                (10, SAMPLED),
                (11, SAMPLED),
                (12, SAMPLED),
                (16, R32),
                (17, R32),
                (18, R32),
            ],
        );
        let model = layout_at(
            device,
            "film frame model",
            &[
                (0, uniform(false)),
                (1, PICTURE),
                (3, SAMPLED),
                (4, VOLUME),
                (5, VOLUME),
                (6, VOLUME),
                (7, VOLUME),
                (8, STORAGE_BUFFER_READ),
                q,
                (10, SAMPLED),
                (11, SAMPLED),
                (12, SAMPLED),
                (13, SAMPLED),
                (14, SAMPLED),
                (15, SAMPLED),
                (16, R32),
                (17, R32),
                (18, R32),
            ],
        );
        let view = layout_at(
            device,
            "film frame view",
            &[
                q,
                (10, SAMPLED),
                (11, SAMPLED),
                (12, SAMPLED),
                (
                    20,
                    storage_texture(
                        wgpu::TextureFormat::Rgba16Float,
                        wgpu::StorageTextureAccess::WriteOnly,
                    ),
                ),
            ],
        );
        let made = |l: &wgpu::BindGroupLayout| {
            device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("film frame"),
                bind_group_layouts: &[Some(l)],
                ..Default::default()
            })
        };
        let (pb, pi, pm, pv) = (made(&blur), made(&io), made(&model), made(&view));
        let kernels = KERNELS
            .iter()
            .map(|(entry, family)| {
                let l = match family {
                    Family::Blur => &pb,
                    Family::Io => &pi,
                    Family::Model => &pm,
                    Family::View => &pv,
                };
                pipeline(device, &module, l, entry)
            })
            .collect();
        Self {
            blur,
            io,
            model,
            view,
            kernels,
        }
    }
}

/// The shader: the per-pixel model's, and the passes after it.
pub(crate) fn source() -> String {
    format!(
        "{}\n{}",
        include_str!("film.wgsl"),
        with_halves!("film_frame.wgsl")
    )
}

/// A blur as the shader reads it: its taps' place in the numbers.
#[derive(Clone, Copy, Debug)]
enum Kernel {
    None,
    Fir { at: u32, r: u32 },
    Coarse { d: u32, at: u32, r: u32 },
}

impl Kernel {
    fn of(b: &Blur, data: &mut Vec<f32>) -> Self {
        let mut taps = |k: &[f32]| {
            let at = data.len() as u32;
            data.extend_from_slice(k);
            (at, (k.len() / 2) as u32)
        };
        match b {
            Blur::None => Kernel::None,
            Blur::Fir(k) => {
                let (at, r) = taps(k);
                Kernel::Fir { at, r }
            }
            Blur::Coarse { block, kernel } => {
                let (at, r) = taps(kernel);
                Kernel::Coarse {
                    d: *block as u32,
                    at,
                    r,
                }
            }
        }
    }
}

/// A mixture's parts, those of no weight left out as the reference
/// leaves them.
#[derive(Clone, Debug)]
struct Mix(Vec<(f32, Kernel)>);

impl Mix {
    fn of(m: &Mixture, data: &mut Vec<f32>) -> Self {
        Mix(m
            .parts
            .iter()
            .filter(|(w, _)| *w != 0.0)
            .map(|(w, b)| (*w, Kernel::of(b, data)))
            .collect())
    }
}

struct Halation {
    scatter: Option<(f32, [Mix; 3])>,
    halo: Option<([f32; 3], [Mix; 3], bool)>,
}

#[derive(Clone, Copy)]
struct Layer {
    q: [f32; 4],
    key: u32,
    /// A draw's swing from its mean, one the film's own.
    swing: f32,
}

struct Grain {
    /// `[sublayer][dye]`.
    layers: [[Layer; 3]; 3],
    clouds: [[Kernel; 3]; 3],
    /// Per dye, where the axis starts, and per sublayer and dye where
    /// its curve starts; every one `points` long.
    axis: [u32; 3],
    sub: [[u32; 3]; 3],
    points: [u32; 3],
    sign: f32,
    /// Per dye the micro-structure's key, and its log mean, log spread,
    /// and blur.
    micro: Option<([u32; 3], f32, f32, Kernel)>,
    density_min: [f32; 3],
    last: Kernel,
    /// The grained density's share of the film's.
    share: f32,
    /// The grain's color at a strength of its own.
    color: Option<GrainColor>,
}

struct Glare {
    key: u32,
    mu: f32,
    sigma: f32,
    blur: Kernel,
    /// The viewing white's linear output, which the glare is a share of.
    white: [f32; 3],
}

/// A film's tables and passes on the GPU, for [`Context::film_print`]:
/// made once a film, read by every print of it.
pub struct FilmPasses {
    tables: FilmTables,
    params: wgpu::Buffer,
    data: wgpu::Buffer,
    gain: f32,
    halation: Option<Halation>,
    couplers: Option<Mix>,
    grain: Option<Grain>,
    glare: Option<Glare>,
    unsharp: Option<(Kernel, f32)>,
}

impl FilmPasses {
    /// The bytes the tables and the numbers take on the device.
    pub fn bytes(&self) -> u64 {
        self.tables.bytes() + self.data.size()
    }
}

/// The guide's grid over a picture of which a print is the reduced one
/// (greycard-render's `GuideCells`), for
/// [`Context::film_print_to_viewport`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GuideGrid {
    /// What the picture was reduced by.
    pub factor: u32,
    /// The picture's own size, and its pixels to a cell each way.
    pub full: (u32, u32),
    pub scale: u32,
    /// Cells across and down.
    pub cells: (u32, u32),
    /// The luminance's weights, the mid grey it is counted in stops
    /// from, and the least it reads.
    pub luma: [f32; 3],
    pub mid: f32,
    pub floor: f32,
}

/// The lognormal's log mean and log spread for a linear mean `m` and
/// spread `s`, as `Rng::lognormal` makes them.
fn log_params(m: f64, s: f64) -> (f32, f32) {
    if m > 0.0 {
        let s2 = libm::log(1.0 + (s * s) / (m * m));
        ((libm::log(m) - s2 / 2.0) as f32, s2.sqrt() as f32)
    } else {
        (0.0, 0.0)
    }
}

/// A plane of one channel on the device.
struct Plane {
    view: wgpu::TextureView,
    w: u32,
    h: u32,
}

/// The stages of a print a test may run alone, each on a picture of
/// three planes, as greycard-film's `Film` methods of those names.
#[doc(hidden)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum FilmStage {
    /// `Film::halation`, on the film's linear exposure.
    Halation,
    /// `Film::develop`, on its log exposure: the couplers' spread, the
    /// density, and the grain.
    Develop,
    /// `Film::grain`, on its density.
    Grain,
    /// `Film::scan` on `Path::Folded`, on its density.
    Scan,
}

/// The seconds a megapixel a device's last whole print took, its bits;
/// zero while none is known ([`Context::film_seconds_per_megapixel`]).
/// Its clones are one rate.
#[doc(hidden)]
#[derive(Clone, Default)]
pub struct FilmRate(std::sync::Arc<std::sync::atomic::AtomicU64>);

impl FilmRate {
    /// [`Context::note_film_seconds_per_megapixel`].
    pub fn note(&self, seconds: f64) {
        if seconds.is_finite() && seconds > 0.0 {
            self.0
                .store(seconds.to_bits(), std::sync::atomic::Ordering::Relaxed);
        }
    }
}

impl Context {
    fn film_frame_pipelines(&self) -> Result<&Pipelines> {
        crate::build_once(
            &self.film_frame,
            &self.device,
            "building the film frame's pipelines",
            || Pipelines::new(&self.device),
        )
    }

    /// A film's tables and passes put on the GPU. [`Error::Unsupported`]
    /// for a model without the fold or with an encoded output, and for
    /// a film whose grain axis is past [`MAX_AXIS_POINTS`].
    pub fn film_passes(&self, film: &Film) -> Result<FilmPasses> {
        let model = film.model();
        if model.encodes() {
            return Err(Error::Unsupported(
                "a film with an encoded output, whose scan is the table path".into(),
            ));
        }
        let tables = self.film_tables(model)?;
        // The buffers are made in a scope of their own, so a card with no
        // room for them says so here, an error the stage's CPU print
        // stands in for, and never reaches the uncaptured handler.
        self.scoped("the film's passes", || self.film_passes_with(film, tables))
    }

    fn film_passes_with(&self, film: &Film, tables: FilmTables) -> Result<FilmPasses> {
        let model = film.model();
        let plans = film.plans();
        // The first number is the one tap of a blur of none.
        let mut data = vec![1.0f32];
        let halation = plans.halation.map(|h| Halation {
            scatter: h
                .scatter
                .as_ref()
                .map(|(s, m)| (*s as f32, m.each_ref().map(|m| Mix::of(m, &mut data)))),
            halo: h.halo.as_ref().map(|(a, m, renorm)| {
                (
                    a.map(|v| v as f32),
                    m.each_ref().map(|m| Mix::of(m, &mut data)),
                    *renorm,
                )
            }),
        });
        let couplers = plans.couplers.map(|m| Mix::of(m, &mut data));
        let grain = match plans.grain {
            None => None,
            Some(g) => {
                let mut axis = [0u32; 3];
                let mut points = [0u32; 3];
                for c in 0..3 {
                    let a = &g.axis[c];
                    let fine = (1..=MAX_AXIS_POINTS).contains(&a.len())
                        && g.sub.iter().all(|s| s[c].len() == a.len());
                    if !fine {
                        return Err(Error::Unsupported(format!(
                            "a film grain axis of {} points",
                            a.len()
                        )));
                    }
                    axis[c] = data.len() as u32;
                    points[c] = a.len() as u32;
                    data.extend(a.iter().map(|v| *v as f32));
                }
                let mut sub = [[0u32; 3]; 3];
                for (sl, row) in sub.iter_mut().enumerate() {
                    for (c, at) in row.iter_mut().enumerate() {
                        *at = data.len() as u32;
                        data.extend(g.sub[sl][c].iter().map(|v| *v as f32));
                    }
                }
                let layers = std::array::from_fn(|sl| {
                    std::array::from_fn(|c| {
                        let l = &g.layers[sl][c];
                        Layer {
                            q: [
                                l.dmax as f32,
                                l.dmin as f32,
                                l.n as f32,
                                l.uniformity as f32,
                            ],
                            key: Rng::key(
                                plans.seed,
                                stream::GRAIN + 3 * g.stream_channel(c) + sl as u32,
                            ),
                            swing: l.swing as f32,
                        }
                    })
                });
                let clouds = g
                    .clouds
                    .each_ref()
                    .map(|row| row.each_ref().map(|b| Kernel::of(b, &mut data)));
                let micro = g.micro.as_ref().map(|(sigma, blur)| {
                    let (mu, s) = log_params(1.0, *sigma);
                    (
                        std::array::from_fn(|c| {
                            Rng::key(plans.seed, stream::MICRO + g.stream_channel(c))
                        }),
                        mu,
                        s,
                        Kernel::of(blur, &mut data),
                    )
                });
                Some(Grain {
                    layers,
                    clouds,
                    axis,
                    sub,
                    points,
                    sign: if g.positive { -1.0 } else { 1.0 },
                    micro,
                    density_min: g.density_min.map(|v| v as f32),
                    last: Kernel::of(&g.last, &mut data),
                    share: g.share,
                    color: g.color,
                })
            }
        };
        let glare = plans.glare.map(|(g, blur)| {
            let (mu, sigma) = log_params(g.percent, g.roughness * g.percent);
            Glare {
                key: Rng::key(plans.seed, stream::GLARE),
                mu,
                sigma,
                blur: Kernel::of(blur, &mut data),
                white: model.xyz_to_output(model.view_xyz()).map(|v| v as f32),
            }
        });
        let unsharp = plans
            .unsharp
            .map(|(blur, amount)| (Kernel::of(blur, &mut data), *amount));
        let params = self.film_buffer(
            "film frame tables' params",
            &tables.params_bytes(),
            wgpu::BufferUsages::UNIFORM,
        );
        let data = self.film_buffer(
            "film frame numbers",
            bytemuck::cast_slice(&data),
            wgpu::BufferUsages::STORAGE,
        );
        Ok(FilmPasses {
            gain: tables.gain as f32,
            tables,
            params,
            data,
            halation,
            couplers,
            grain,
            glare,
            unsharp,
        })
    }

    /// Whether the film's print of a `width` by `height` frame may be
    /// asked of this device, before anything is made for it: not while
    /// the film's own shortage holds at that size
    /// ([`Context::film_short_of_memory`]), noted and checked at the
    /// frame's size, whatever smaller size a quick round prints at. A
    /// caller asks this first; [`Context::film_print`] does not.
    pub fn film_fits(&self, width: usize, height: usize) -> Result<()> {
        self.memory.film_room(width, height)
    }

    /// The bytes a print of a `width` by `height` picture holds on the
    /// card at its peak, its pictures and its planes, with room over
    /// ([`PEAK_BYTES_A_PIXEL`]). What a caller asks the card's free
    /// memory for before it prints.
    pub fn film_print_bytes(width: usize, height: usize) -> u64 {
        PEAK_BYTES_A_PIXEL * width as u64 * height as u64
    }

    /// The film's whole print of a picture already on the GPU, linear in
    /// the model's input space: [`Film::render`] on the folded path, the
    /// output a new [`Image`] in full floats. The picture is taken, and
    /// let go once the film is exposed to it.
    pub fn film_print(&self, image: Image, passes: &FilmPasses) -> Result<Image> {
        self.film_print_until(image, passes, &|| false)
    }

    /// [`Context::film_print`] asking `give_way` before each dispatch:
    /// a yes ends it there with [`Error::GaveWay`], nothing more sent but
    /// what a plane let go before that dispatch had to wait for.
    pub fn film_print_until(
        &self,
        image: Image,
        passes: &FilmPasses,
        give_way: &dyn Fn() -> bool,
    ) -> Result<Image> {
        self.film_frame_run(passes, (image.width, image.height), give_way, |run| {
            let raw = run.expose(image)?;
            let raw = run.halation(raw)?;
            let log = run.log_e(raw)?;
            let density = run.develop(log)?;
            run.scan(density)
        })
    }

    /// [`Context::film_print_until`], and the print as the viewport draws
    /// it beside it: a texture `Halves::from_image` of the print fills to
    /// the bit, written here rather than sent back up.
    pub fn film_print_shown(
        &self,
        image: Image,
        passes: &FilmPasses,
        give_way: &dyn Fn() -> bool,
    ) -> Result<(Image, wgpu::Texture)> {
        let mut shown = None;
        let size = (image.width, image.height);
        let print = self.film_frame_run(passes, size, give_way, |run| {
            let raw = run.expose(image)?;
            let raw = run.halation(raw)?;
            let log = run.log_e(raw)?;
            let density = run.develop(log)?;
            let print = run.scan(density)?;
            // Made as the packed picture is, once the idle planes are gone.
            run.let_go_to(0)?;
            run.holds(2 * plane_bytes(size.0, size.1));
            let texture = self.viewport_texture(size.0, size.1)?;
            run.view(&print, &texture)?;
            shown = Some(texture);
            Ok(print)
        })?;
        Ok((print, shown.expect("a run that ended wrote it")))
    }

    /// The film's print of a picture that stays on the device, straight
    /// into `out`, a texture of its size from
    /// [`Context::viewport_texture`], as `Halves::from_image` makes it of
    /// the print read back; and the means and the variances of `grid`'s
    /// cells over it, the first two channels of the picture handed back:
    /// all a held slider's move reads of its print, which waits for it.
    /// `give_way` as in [`Context::film_print_until`].
    pub fn film_print_to_viewport(
        &self,
        image: &Image,
        passes: &FilmPasses,
        out: &wgpu::Texture,
        grid: &GuideGrid,
        give_way: &dyn Fn() -> bool,
    ) -> Result<WorkingImage> {
        let pipes = self.film_frame_pipelines()?;
        let (w, h) = self.fits(image.width as usize, image.height as usize)?;
        let cells = self.scoped("the film's print", || {
            let mut run = Run::new(self, pipes, &passes.data, Some(passes), w, h);
            run.give_way = Some(give_way);
            let raw = run.exposed(image)?;
            let raw = run.halation(raw)?;
            let log = run.log_e(raw)?;
            let density = run.develop(log)?;
            let print = run.scan(density)?;
            run.view(&print, out)?;
            let cells = run.guide_cells(&print, grid)?;
            let peak = run.peak;
            run.paced.submit();
            self.film_print_held
                .store(peak, std::sync::atomic::Ordering::Relaxed);
            Ok(cells)
        })?;
        self.download(&cells)
    }

    /// [`Context::film_print`] with the card waited for after each of its
    /// parts, and the seconds each took: for a measurement, slower as a
    /// whole than the print it measures.
    #[doc(hidden)]
    pub fn film_print_parts(
        &self,
        image: Image,
        passes: &FilmPasses,
    ) -> Result<(Image, Vec<(&'static str, f64)>)> {
        let mut parts = Vec::new();
        let size = (image.width, image.height);
        let print = self.film_frame_run(passes, size, &|| false, |run| {
            run.parts = Some((std::time::Instant::now(), Vec::new()));
            let raw = run.expose(image)?;
            run.part("expose")?;
            let raw = run.halation(raw)?;
            run.part("halation")?;
            let log = run.log_e(raw)?;
            run.part("log exposure")?;
            let density = run.develop(log)?;
            run.part("grain")?;
            let out = run.scan(density)?;
            run.part("unsharp mask")?;
            parts = run.parts.take().map(|(_, p)| p).unwrap_or_default();
            Ok(out)
        })?;
        Ok((print, parts))
    }

    /// One stage of the print alone, on a picture of its three planes,
    /// for the tests ([`FilmStage`]).
    #[doc(hidden)]
    pub fn film_stage(
        &self,
        image: &Image,
        passes: &FilmPasses,
        stage: FilmStage,
    ) -> Result<Image> {
        let size = (image.width, image.height);
        self.film_frame_run(passes, size, &|| false, |run| {
            let planes = run.unpack(image)?;
            match stage {
                FilmStage::Halation => run.halation(planes),
                FilmStage::Develop => run.develop(planes),
                FilmStage::Grain => run.grain(planes),
                FilmStage::Scan => run.scan(planes),
            }
        })
    }

    /// The print on a working image in place: uploads, runs, and reads
    /// back, for the tests.
    pub fn film_print_image(&self, image: &mut WorkingImage, film: &Film) -> Result<()> {
        let passes = self.film_passes(film)?;
        let uploaded = self.upload(image)?;
        let out = self.film_print(uploaded, &passes)?;
        *image = self.download(&out)?;
        Ok(())
    }

    /// greycard-film's mixture of blurs on each plane of a picture, for
    /// the tests: [`Mixture::apply`] over a whole frame.
    #[doc(hidden)]
    pub fn film_mixture(&self, image: &Image, mixture: &Mixture) -> Result<Image> {
        let pipes = self.film_frame_pipelines()?;
        let (w, h) = self.fits(image.width as usize, image.height as usize)?;
        self.scoped("the film's blur", || {
            let mut data = vec![1.0f32];
            let mix = Mix::of(mixture, &mut data);
            let data = self.film_buffer(
                "film frame numbers",
                bytemuck::cast_slice(&data),
                wgpu::BufferUsages::STORAGE,
            );
            let mut run = Run::new(self, pipes, &data, None, w, h);
            let planes = run.unpack(image)?;
            let mut out = Vec::new();
            for p in planes {
                let m = run.mix(&p, &mix)?;
                run.give(p);
                out.push(m);
            }
            let out: [Plane; 3] = out.try_into().ok().expect("three planes");
            let image = run.pack(out)?;
            run.paced.submit();
            Ok(image)
        })
    }

    /// A run of `stages` over a frame of `size`, its three planes put
    /// together as a picture.
    fn film_frame_run(
        &self,
        passes: &FilmPasses,
        (w, h): (u32, u32),
        give_way: &dyn Fn() -> bool,
        stages: impl FnOnce(&mut Run<'_>) -> Result<[Plane; 3]>,
    ) -> Result<Image> {
        let pipes = self.film_frame_pipelines()?;
        let (w, h) = self.fits(w as usize, h as usize)?;
        self.scoped("the film's print", || {
            let mut run = Run::new(self, pipes, &passes.data, Some(passes), w, h);
            run.give_way = Some(give_way);
            let out = stages(&mut run)?;
            let image = run.pack(out)?;
            let peak = run.peak;
            run.paced.submit();
            self.film_print_held
                .store(peak, std::sync::atomic::Ordering::Relaxed);
            Ok(image)
        })
    }

    /// The most bytes the last print (or stage) held on the card at
    /// once, its pictures and its planes: what [`Context::film_print_bytes`]
    /// is held to, for the tests.
    #[doc(hidden)]
    pub fn film_print_held(&self) -> u64 {
        self.film_print_held
            .load(std::sync::atomic::Ordering::Relaxed)
    }

    /// The seconds a megapixel the last whole print on this device took,
    /// as its caller measured and noted it
    /// ([`Context::note_film_seconds_per_megapixel`]); none before the
    /// first. Held by the context, so a new device, or one made again
    /// after a loss, starts with none.
    pub fn film_seconds_per_megapixel(&self) -> Option<f64> {
        let bits = self.film_rate.0.load(std::sync::atomic::Ordering::Relaxed);
        (bits != 0).then(|| f64::from_bits(bits))
    }

    /// Note the seconds a megapixel a whole print on this device took:
    /// the latest stands, slower or quicker than the last. A figure not
    /// finite or not above zero is not noted.
    pub fn note_film_seconds_per_megapixel(&self, seconds: f64) {
        self.film_rate.note(seconds);
    }

    /// A hold of that rate, to note one without the context in hand, for
    /// a test whose context is a worker's.
    #[doc(hidden)]
    pub fn film_rate(&self) -> FilmRate {
        self.film_rate.clone()
    }

    /// The pixels of the print this device's free memory was last too
    /// short for, kept by the caller that asks the card for the room
    /// (none until then, or once it clears it): the device's own, so a
    /// new device starts clear.
    pub fn film_room_said(&self) -> &std::sync::Mutex<Option<usize>> {
        &self.film_room_said
    }

    /// Every band of the print's dispatches `rows` rows of workgroups,
    /// each alone in its submission (none: as the budget holds), for a
    /// test: the print must not depend on them.
    #[doc(hidden)]
    pub fn film_print_rows_a_submission(&self, rows: Option<u32>) {
        self.film_frame_pace.force_rows(rows);
    }

    /// How the print's runs since the last call were split.
    #[doc(hidden)]
    pub fn take_film_print_run(&self) -> PacedRun {
        self.film_frame_pace.take_run()
    }
}

/// What a dispatch binds beyond its uniform: planes in (`a`, `b`) and
/// out (`o`), and a picture in or out.
#[derive(Default)]
struct Binds<'p> {
    a: [Option<&'p Plane>; 3],
    b: [Option<&'p Plane>; 3],
    o: [Option<&'p Plane>; 3],
    pic: Option<&'p wgpu::TextureView>,
    out: Option<&'p wgpu::TextureView>,
}

/// One print's (or one stage's) run: its open submission and its planes.
struct Run<'a> {
    ctx: &'a Context,
    pipes: &'a Pipelines,
    data: &'a wgpu::Buffer,
    passes: Option<&'a FilmPasses>,
    paced: Paced<'a>,
    w: u32,
    h: u32,
    /// Planes given back, for the next to ask one of their size.
    pool: Vec<Plane>,
    /// The bytes of the pictures and planes there now, in use or in the
    /// pool, and the most there have been at once.
    held: u64,
    peak: u64,
    /// Stand-ins for what a layout holds and a kernel does not read or
    /// write: a plane read, three written, a picture read and written.
    spare_in: Plane,
    spare_out: [Plane; 3],
    spare_pic: wgpu::TextureView,
    spare_out_pic: wgpu::TextureView,
    /// The model's tables' views: the chromaticity table, the
    /// enlarger's nodes and cells, and the scanner's.
    tables: Option<[wgpu::TextureView; 5]>,
    /// Asked before each dispatch: a yes ends the run.
    give_way: Option<&'a dyn Fn() -> bool>,
    /// When the part under way began, and the seconds of those before it,
    /// where they are measured ([`Context::film_print_parts`]).
    parts: Option<(std::time::Instant, Vec<(&'static str, f64)>)>,
}

fn tex(binding: u32, v: &wgpu::TextureView) -> wgpu::BindGroupEntry<'_> {
    wgpu::BindGroupEntry {
        binding,
        resource: wgpu::BindingResource::TextureView(v),
    }
}

/// The bytes of a plane this size.
fn plane_bytes(w: u32, h: u32) -> u64 {
    4 * u64::from(w.max(1)) * u64::from(h.max(1))
}

fn new_plane(device: &wgpu::Device, w: u32, h: u32) -> Plane {
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("film frame plane"),
        size: wgpu::Extent3d {
            width: w.max(1),
            height: h.max(1),
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::R32Float,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::STORAGE_BINDING,
        view_formats: &[],
    });
    let view = texture.create_view(&Default::default());
    Plane { view, w, h }
}

/// The coarse grid's cells for a frame `n` pixels long: the first and
/// last cell laid back on it.
fn cell_of(p: i64, d: u32) -> i64 {
    libm::floor((p as f64 + 0.5) / f64::from(d) - 0.5) as i64
}

impl<'a> Run<'a> {
    fn new(
        ctx: &'a Context,
        pipes: &'a Pipelines,
        data: &'a wgpu::Buffer,
        passes: Option<&'a FilmPasses>,
        w: u32,
        h: u32,
    ) -> Self {
        let device = &ctx.device;
        let pic = |label, usage| picture_view(&picture_texture(device, label, (1, 1), usage));
        Self {
            ctx,
            pipes,
            data,
            passes,
            paced: Paced::new(
                ctx,
                "film print",
                &ctx.film_frame_pace,
                KERNELS.len(),
                SLOTS,
            ),
            w,
            h,
            pool: Vec::new(),
            held: 0,
            peak: 0,
            spare_in: new_plane(device, 1, 1),
            spare_out: std::array::from_fn(|_| new_plane(device, 1, 1)),
            spare_pic: pic("film frame spare", wgpu::TextureUsages::TEXTURE_BINDING),
            spare_out_pic: pic("film frame spare", wgpu::TextureUsages::STORAGE_BINDING),
            give_way: None,
            parts: None,
            tables: passes.map(|p| {
                let t = &p.tables;
                let enlarger = t.enlarger.as_ref().unwrap_or(&t.scanner);
                [
                    &t.tc,
                    &enlarger.nodes,
                    &enlarger.cells,
                    &t.scanner.nodes,
                    &t.scanner.cells,
                ]
                .map(|t| t.create_view(&Default::default()))
            }),
        }
    }

    /// A plane of this size: one given back, or a new one. Where a new
    /// one would take the run past [`PLANES`] full-frame planes, those
    /// given back go first, the coarse grids' before the frame's, as
    /// many as keep it within them or all there are.
    fn plane(&mut self, w: u32, h: u32) -> Result<Plane> {
        if let Some(i) = self.pool.iter().position(|p| p.w == w && p.h == h) {
            return Ok(self.pool.swap_remove(i));
        }
        let new = plane_bytes(w, h);
        self.let_go_to((PLANES * plane_bytes(self.w, self.h)).saturating_sub(new))?;
        self.holds(new);
        Ok(new_plane(&self.ctx.device, w, h))
    }

    /// So many bytes more there.
    fn holds(&mut self, bytes: u64) {
        self.held += bytes;
        self.peak = self.peak.max(self.held);
    }

    /// Planes of the pool let go until the run holds `most` bytes or
    /// none is left. What was recorded with them is sent and waited for
    /// first: the card takes a texture back only once nothing in flight
    /// reads it, and what is made next would otherwise be made beside
    /// it.
    fn let_go_to(&mut self, most: u64) -> Result<()> {
        if self.held <= most || self.pool.is_empty() {
            return Ok(());
        }
        self.paced.flush()?;
        let frame = self.size();
        self.pool.sort_by_key(|p| (p.w, p.h) != frame);
        while self.held > most
            && let Some(p) = self.pool.pop()
        {
            self.held -= plane_bytes(p.w, p.h);
        }
        Ok(())
    }

    fn give(&mut self, p: Plane) {
        self.pool.push(p);
    }

    fn give3(&mut self, planes: [Plane; 3]) {
        for p in planes {
            self.give(p);
        }
    }

    fn frame(&mut self) -> Result<Plane> {
        self.plane(self.w, self.h)
    }

    fn frames(&mut self) -> Result<[Plane; 3]> {
        Ok([self.frame()?, self.frame()?, self.frame()?])
    }

    /// A dispatch of `k` over a grid `w` by `h`, `cost` units of work
    /// an invocation, `q` its uniform (its band and its size set here).
    fn go(
        &mut self,
        k: K,
        (w, h): (u32, u32),
        cost: f64,
        mut q: Q,
        binds: Binds<'_>,
    ) -> Result<()> {
        if w == 0 || h == 0 {
            return Ok(());
        }
        if self.give_way.is_some_and(|g| g()) {
            return Err(Error::GaveWay);
        }
        let (_, family) = KERNELS[k as usize];
        let spare = &self.spare_in;
        let device = &self.ctx.device;
        let mut entries = vec![wgpu::BindGroupEntry {
            binding: 9,
            resource: self.paced.binding(),
        }];
        let outs: [&wgpu::TextureView; 3] =
            std::array::from_fn(|i| binds.o[i].map_or(&self.spare_out[i].view, |p| &p.view));
        let layout = match family {
            Family::Blur => {
                entries.push(tex(10, &binds.a[0].unwrap_or(spare).view));
                entries.push(tex(13, &binds.b[0].or(binds.a[0]).unwrap_or(spare).view));
                entries.push(tex(16, outs[0]));
                entries.push(wgpu::BindGroupEntry {
                    binding: 19,
                    resource: self.data.as_entire_binding(),
                });
                &self.pipes.blur
            }
            Family::Io => {
                entries.push(tex(1, binds.pic.unwrap_or(&self.spare_pic)));
                entries.push(tex(2, binds.out.unwrap_or(&self.spare_out_pic)));
                for i in 0..3 {
                    entries.push(tex(10 + i as u32, &binds.a[i].unwrap_or(spare).view));
                    entries.push(tex(16 + i as u32, outs[i]));
                }
                &self.pipes.io
            }
            Family::View => {
                for (i, a) in binds.a.iter().enumerate() {
                    entries.push(tex(10 + i as u32, &a.unwrap_or(spare).view));
                }
                entries.push(tex(
                    20,
                    binds.out.expect("a view's kernel with its texture"),
                ));
                &self.pipes.view
            }
            Family::Model => {
                let passes = self.passes.expect("a model's kernel with its passes");
                let views = self.tables.as_ref().expect("the tables' views");
                entries.push(wgpu::BindGroupEntry {
                    binding: 0,
                    resource: passes.params.as_entire_binding(),
                });
                entries.push(tex(1, binds.pic.unwrap_or(&self.spare_pic)));
                for (i, v) in views.iter().enumerate() {
                    entries.push(tex(3 + i as u32, v));
                }
                entries.push(wgpu::BindGroupEntry {
                    binding: 8,
                    resource: passes.tables.curves.as_entire_binding(),
                });
                for i in 0..3 {
                    entries.push(tex(10 + i as u32, &binds.a[i].unwrap_or(spare).view));
                    entries.push(tex(
                        13 + i as u32,
                        &binds.b[i].or(binds.a[i]).unwrap_or(spare).view,
                    ));
                    entries.push(tex(16 + i as u32, outs[i]));
                }
                &self.pipes.model
            }
        };
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some(KERNELS[k as usize].0),
            layout,
            entries: &entries,
        });
        drop(entries);
        q.size[0] = w;
        q.size[1] = h;
        q.size[2] = self.w;
        q.size[3] = self.h;
        let flags = q.band[1];
        let pipeline = &self.pipes.kernels[k as usize];
        self.paced.dispatch(
            k as usize,
            (pipeline, &group),
            (groups(w, GROUP), groups(h, GROUP)),
            f64::from(GROUP * GROUP) * cost,
            &|first| Q {
                band: [first * GROUP, flags, 0, 0],
                ..q
            },
        )
    }
}

impl Run<'_> {
    fn passes(&self) -> &FilmPasses {
        self.passes.expect("a print's run has its passes")
    }

    fn size(&self) -> (u32, u32) {
        (self.w, self.h)
    }

    /// The part `name` is recorded: where they are measured, sent and
    /// waited for.
    fn part(&mut self, name: &'static str) -> Result<()> {
        if self.parts.is_none() {
            return Ok(());
        }
        self.paced.flush()?;
        if let Some((began, parts)) = &mut self.parts {
            parts.push((name, began.elapsed().as_secs_f64()));
            *began = std::time::Instant::now();
        }
        Ok(())
    }

    /// A picture's three planes split out.
    fn unpack(&mut self, image: &Image) -> Result<[Plane; 3]> {
        // The caller's, there to the end.
        self.holds(3 * plane_bytes(self.w, self.h));
        let o = self.frames()?;
        let view = picture_view(&image.texture);
        let binds = Binds {
            o: [Some(&o[0]), Some(&o[1]), Some(&o[2])],
            pic: Some(&view),
            ..Default::default()
        };
        self.go(K::Unpack, self.size(), 1.0, Q::default(), binds)?;
        Ok(o)
    }

    /// Three planes put together as a picture, made once every other
    /// plane has gone.
    fn pack(&mut self, planes: [Plane; 3]) -> Result<Image> {
        self.let_go_to(0)?;
        self.holds(3 * plane_bytes(self.w, self.h));
        let texture = picture_texture(
            &self.ctx.device,
            "after the film's print, full floats",
            self.size(),
            wgpu::TextureUsages::TEXTURE_BINDING
                | wgpu::TextureUsages::STORAGE_BINDING
                | wgpu::TextureUsages::COPY_SRC,
        );
        let view = picture_view(&texture);
        let binds = Binds {
            a: [Some(&planes[0]), Some(&planes[1]), Some(&planes[2])],
            out: Some(&view),
            ..Default::default()
        };
        self.go(K::Pack, self.size(), 1.0, Q::default(), binds)?;
        Ok(Image {
            texture,
            width: self.w,
            height: self.h,
            threshold: OnceLock::new(),
        })
    }

    /// The planes in the viewport's texture.
    fn view(&mut self, planes: &[Plane; 3], out: &wgpu::Texture) -> Result<()> {
        let view = out.create_view(&Default::default());
        let binds = Binds {
            a: [Some(&planes[0]), Some(&planes[1]), Some(&planes[2])],
            out: Some(&view),
            ..Default::default()
        };
        self.go(K::ViewOut, self.size(), 2.0, Q::default(), binds)
    }

    /// The guide's cells over the planes: means, variances, and a plane
    /// of nothing.
    fn guide_cells(&mut self, planes: &[Plane; 3], g: &GuideGrid) -> Result<Image> {
        let (w, h) = g.cells;
        let texture = picture_texture(
            &self.ctx.device,
            "the guide's cells over the film's print",
            (w, h),
            wgpu::TextureUsages::TEXTURE_BINDING
                | wgpu::TextureUsages::STORAGE_BINDING
                | wgpu::TextureUsages::COPY_SRC,
        );
        let view = picture_view(&texture);
        let q = Q {
            ints: [g.full.0 as i32, g.full.1 as i32, 0, 0],
            offs: [g.factor, g.scale, 0, 0],
            f: [g.luma[0], g.luma[1], g.luma[2], g.mid],
            g: [g.floor, 0.0, 0.0, 0.0],
            ..Q::default()
        };
        let binds = Binds {
            a: [Some(&planes[0]), Some(&planes[1]), Some(&planes[2])],
            out: Some(&view),
            ..Default::default()
        };
        let across = f64::from(g.scale.div_ceil(g.factor) + 1);
        self.go(K::GuideCells, (w, h), 2.0 * across * across, q, binds)?;
        Ok(Image {
            texture,
            width: w,
            height: h,
            threshold: OnceLock::new(),
        })
    }

    /// `src` blurred into `dst`, its sum times `weight` where given and
    /// added to `prev` where given.
    fn blur(
        &mut self,
        src: &Plane,
        kernel: Kernel,
        weight: Option<f32>,
        prev: Option<&Plane>,
        dst: &Plane,
    ) -> Result<()> {
        let mut flags = 0;
        let mut q = Q::default();
        if let Some(w) = weight {
            flags |= WEIGHT;
            q.f[0] = w;
        }
        if prev.is_some() {
            flags |= ACC;
        }
        q.band[1] = flags;
        let size = self.size();
        match kernel {
            // The one tap of 1.0, the numbers' first.
            Kernel::None => {
                let binds = Binds {
                    a: [Some(src), None, None],
                    b: [prev, None, None],
                    o: [Some(dst), None, None],
                    ..Default::default()
                };
                self.go(K::FirH, size, 1.0, q, binds)
            }
            Kernel::Fir { at, r } => {
                let tmp = self.frame()?;
                let taps = f64::from(2 * r + 1);
                let qv = Q {
                    offs: [at, r, 0, 0],
                    ..Q::default()
                };
                let binds = Binds {
                    a: [Some(src), None, None],
                    o: [Some(&tmp), None, None],
                    ..Default::default()
                };
                self.go(K::FirV, size, taps, qv, binds)?;
                q.offs = [at, r, 0, 0];
                let binds = Binds {
                    a: [Some(&tmp), None, None],
                    b: [prev, None, None],
                    o: [Some(dst), None, None],
                    ..Default::default()
                };
                self.go(K::FirH, size, taps, q, binds)?;
                self.give(tmp);
                Ok(())
            }
            Kernel::Coarse { d, at, r } => {
                let (fw, fh) = (i64::from(self.w), i64::from(self.h));
                let ri = i64::from(r);
                let (bx0, bx1) = (cell_of(0, d), cell_of(fw - 1, d) + 1);
                let (by0, by1) = (cell_of(0, d), cell_of(fh - 1, d) + 1);
                let (gx0, gy0) = (bx0 - ri, by0 - ri);
                let gw = (bx1 + ri - gx0 + 1) as u32;
                let gh = (by1 + ri - gy0 + 1) as u32;
                let (nw, nh) = ((bx1 - bx0 + 1) as u32, (by1 - by0 + 1) as u32);
                let grid = Q {
                    ints: [gx0 as i32, gy0 as i32, bx0 as i32, by0 as i32],
                    offs: [at, r, d, 0],
                    ..Q::default()
                };
                let taps = f64::from(2 * r + 1);
                let gather = f64::from(3 * d);
                let rows = self.plane(gw, self.h)?;
                self.go(
                    K::CoarseRows,
                    (gw, self.h),
                    gather,
                    grid,
                    Binds {
                        a: [Some(src), None, None],
                        o: [Some(&rows), None, None],
                        ..Default::default()
                    },
                )?;
                let cells = self.plane(gw, gh)?;
                self.go(
                    K::CoarseCols,
                    (gw, gh),
                    gather,
                    grid,
                    Binds {
                        a: [Some(&rows), None, None],
                        o: [Some(&cells), None, None],
                        ..Default::default()
                    },
                )?;
                self.give(rows);
                let down = self.plane(gw, nh)?;
                self.go(
                    K::CoarseDown,
                    (gw, nh),
                    taps,
                    grid,
                    Binds {
                        a: [Some(&cells), None, None],
                        o: [Some(&down), None, None],
                        ..Default::default()
                    },
                )?;
                self.give(cells);
                let blurred = self.plane(nw, nh)?;
                self.go(
                    K::CoarseAcross,
                    (nw, nh),
                    taps,
                    grid,
                    Binds {
                        a: [Some(&down), None, None],
                        o: [Some(&blurred), None, None],
                        ..Default::default()
                    },
                )?;
                self.give(down);
                let back = Q {
                    band: q.band,
                    f: q.f,
                    ..grid
                };
                self.go(
                    K::CoarseBack,
                    size,
                    4.0,
                    back,
                    Binds {
                        a: [Some(&blurred), None, None],
                        b: [prev, None, None],
                        o: [Some(dst), None, None],
                        ..Default::default()
                    },
                )?;
                self.give(blurred);
                Ok(())
            }
        }
    }

    /// A blur alone, into a new plane.
    fn blurred(&mut self, src: &Plane, kernel: Kernel) -> Result<Plane> {
        let dst = self.frame()?;
        self.blur(src, kernel, None, None, &dst)?;
        Ok(dst)
    }

    /// A mixture of blurs of `src`, into a new plane: each part's
    /// weighted blur added to the sum of those before it
    /// (`Mixture::apply`).
    fn mix(&mut self, src: &Plane, mix: &Mix) -> Result<Plane> {
        let mut acc: Option<Plane> = None;
        for &(w, kernel) in &mix.0 {
            let dst = self.frame()?;
            self.blur(src, kernel, Some(w), acc.as_ref(), &dst)?;
            if let Some(old) = acc.replace(dst) {
                self.give(old);
            }
        }
        match acc {
            Some(a) => Ok(a),
            None => self.nothing(),
        }
    }

    /// A per-pixel kernel of one plane (and a second) into a new plane.
    fn one(&mut self, k: K, a: &Plane, b: Option<&Plane>, q: Q, cost: f64) -> Result<Plane> {
        let dst = self.frame()?;
        let binds = Binds {
            a: [Some(a), None, None],
            b: [b, None, None],
            o: [Some(&dst), None, None],
            ..Default::default()
        };
        self.go(k, self.size(), cost, q, binds)?;
        Ok(dst)
    }

    /// A per-pixel kernel of three planes (and three more) into three
    /// new ones.
    fn three(
        &mut self,
        k: K,
        a: &[Plane; 3],
        b: Option<&[Plane; 3]>,
        q: Q,
        cost: f64,
    ) -> Result<[Plane; 3]> {
        let o = self.frames()?;
        let binds = Binds {
            a: [Some(&a[0]), Some(&a[1]), Some(&a[2])],
            b: match b {
                Some(b) => [Some(&b[0]), Some(&b[1]), Some(&b[2])],
                None => [None; 3],
            },
            o: [Some(&o[0]), Some(&o[1]), Some(&o[2])],
            ..Default::default()
        };
        self.go(k, self.size(), cost, q, binds)?;
        Ok(o)
    }

    /// Filming: the film's linear exposure, held. The picture is let go
    /// once it is read.
    fn expose(&mut self, image: Image) -> Result<[Plane; 3]> {
        let picture = 3 * plane_bytes(self.w, self.h);
        self.holds(picture);
        let o = self.exposed(&image)?;
        self.paced.flush()?;
        drop(image);
        self.held -= picture;
        Ok(o)
    }

    /// The film's linear exposure to a picture that stays the caller's,
    /// its bytes the caller's to count.
    fn exposed(&mut self, image: &Image) -> Result<[Plane; 3]> {
        let o = self.frames()?;
        let view = picture_view(&image.texture);
        let q = Q {
            f: [self.passes().gain, 0.0, 0.0, 0.0],
            ..Q::default()
        };
        let binds = Binds {
            o: [Some(&o[0]), Some(&o[1]), Some(&o[2])],
            pic: Some(&view),
            ..Default::default()
        };
        self.go(K::Expose, self.size(), 30.0, q, binds)?;
        Ok(o)
    }

    /// The scatter and the bounces on the linear exposure, per channel
    /// (`frame::halate`).
    fn halation(&mut self, raw: [Plane; 3]) -> Result<[Plane; 3]> {
        let passes = self.passes.expect("passes");
        let Some(h) = &passes.halation else {
            return Ok(raw);
        };
        let mut out = Vec::with_capacity(3);
        for (c, e0) in raw.into_iter().enumerate() {
            let e1 = match &h.scatter {
                Some((s, mix)) => {
                    let scattered = self.mix(&e0, &mix[c])?;
                    let q = Q {
                        f: [*s, 0.0, 0.0, 0.0],
                        ..Q::default()
                    };
                    let e1 = self.one(K::ScatterMix, &e0, Some(&scattered), q, 1.0)?;
                    self.give(scattered);
                    self.give(e0);
                    e1
                }
                None => e0,
            };
            let e = match &h.halo {
                Some((a, mix, renorm)) if a[c] > 0.0 => {
                    let glow = self.mix(&e1, &mix[c])?;
                    let q = Q {
                        band: [0, if *renorm { RENORM } else { 0 }, 0, 0],
                        f: [a[c], 0.0, 0.0, 0.0],
                        ..Q::default()
                    };
                    let e = self.one(K::HaloMix, &e1, Some(&glow), q, 1.0)?;
                    self.give(glow);
                    self.give(e1);
                    e
                }
                _ => e1,
            };
            out.push(e);
        }
        Ok(out.try_into().ok().expect("three planes"))
    }

    /// The log exposure.
    fn log_e(&mut self, raw: [Plane; 3]) -> Result<[Plane; 3]> {
        let o = self.frames()?;
        let binds = Binds {
            a: [Some(&raw[0]), Some(&raw[1]), Some(&raw[2])],
            o: [Some(&o[0]), Some(&o[1]), Some(&o[2])],
            ..Default::default()
        };
        self.go(K::LogE, self.size(), 3.0, Q::default(), binds)?;
        self.give3(raw);
        Ok(o)
    }

    /// Developing: the couplers' correction spread, the density, and
    /// the grain (`Film::develop`).
    fn develop(&mut self, log: [Plane; 3]) -> Result<[Plane; 3]> {
        let passes = self.passes.expect("passes");
        let density = match &passes.couplers {
            Some(mix) => {
                let corr = self.three(K::Couplers, &log, None, Q::default(), 20.0)?;
                let mut spread = Vec::with_capacity(3);
                for p in corr {
                    spread.push(self.mix(&p, mix)?);
                    self.give(p);
                }
                let spread: [Plane; 3] = spread.try_into().ok().expect("three planes");
                let q = Q {
                    band: [0, WITH_B, 0, 0],
                    ..Q::default()
                };
                let d = self.three(K::Develop, &log, Some(&spread), q, 20.0)?;
                self.give3(spread);
                d
            }
            None => self.three(K::Develop, &log, None, Q::default(), 20.0)?,
        };
        self.give3(log);
        self.part("couplers and density")?;
        self.grain(density)
    }

    /// The grain on the density, per dye: drawn ([`Run::draw`]), then
    /// blended with the density before it where its share is under one;
    /// or, its color at a strength of its own, the two strengths' apart
    /// (`frame::grainy`).
    fn grain(&mut self, density: [Plane; 3]) -> Result<[Plane; 3]> {
        let passes = self.passes.expect("passes");
        let Some(g) = &passes.grain else {
            return Ok(density);
        };
        if let Some(color) = &g.color {
            return self.grain_split(g, color, density);
        }
        let mut out = Vec::with_capacity(3);
        for (c, d) in density.into_iter().enumerate() {
            // The density before the grain, kept only for a blend.
            if g.share < 1.0 {
                let last = self.draw(g, c, None, &d)?;
                out.push(self.blend(&d, &last, g.share)?);
                self.give(d);
                self.give(last);
            } else {
                out.push(self.draw_over(g, c, None, d)?);
            }
        }
        Ok(out.try_into().ok().expect("three planes"))
    }

    /// The density grained at the color's strength, and what the one
    /// grained at the brightness's has over it in brightness laid on as
    /// a neutral. Dye by dye, that brightness gathered as each is made,
    /// so no more planes are held than [`PLANES`].
    fn grain_split(
        &mut self,
        g: &Grain,
        color: &GrainColor,
        density: [Plane; 3],
    ) -> Result<[Plane; 3]> {
        let mut over: Option<Plane> = None;
        let mut colored = Vec::with_capacity(3);
        for (c, d) in density.into_iter().enumerate() {
            let own = g.layers[0][c].swing;
            let swing = color.swing as f32;
            // One draw serves both where they swing alike.
            let one = if own == swing && g.share > 0.0 && color.share > 0.0 {
                Some(self.draw(g, c, None, &d)?)
            } else {
                None
            };
            let bright = self.grained(g, c, g.share, own, one.as_ref(), &d)?;
            let kept = self.grained(g, c, color.share, swing, one.as_ref(), &d)?;
            if let Some(one) = one {
                self.give(one);
            }
            // At a share of none each is the density itself.
            let more = self.plus(
                bright.as_ref().unwrap_or(&d),
                kept.as_ref().unwrap_or(&d),
                -1.0,
            )?;
            if let Some(bright) = bright {
                self.give(bright);
            }
            colored.push(match kept {
                Some(k) => {
                    self.give(d);
                    k
                }
                None => d,
            });
            let sum = match over.take() {
                Some(o) => o,
                None => self.nothing()?,
            };
            over = Some(self.plus(&sum, &more, color.weights[c])?);
            self.give(sum);
            self.give(more);
        }
        let over = over.expect("three dyes");
        let mut out = Vec::with_capacity(3);
        for (p, n) in colored.into_iter().zip(color.neutral) {
            out.push(self.plus(&p, &over, n)?);
            self.give(p);
        }
        self.give(over);
        Ok(out.try_into().ok().expect("three planes"))
    }

    /// Dye `c`'s density `d` grained at a strength, from the draw `one`
    /// where it is made already; none at a share of none, `d` as it is.
    fn grained(
        &mut self,
        g: &Grain,
        c: usize,
        share: f32,
        swing: f32,
        one: Option<&Plane>,
        d: &Plane,
    ) -> Result<Option<Plane>> {
        if share == 0.0 {
            return Ok(None);
        }
        if let Some(one) = one {
            return Ok(Some(self.blend(d, one, share)?));
        }
        let drawn = self.draw(g, c, Some(swing), d)?;
        if share == 1.0 {
            return Ok(Some(drawn));
        }
        let mixed = self.blend(d, &drawn, share)?;
        self.give(drawn);
        Ok(Some(mixed))
    }

    /// A plane of zeros.
    fn nothing(&mut self) -> Result<Plane> {
        let dst = self.frame()?;
        let binds = Binds {
            o: [Some(&dst), None, None],
            ..Default::default()
        };
        self.go(K::Fill, self.size(), 1.0, Q::default(), binds)?;
        Ok(dst)
    }

    /// `share` of the grained density and the rest the density before
    /// it: the scatter's kernel, `(1 - s) a + s b`.
    fn blend(&mut self, before: &Plane, grained: &Plane, share: f32) -> Result<Plane> {
        let q = Q {
            f: [share, 0.0, 0.0, 0.0],
            ..Q::default()
        };
        self.one(K::ScatterMix, before, Some(grained), q, 1.0)
    }

    /// `a + by b`: the bounces' kernel, not renormalized.
    fn plus(&mut self, a: &Plane, b: &Plane, by: f32) -> Result<Plane> {
        let q = Q {
            f: [by, 0.0, 0.0, 0.0],
            ..Q::default()
        };
        self.one(K::HaloMix, a, Some(b), q, 1.0)
    }

    /// Dye `c`'s density with its grain drawn, each draw at `swing` or
    /// the layers' own: each sublayer's grains and their clouds
    /// blurred, summed, times the micro-structure where it acts, less
    /// the fog, and the last blur (`frame::draw`).
    fn draw(&mut self, g: &Grain, c: usize, swing: Option<f32>, d: &Plane) -> Result<Plane> {
        let sum = self.crystals(g, c, swing, d)?;
        self.fogless(g, c, sum)
    }

    /// [`Run::draw`] of a density nothing reads after: it goes back as
    /// soon as the crystals are drawn.
    fn draw_over(&mut self, g: &Grain, c: usize, swing: Option<f32>, d: Plane) -> Result<Plane> {
        let sum = self.crystals(g, c, swing, &d)?;
        self.give(d);
        self.fogless(g, c, sum)
    }

    /// The three sublayers' grains, their clouds blurred, summed.
    fn crystals(&mut self, g: &Grain, c: usize, swing: Option<f32>, d: &Plane) -> Result<Plane> {
        let mut sum: Option<Plane> = None;
        for sl in 0..3 {
            let layer = g.layers[sl][c];
            let q = Q {
                offs: [g.axis[c], g.points[c], g.sub[sl][c], layer.key],
                f: layer.q,
                g: [g.sign, swing.unwrap_or(layer.swing), 0.0, 0.0],
                ..Q::default()
            };
            let grains = self.one(K::Particles, d, None, q, 40.0)?;
            let next = self.frame()?;
            self.blur(&grains, g.clouds[sl][c], None, sum.as_ref(), &next)?;
            self.give(grains);
            if let Some(old) = sum.replace(next) {
                self.give(old);
            }
        }
        Ok(sum.expect("three sublayers"))
    }

    /// The sum of the sublayers times the micro-structure, less the fog,
    /// under the last blur.
    fn fogless(&mut self, g: &Grain, c: usize, sum: Plane) -> Result<Plane> {
        let mut q = Q {
            f: [g.density_min[c], 0.0, 0.0, 0.0],
            ..Q::default()
        };
        let fogless = match &g.micro {
            Some((keys, mu, sigma, blur)) => {
                let lq = Q {
                    offs: [0, 0, 0, keys[c]],
                    f: [*mu, *sigma, 1.0, 0.0],
                    ..Q::default()
                };
                let field = self.field(lq)?;
                let field_b = self.blurred(&field, *blur)?;
                self.give(field);
                q.band[1] = WITH_B;
                let f = self.one(K::GrainSum, &sum, Some(&field_b), q, 1.0)?;
                self.give(field_b);
                f
            }
            None => self.one(K::GrainSum, &sum, None, q, 1.0)?,
        };
        self.give(sum);
        let last = self.blurred(&fogless, g.last)?;
        self.give(fogless);
        Ok(last)
    }

    /// A field of lognormals.
    fn field(&mut self, q: Q) -> Result<Plane> {
        let dst = self.frame()?;
        let binds = Binds {
            o: [Some(&dst), None, None],
            ..Default::default()
        };
        self.go(K::Lognormals, self.size(), 10.0, q, binds)?;
        Ok(dst)
    }

    /// Printing and the folded scan, the glare added, and the unsharp
    /// mask (`Film::scan` on `Path::Folded`).
    fn scan(&mut self, density: [Plane; 3]) -> Result<[Plane; 3]> {
        let passes = self.passes.expect("passes");
        let glare = match &passes.glare {
            Some(g) => {
                let q = Q {
                    offs: [0, 0, 0, g.key],
                    f: [g.mu, g.sigma, 100.0, 0.0],
                    ..Q::default()
                };
                let field = self.field(q)?;
                let b = self.blurred(&field, g.blur)?;
                self.give(field);
                Some((b, g.white))
            }
            None => None,
        };
        self.part("glare")?;
        let mut q = Q::default();
        let rgb = match &glare {
            Some((field, white)) => {
                q.band[1] = WITH_B;
                q.g = [white[0], white[1], white[2], 0.0];
                let o = self.frames()?;
                let binds = Binds {
                    a: [Some(&density[0]), Some(&density[1]), Some(&density[2])],
                    b: [Some(field), None, None],
                    o: [Some(&o[0]), Some(&o[1]), Some(&o[2])],
                    ..Default::default()
                };
                self.go(K::PrintScan, self.size(), 60.0, q, binds)?;
                o
            }
            None => self.three(K::PrintScan, &density, None, q, 60.0)?,
        };
        if let Some((field, _)) = glare {
            self.give(field);
        }
        self.give3(density);
        self.part("print and scan")?;
        let Some((blur, amount)) = passes.unsharp else {
            return Ok(rgb);
        };
        let mut out = Vec::with_capacity(3);
        for v in rgb {
            let b = self.blurred(&v, blur)?;
            let q = Q {
                f: [amount, 0.0, 0.0, 0.0],
                ..Q::default()
            };
            out.push(self.one(K::Unsharp, &v, Some(&b), q, 1.0)?);
            self.give(b);
            self.give(v);
        }
        Ok(out.try_into().ok().expect("three planes"))
    }
}

#[cfg(test)]
mod tests {
    /// The shader parses and validates without a device.
    #[test]
    fn the_shader_parses_and_validates() {
        let source = super::source();
        let module = naga::front::wgsl::parse_str(&source)
            .unwrap_or_else(|e| panic!("film_frame.wgsl:\n{}", e.emit_to_string(&source)));
        naga::valid::Validator::new(
            naga::valid::ValidationFlags::all(),
            naga::valid::Capabilities::all(),
        )
        .validate(&module)
        .unwrap_or_else(|e| panic!("film_frame.wgsl: {e:?}"));
    }

    /// The uniform's fields sit where the WGSL struct puts them.
    #[test]
    fn the_uniform_is_laid_out_as_the_shader_reads_it() {
        use super::Q;
        use std::mem::offset_of;
        let module = naga::front::wgsl::parse_str(&super::source()).unwrap();
        let (_, ty) = module
            .types
            .iter()
            .find(|(_, t)| t.name.as_deref() == Some("Q"))
            .expect("film_frame.wgsl has Q");
        let naga::TypeInner::Struct { members, span } = &ty.inner else {
            panic!("Q is not a struct");
        };
        assert_eq!(*span as usize, std::mem::size_of::<Q>());
        for (field, offset) in [
            ("size", offset_of!(Q, size)),
            ("band", offset_of!(Q, band)),
            ("ints", offset_of!(Q, ints)),
            ("offs", offset_of!(Q, offs)),
            ("f", offset_of!(Q, f)),
            ("g", offset_of!(Q, g)),
        ] {
            let member = members
                .iter()
                .find(|m| m.name.as_deref() == Some(field))
                .unwrap_or_else(|| panic!("Q.{field}"));
            assert_eq!(member.offset as usize, offset, "Q.{field}");
        }
    }

    /// Every kernel the host names is an entry of the shader.
    #[test]
    fn every_kernel_is_an_entry_point() {
        let module = naga::front::wgsl::parse_str(&super::source()).unwrap();
        for (entry, _) in super::KERNELS {
            assert!(
                module.entry_points.iter().any(|e| e.name == entry),
                "{entry}"
            );
        }
    }
}
