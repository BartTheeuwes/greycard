//! The viewport's transform on the CPU: exposure, contrast, the tone
//! shifts, the black point, the tone curve, the look table, the matrix
//! to the output space and the sRGB encoding, over a whole image, for
//! export, with local adjustments blended in where their masks say.
//! The reference the shader in `viewport.wgsl` is held to.

use crate::detail::DetailMeta;
use crate::profile_tone::ProfileTone;
use std::sync::Arc;

use greycard_core::color::Matrix3;
use greycard_core::image::WorkingImage;
use greycard_core::lut;
use greycard_edit::brush::{Raster, Raster16};
use greycard_edit::curve::{CurveLut, color_shift, lookup};
use greycard_edit::mask::Sample;
use greycard_edit::mixer::{BANDS, MEAN_RADIUS, confidence};
use greycard_edit::output_sharpen::{RADIUS_MAX, RADIUS_MIN, SHARE_MAX, SHARE_MIN, THRESHOLD_MAX};
use greycard_edit::{
    BlackWhite, Color, DisplayCurve, Edit, Grain, GrainLaid, Light, Look, Mask, Mixer,
    OutputSharpen, Tint, WhiteShift,
};
use rayon::prelude::*;

/// A look baked for the finish: its light, its mixer, its global
/// color, the black and white conversion, its tint and its tables.
#[derive(Debug, Clone, PartialEq)]
pub struct Baked {
    pub light: Light,
    pub mixer: Mixer,
    pub color: Color,
    /// Global only: a local's is never read (`finish_pixel_with`),
    /// so it is [`BlackWhite::OFF`] on everything but the picture's
    /// own look.
    pub bw: BlackWhite,
    /// The tint toward one hue, last in the Oklab pass: a look's, so
    /// a mask carries one.
    pub tint: Tint,
    pub curves: CurveLut,
    /// Global only, as the black and white is: what the picture under
    /// the look is, which decides the baseline and the display curve.
    pub source: Source,
    /// Global only, as the source is: the display curve per channel,
    /// or AgX. Read only when the source is a scene.
    pub display_curve: DisplayCurve,
    /// Global only: the camera profile's own tone curve, which takes
    /// the display curve's place on a scene when there is one
    /// ([`crate::profile_tone`]). Set by a caller that has the profile
    /// ([`Baked::with_profile_tone`]); [`Baked::global`] leaves it out.
    pub profile_tone: Option<ProfileTone>,
    /// A local's own white balance, as the working-space matrix that
    /// takes the developed picture to it (`greycard_edit::white`),
    /// rows; `None` for none. Never the global's: the picture's white
    /// is in the develop. Made by [`Local::of`], which has the
    /// develop's white to make it from.
    pub white: Option<Matrix3>,
    /// A local's own Texture, Clarity, Dehaze, Structure, and Sharpen
    /// amounts, in the planes' order, each held to the slider's ends, and
    /// nothing while its section is off. Never the global's, whose
    /// Detail is in the develop. Put on at the finish from the
    /// develop's bands (`crate::detail`).
    pub detail: [f32; 5],
    /// A local's own share of the output sharpen's amount (its Detail's
    /// Output sharpen), held to the slider's ends, and nothing while its
    /// Detail is off. Never the global's, whose sharpen is
    /// [`Self::output_sharpen`]. Under zero it scales the picture's
    /// amount, over zero it adds to it, by the mask's weight
    /// ([`crate::output_sharpen::Plan`]).
    pub output_share: f32,
    /// A local's own Radius and Threshold for a positive share, held to
    /// the sliders' ends; none takes the picture's. Nothing while its
    /// Detail is off, and nothing to a negative share.
    pub output_radius: Option<f32>,
    pub output_threshold: Option<f32>,
    /// Global only, as the black and white is: the unsharp mask on the
    /// finished picture ([`crate::output_sharpen`]), between the look
    /// table and the output transform. Off on every local's.
    pub output_sharpen: OutputSharpen,
    /// Global only, as the output sharpen is: the vignette acts on the
    /// picture as shown, after the look table, rather than in the
    /// exposure (`greycard_edit::vignette::Place`). Its stops come in by
    /// the pixel either way ([`finish_pixel_with`]).
    pub vignette_shown: bool,
    /// The grain at the output ([`greycard_edit::grain::scale`]): on a
    /// local, its own Amount added to the picture's, held to the
    /// slider's ends, and nothing while its Grain is off; on the global
    /// look, the picture's acting Amount, 0 while its switch is off
    /// ([`greycard_edit::Grain::acting`]). The grain itself comes in by
    /// the pixel ([`finish_pixel_with`]).
    pub grain: f32,
}

/// What the finish is handed. A raw's develop is a scene, which the
/// finish brightens by its body's baseline and takes to a display
/// through the curve. A JPEG, PNG, TIFF, or JPEG XL is a picture
/// something has already rendered for a display (§50): it takes neither, so a
/// picture with nothing done to it comes out as it went in, and the
/// Light sliders act on it as they do on a scene, clipped at white
/// where the curve would have rolled off.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    /// A raw's develop, and its body's baseline.
    Scene(Baseline),
    Display,
    /// A film's print (the engine's film stage, `greycard-film`): a
    /// picture rendered for a display as [`Source::Display`] is, but
    /// with the Exposure spent already, on the negative, so the finish
    /// puts none on it again ([`Source::baseline`] cancels it). The
    /// film takes the display curve's place: no curve, no AgX, no
    /// profile tone curve, and no look table. Where the tone shape reads
    /// the scene's stops, [`FilmPrint`] has what the film did with them.
    Film(FilmPrint),
}

/// What a film made of the scene, as the tone shape reads it: the stops
/// it was exposed at, which the finish no longer puts on, and where its
/// print lays a neutral grey. The guide plane is the scene's, so the
/// region shifts sit where they do with no film; what reads the print's
/// own luminance is placed by where the print has that tone. In whole
/// thousandths of a stop, so that a source compares as one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FilmPrint {
    /// The baseline and the Exposure the film took.
    stops: i16,
    /// Where the print has a grey [`FilmPrint::GREYS`] stops over mid
    /// grey at the film's exposure, in stops over mid grey.
    greys: [i16; FilmPrint::GREYS.len()],
    /// The print is of one color: black and white film, or paper.
    one_color: bool,
}

impl Default for FilmPrint {
    /// A film that took no exposure and printed every grey as it was.
    fn default() -> Self {
        FilmPrint::of(0.0, FilmPrint::GREYS)
    }
}

impl FilmPrint {
    /// The greys the print is read at, half a stop apart: from the reach
    /// of [`WHITES_PIVOT`] at the least contrast the slider gives to
    /// well over scene white, where Auto aims Highlights and Whites.
    pub const GREYS: [f32; 23] = [
        -5.0, -4.5, -4.0, -3.5, -3.0, -2.5, -2.0, -1.5, -1.0, -0.5, 0.0, 0.5, 1.0, 1.5, 2.0, 2.5,
        3.0, 3.5, 4.0, 4.5, 5.0, 5.5, 6.0,
    ];

    /// A film exposed at `stops`, whose print has each of
    /// [`FilmPrint::GREYS`] at `greys`.
    pub fn of(stops: f32, greys: [f32; FilmPrint::GREYS.len()]) -> Self {
        let whole = |v: f32| (v * 1000.0).round() as i16;
        FilmPrint {
            stops: whole(stops),
            greys: greys.map(whole),
            one_color: false,
        }
    }

    /// This print, of one color or not.
    pub fn in_one_color(self, one_color: bool) -> Self {
        FilmPrint { one_color, ..self }
    }

    /// Whether this is `other` to within `stops` everywhere.
    #[cfg(any(test, feature = "testing"))]
    pub fn near(&self, other: &FilmPrint, stops: f32) -> bool {
        let apart = |a: i16, b: i16| f32::from(a.abs_diff(b)) / 1000.0;
        apart(self.stops, other.stops) <= stops
            && (self.greys.iter().zip(&other.greys)).all(|(a, b)| apart(*a, *b) <= stops)
    }

    /// The stops the film was exposed at.
    fn stops(self) -> f32 {
        f32::from(self.stops) / 1000.0
    }

    /// Where the print has a grey `stops` over mid grey, held to the
    /// ends of [`FilmPrint::GREYS`].
    fn at(self, stops: f32) -> f32 {
        let last = self.greys.len() - 1;
        let x = ((stops - Self::GREYS[0]) * 2.0).clamp(0.0, last as f32);
        let i = (x as usize).min(last - 1);
        let [a, b] = [self.greys[i], self.greys[i + 1]].map(|v| f32::from(v) / 1000.0);
        a + (b - a) * (x - i as f32)
    }
}

/// What a scene was printed on, as far as it tells one print of a scene
/// from another at the same Exposure: the ids of the film and of its
/// paper (none for a slide, scanned), the filter in front of the lens,
/// and the print's exposure in stops.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct PrintedOn {
    pub negative: String,
    pub paper: Option<String>,
    pub filter: greycard_edit::LensFilter,
    pub print_stops: f32,
}

/// The scene a film printed, as Auto reads it ([`Guide::before_film`]):
/// the print is no measure of the picture the Exposure acts on.
#[derive(Debug, Clone, PartialEq)]
pub struct BeforeFilm {
    /// A grid of its pixels, before any exposure, row after row, in the
    /// working space at the white it was developed at.
    grid: Vec<[f32; 3]>,
    /// How many points a row of the grid has.
    across: usize,
    /// Of the grid.
    histogram: greycard_edit::auto::Histogram,
    /// What it was: a raw's scene, or a picture already rendered.
    source: Source,
    /// What it was printed on.
    stock: PrintedOn,
}

impl BeforeFilm {
    /// About how many pixels across the grid is: the viewport's, which
    /// Auto reads a picture with no film by.
    const ACROSS: usize = 512;

    pub fn of(image: &WorkingImage, source: Source, stock: PrintedOn) -> Self {
        let step = (image.width / Self::ACROSS).max(1);
        let on = |n: usize| (step / 2..n).step_by(step);
        let pixels: Vec<[f32; 3]> = on(image.height)
            .flat_map(|y| on(image.width).map(move |x| image.pixel(x, y)))
            .collect();
        BeforeFilm {
            histogram: greycard_edit::auto::Histogram::of_pixels(&pixels),
            grid: pixels,
            across: on(image.width).count(),
            source,
            stock,
        }
    }

    /// The grid and how many points a row of it has, as the viewport
    /// gives a picture with no film: what Auto white balance reads.
    pub fn grid(&self) -> (&[[f32; 3]], usize) {
        (&self.grid, self.across)
    }

    /// What the scene was printed on.
    pub fn stock(&self) -> &PrintedOn {
        &self.stock
    }

    /// The same scene printed on `stock`.
    pub fn printed_on(self, stock: PrintedOn) -> Self {
        BeforeFilm { stock, ..self }
    }

    /// The light Auto sets under `edit` over `print`, the film's of this
    /// scene: none for a picture that was no raw's.
    pub fn auto_light(
        &self,
        print: FilmPrint,
        edit: &Edit,
    ) -> Option<greycard_edit::auto::LightChanges> {
        let source = self.source.lifted(edit);
        source.is_scene().then(|| {
            greycard_edit::auto::auto_light_printed(
                &self.histogram,
                source.baseline(&edit.light),
                source.headroom(),
                &|stops| print.at(stops),
            )
        })
    }
}

impl Default for Source {
    fn default() -> Self {
        Source::SCENE
    }
}

/// A body's baseline ([`greycard_edit::baseline`]) in hundredths of a
/// stop, so that a source compares as a whole number does, and a
/// merge's headroom ([`greycard_edit::baseline::headroom`]) beside it:
/// an exposure the slider's zero stands for, which the display white
/// does not follow; and a DNG's own `BaselineExposure`, which only a
/// camera profile's tone curve reads (`profile_tone`); and the lift the
/// edit drawn gives its frame (`Edit::lift`), which the display white
/// follows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Baseline {
    body: i16,
    headroom: i16,
    /// The edit's lift, in hundredths of a stop: 0 but in a source made
    /// for one edit ([`Source::lifted`]), never in a frame's own.
    lift: i16,
    /// The file's `BaselineExposure`, in hundredths of a stop: a DNG's
    /// own tag, not one of ours (a merge, a linear DNG of a develop),
    /// whose tag is our headroom and not the maker's word.
    dng: Option<i16>,
}

impl Baseline {
    /// A body not in the table's: [`BASELINE_EXPOSURE`].
    pub const DEFAULT: Baseline = Baseline {
        body: 80,
        headroom: 0,
        lift: 0,
        dng: None,
    };

    pub fn of_stops(stops: f32) -> Baseline {
        Baseline {
            body: hundredths(stops),
            headroom: 0,
            lift: 0,
            dng: None,
        }
    }

    /// The baseline of a raw from this make and model.
    pub fn of_body(make: &str, model: &str) -> Baseline {
        Baseline::of_stops(greycard_edit::baseline::for_make_model(make, model))
    }

    /// The baseline of a decoded raw: its body's
    /// ([`greycard_edit::baseline::for_make_model`]), whatever its DNG
    /// carries, and a merge's headroom. A DNG's own `BaselineExposure`
    /// ([`greycard_edit::baseline::of_tag`]) reaches the picture
    /// through the lift a new edit of the frame carries
    /// ([`greycard_edit::baseline::file_lift`], [`Source::lifted`]),
    /// so an edit made before it keeps the body's zero.
    pub fn of_frame(frame: &greycard_core::RawFrame) -> Baseline {
        Baseline {
            body: hundredths(greycard_edit::baseline::for_make_model(
                &frame.make,
                &frame.model,
            )),
            headroom: hundredths(greycard_edit::baseline::headroom(frame)),
            lift: 0,
            dng: greycard_edit::baseline::makers(frame).map(hundredths),
        }
    }

    /// This baseline with a DNG's own `BaselineExposure`, in stops.
    pub fn with_dng(self, stops: Option<f32>) -> Baseline {
        Baseline {
            dng: stops
                .filter(|s| s.is_finite())
                .map(|s| hundredths(s.clamp(-10.0, 10.0))),
            ..self
        }
    }

    /// The file's own `BaselineExposure`, in stops, when it is a DNG
    /// that carries one.
    pub fn dng(self) -> Option<f32> {
        self.dng.map(|h| f32::from(h) / 100.0)
    }

    /// This baseline with a merge's `headroom` stops beside it.
    pub fn with_headroom(self, headroom: f32) -> Baseline {
        Baseline {
            headroom: hundredths(headroom),
            ..self
        }
    }

    /// The body's stops.
    pub fn stops(self) -> f32 {
        f32::from(self.body) / 100.0
    }

    /// A merge's headroom, in stops; nothing for any other file.
    /// [`greycard_edit::baseline::shown`] of the file's own.
    pub fn headroom(self) -> f32 {
        f32::from(self.headroom) / 100.0
    }

    /// The edit's lift, in stops ([`Source::lifted`]).
    pub fn lift(self) -> f32 {
        f32::from(self.lift) / 100.0
    }
}

fn hundredths(stops: f32) -> i16 {
    (stops * 100.0).round() as i16
}

impl Source {
    /// A raw's develop from a body with the default baseline.
    pub const SCENE: Source = Source::Scene(Baseline::DEFAULT);

    /// A raw's develop from this make and model.
    pub fn raw(make: &str, model: &str) -> Source {
        Source::Scene(Baseline::of_body(make, model))
    }

    /// A decoded raw's develop: [`Source::raw`] with a merge's headroom
    /// and a DNG's own `BaselineExposure` beside it ([`Baseline::of_frame`]).
    pub fn of_frame(frame: &greycard_core::RawFrame) -> Source {
        Source::Scene(Baseline::of_frame(frame))
    }

    /// This source as `edit` draws it: a raw's with the lift the edit
    /// gives its frame ([`greycard_edit::Edit::lift`]) on its zero,
    /// which the display white follows; a picture's as it is. Every
    /// place an edit meets its frame's source goes through here, so
    /// the viewport, the export, the scopes, and Auto read one zero.
    pub fn lifted(self, edit: &Edit) -> Source {
        match self {
            Source::Scene(b) => Source::Scene(Baseline {
                lift: hundredths(edit.lift_stops()),
                ..b
            }),
            Source::Display => Source::Display,
            Source::Film(print) => Source::Film(print),
        }
    }

    /// Stops the exposure slider's zero stands for under `light` (the
    /// picture's): the zero an older edit was made against where it
    /// keeps one, else the body's, and a merge's headroom on top;
    /// nothing for a picture; for a film's print the Exposure's
    /// negative, which the film spent on the negative, so the two sum to
    /// no gain.
    pub fn baseline(self, light: &Light) -> f32 {
        match self {
            Source::Scene(b) => self.white_baseline(light) + b.headroom(),
            Source::Display => 0.0,
            Source::Film(_) => -light.exposure,
        }
    }

    /// The stops over the exposure the finish puts on that the guide
    /// plane's regions are read at: what a film's exposure took of the
    /// scene, whose plane it is; nothing for any other.
    pub fn region_stops(self) -> f32 {
        match self {
            Source::Film(print) => print.stops(),
            Source::Scene(_) | Source::Display => 0.0,
        }
    }

    /// Where the white point pivots on a pixel's luminance, for a
    /// frame's `span` under the picture's `contrast`: [`whites_pivot`],
    /// and over a film's print where the print has the scene's tone
    /// there, held under [`PRINT_PIVOT_TOP`].
    pub fn whites_pivot(self, span: [f32; 2], contrast: f32) -> f32 {
        let pivot = whites_pivot(span);
        match self {
            Source::Film(print) => {
                let contrast = contrast.max(MIN_CONTRAST);
                (contrast * print.at(pivot / contrast)).min(PRINT_PIVOT_TOP)
            }
            Source::Scene(_) | Source::Display => pivot,
        }
    }

    /// Whether this is a film's print ([`Source::Film`]).
    pub fn is_film(self) -> bool {
        matches!(self, Source::Film(_))
    }

    /// The baseline the display white follows: [`Source::baseline`]
    /// without a merge's headroom, so a merge renders as its reference
    /// frame did.
    fn white_baseline(self, light: &Light) -> f32 {
        match self {
            Source::Scene(b) => light.baseline.unwrap_or(b.stops()) + b.lift(),
            Source::Display | Source::Film(_) => 0.0,
        }
    }

    pub fn is_scene(self) -> bool {
        matches!(self, Source::Scene(_))
    }

    /// The stops a camera profile's tone curve reads the picture at
    /// over the exposure the finish has put on it, before the profile's
    /// own offset: Adobe's `BaselineExposure` less ours
    /// ([`Source::white_baseline`]), as `greycard_edit::baseline::adobe_lift`
    /// has it for the profile's look table too. Nothing for a picture.
    pub fn adobe_lift(self, light: &Light) -> f32 {
        match self {
            Source::Scene(b) => {
                greycard_edit::baseline::adobe_lift(self.white_baseline(light), b.dng())
            }
            Source::Display | Source::Film(_) => 0.0,
        }
    }

    /// A merge's headroom, in stops: what the frame keeps over the
    /// display white ([`Baseline::headroom`]); nothing for any other.
    pub fn headroom(self) -> f32 {
        match self {
            Source::Scene(b) => b.headroom(),
            Source::Display | Source::Film(_) => 0.0,
        }
    }

    /// What Auto reads of a frame's kept range
    /// ([`greycard_edit::auto::Headroom`]): a merge's headroom and the
    /// frame's range as the render places the pull by it
    /// ([`Guide::frame_range`]); nothing for a frame with no headroom.
    pub fn auto_headroom(self, guide: &Guide) -> Option<greycard_edit::auto::Headroom> {
        let stops = self.headroom();
        (stops > 0.0).then(|| greycard_edit::auto::Headroom {
            stops,
            range: guide.frame_range(),
        })
    }

    /// The display curve, per channel or AgX as `how` says,
    /// or a clip at white for a picture that has been through one
    /// already, at the default baseline's white.
    #[cfg(test)]
    pub(crate) fn curve(self, c: [f32; 3], how: DisplayCurve) -> [f32; 3] {
        self.curve_at(c, how, &White::default_white())
    }

    /// The display curve, per channel or AgX as `how` says,
    /// reaching white at `white`, the frame's; a clip at white for a
    /// picture. Per channel, the floor first ([`crate::gamut::floor`]).
    #[inline]
    pub(crate) fn curve_at(self, c: [f32; 3], how: DisplayCurve, white: &White) -> [f32; 3] {
        match (self, how) {
            (Source::Display | Source::Film(_), _) => c.map(|x| x.clamp(0.0, 1.0)),
            (Source::Scene(_), DisplayCurve::Channels) => {
                let c = crate::gamut::floor(c, white.white);
                c.map(|x| tone_at(x, white.stops, white.white, white.gain))
            }
            (Source::Scene(_), DisplayCurve::Agx) => white.agx.apply(c),
        }
    }
}

impl Baked {
    /// A look on its own: a local adjustment's, or the global one
    /// where the black and white does not apply.
    pub fn of(look: &Look) -> Self {
        Self {
            light: look.light.effective(),
            mixer: look.mixer,
            color: look.color,
            bw: BlackWhite::OFF,
            tint: look.tint,
            curves: look.curves.bake_with(&look.grading),
            source: Source::SCENE,
            display_curve: DisplayCurve::Channels,
            profile_tone: None,
            white: None,
            detail: if look.detail.enabled {
                [
                    look.detail.texture,
                    look.detail.clarity,
                    look.detail.dehaze,
                    look.detail.structure,
                    look.detail.sharpen,
                ]
                .map(|v| v.clamp(-1.0, 1.0))
            } else {
                [0.0; 5]
            },
            output_share: if look.detail.enabled {
                look.detail.output_sharpen.clamp(SHARE_MIN, SHARE_MAX)
            } else {
                0.0
            },
            output_radius: look
                .detail
                .output_sharpen_radius
                .filter(|_| look.detail.enabled)
                .map(|r| r.clamp(RADIUS_MIN, RADIUS_MAX)),
            output_threshold: look
                .detail
                .output_sharpen_threshold
                .filter(|_| look.detail.enabled)
                .map(|t| t.clamp(0.0, THRESHOLD_MAX)),
            output_sharpen: OutputSharpen::default(),
            vignette_shown: false,
            grain: look.grain.acting(),
        }
    }

    /// The picture's global look, the black and white with it: that
    /// section is the edit's, not a look's, since a mask carries a
    /// look and a picture is mono or it is not. The mixer comes
    /// through `Edit::acting_mixer`, which is nothing while the
    /// conversion is on.
    pub fn global(edit: &Edit, source: Source) -> Self {
        Self {
            bw: edit.bw,
            mixer: edit.acting_mixer(),
            source: source.lifted(edit),
            display_curve: edit.display_curve,
            output_sharpen: edit.output_sharpen,
            vignette_shown: edit.vignette.on_display(),
            grain: picture_grain(edit, source).acting(),
            ..Self::of(&edit.look())
        }
    }

    /// This look with the profile's tone curve in the display curve's
    /// place, or not: [`ProfileTone::of`] the edit, by a caller with the
    /// profile's loader.
    /// It is placed at this look's source and light
    /// ([`ProfileTone::placed`]).
    pub fn with_profile_tone(self, profile_tone: Option<ProfileTone>) -> Self {
        Self {
            profile_tone: profile_tone.map(|p| p.placed(self.source, &self.light)),
            ..self
        }
    }

    /// The profile's curve, when it renders this look: a scene's only.
    #[inline]
    pub fn profile_curve(&self) -> Option<&ProfileTone> {
        self.profile_tone
            .as_ref()
            .filter(|_| self.source.is_scene())
    }

    /// Whether the output is AgX's rail rather than the gamut op: a
    /// scene under AgX with no camera profile's curve in its place. The
    /// look table then clips at its entry, as before the op
    /// (`finish_pixel_display`), and the rail takes only what is under
    /// zero (`agx::output_rail`).
    pub fn agx_railed(&self) -> bool {
        self.source.is_scene()
            && self.display_curve == DisplayCurve::Agx
            && self.profile_curve().is_none()
    }
}

/// A brush's raster, shared: the same one when it is the same
/// allocation at the same version, which is all a copy needs to know.
#[derive(Debug, Clone)]
pub struct RasterRef(pub Arc<Raster>);

impl PartialEq for RasterRef {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0) && self.0.version == other.0.version
    }
}

/// The frame's depth map, shared: the same one when it is the same
/// allocation at the same version, as [`RasterRef`].
#[derive(Debug, Clone)]
pub struct DepthRef(pub Arc<Raster16>);

impl PartialEq for DepthRef {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0) && self.0.version == other.0.version
    }
}

/// The learned masks a picture is finished with: their rasters by
/// adjustment id and component, and the frame's depth map, which every
/// Depth shape reads. Reads as its rasters' map.
#[derive(Debug, Clone, Default)]
pub struct Learned {
    pub rasters: std::collections::HashMap<(u64, usize), Arc<Raster>>,
    pub depth: Option<Arc<Raster16>>,
}

impl Learned {
    pub fn new() -> Self {
        Self::default()
    }
}

impl std::ops::Deref for Learned {
    type Target = std::collections::HashMap<(u64, usize), Arc<Raster>>;
    fn deref(&self) -> &Self::Target {
        &self.rasters
    }
}

impl std::ops::DerefMut for Learned {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.rasters
    }
}

impl From<std::collections::HashMap<(u64, usize), Arc<Raster>>> for Learned {
    fn from(rasters: std::collections::HashMap<(u64, usize), Arc<Raster>>) -> Self {
        Self {
            rasters,
            depth: None,
        }
    }
}

/// A local adjustment baked: its look, and where it acts.
#[derive(Debug, Clone, PartialEq)]
pub struct Local {
    pub baked: Baked,
    pub mask: Mask,
    /// The picture's height over its width, which a linear gradient's
    /// curvature is measured by.
    pub aspect: f32,
    pub enabled: bool,
    /// Its Opacity (`Adjustment::strength`): the weight the finish
    /// blends its look in by is the mask's value scaled by this, after
    /// the invert, the feather, and Refine edge. The mask's own value
    /// ([`Local::weight_sampled`]), which the overlay shows, is not.
    pub opacity: f32,
    /// The mask's brushes, one entry per component, painted.
    pub rasters: Vec<Option<RasterRef>>,
    /// The mask refined, read in place of its shapes: made when its
    /// Refine edge is on and the picture it is made against is there
    /// ([`crate::refine::refined`]).
    pub refined: Option<RasterRef>,
    /// The frame's depth map, which its Depth shapes read: set for a
    /// mask with one ([`Local::with_depth`]), none until the map is
    /// made, when they are nothing.
    pub depth: Option<DepthRef>,
}

impl Local {
    /// An adjustment baked, with its components' `rasters`: the one
    /// way the viewport (`panel::mask::bake_locals`) and the export
    /// (`export::render`) both make one, so the two cannot drift. An
    /// adjustment whose mask has nothing live in it is off.
    ///
    /// `white` is the develop's white balance and the profile it was
    /// resolved through, which the adjustment's own white balance is
    /// made a matrix from; without it (a picture that is not a raw,
    /// whose white no slider moves) the adjustment has none. `aspect`
    /// is the picture's, height over width.
    pub fn of(
        a: &greycard_edit::Adjustment,
        aspect: f32,
        rasters: Vec<Option<RasterRef>>,
        white: Option<&WhiteShift>,
    ) -> Self {
        Self {
            baked: Baked {
                white: white.and_then(|w| w.local(&a.look.white_balance)),
                ..Baked::of(&a.look)
            },
            mask: a.mask.clone(),
            aspect,
            enabled: a.enabled && !a.mask.is_empty(),
            opacity: a.strength(),
            rasters,
            refined: None,
            depth: None,
        }
    }

    /// This local with the frame's depth map, `depth`, when its mask
    /// has a Depth shape switched on; without one it holds none.
    pub fn with_depth(mut self, depth: Option<&Arc<Raster16>>) -> Self {
        self.depth = depth
            .filter(|_| self.mask.reads_depth())
            .map(|d| DepthRef(d.clone()));
        self
    }

    /// Its mask held back ([`greycard_edit::Mask::hold_back`]) for each
    /// live shape a model makes that is not here: no raster, or for a
    /// Depth shape no map. `coming` says which of them a model is at
    /// work on: such a one reads as nothing for its seconds, as it
    /// always has. None is in an export, which is written as it is.
    /// After the depth map is given and before the mask is refined.
    pub fn hold_back(&mut self, coming: impl Fn(usize, &greycard_edit::mask::Shape) -> bool) {
        let (rasters, depth) = (&self.rasters, self.depth.is_some());
        self.mask.hold_back(|i, shape| {
            let here = if shape.is_depth() {
                depth
            } else {
                !shape.is_prompted() || rasters.get(i).is_some_and(Option::is_some)
            };
            !here && !coming(i, shape)
        });
    }

    /// Its mask refined against `picture`, the picture `aspect` (height
    /// over width) tall, at the global `exposure` and shown `stops`
    /// over the picture as developed (the baseline and the exposure),
    /// when its Refine edge is on: the one way the viewport and the
    /// export both make it.
    pub fn refine(
        &mut self,
        picture: &crate::refine::MaskPicture,
        aspect: f32,
        exposure: f32,
        stops: f32,
    ) {
        self.refined = crate::refine::refined(
            &self.mask,
            &self.rasters,
            self.depth.as_ref().map(|d| &*d.0),
            picture,
            aspect,
            exposure,
            stops,
        );
    }
    /// The mask's value at (u, v), its brushes from their rasters.
    #[cfg(test)]
    pub fn weight(&self, u: f32, v: f32) -> f32 {
        self.weight_sampled(u, v, None)
    }

    /// The mask's value at (u, v), its brushes from their rasters and
    /// its range shapes from the picture's `sample` there ([`sample`]).
    /// A refined mask is its raster there.
    pub fn weight_sampled(&self, u: f32, v: f32, sample: Option<Sample>) -> f32 {
        if let Some(r) = &self.refined {
            return r.0.at(u, v);
        }
        let raster = |i: usize| self.rasters.get(i).and_then(|r| r.as_ref());
        let depth = self.depth.as_ref().map(|d| d.0.at(u, v));
        self.mask.at_cut(
            (u, v),
            self.aspect,
            sample,
            depth,
            |i, u, v| raster(i).map_or(0.0, |r| r.0.at(u, v)),
            |i, u, v| raster(i).map_or(0.0, |r| r.0.cut_at(u, v)),
        )
    }

    /// Whether this local's mask reads the picture, switched on.
    pub fn reads_picture(&self) -> bool {
        self.enabled && self.refined.is_none() && self.mask.reads_picture()
    }

    /// Whether it reads the picture's color, switched on.
    pub fn reads_color(&self) -> bool {
        self.enabled && self.refined.is_none() && self.mask.reads_color()
    }
}

/// The picture at a pixel as the range masks read it
/// ([`greycard_edit::mask::Sample`]): `px`, a pixel of the picture the
/// finish is handed, at `exposure` stops, to Oklab; its lightness its
/// own, not clipped, its a and b `ab`, the mean about it
/// ([`local_ab`]), brought to that exposure, when given, else its own.
///
/// What that pixel has been through: the develop up to the Detail
/// section — the white balance, the camera profile, the denoise, the
/// lens corrections, the retouch — and the geometry, and in a
/// resized export the resize, but not the output sharpen after it
/// (`export::render` hands the finish the picture from before it).
/// With the Detail section on, not that section (texture, clarity,
/// structure, dehaze) nor the capture sharpen after it: the picture
/// they ran on goes beside the planes (`DetailPlanes::sample`). With it
/// off, the capture sharpen is in. None of the look: not the tone
/// controls, the curves, the mixer, the color, the tint, a look table,
/// the vignette or any local. So a range mask never moves under its
/// own adjustment, another's, or the Detail section.
///
/// `exposure` is the global exposure alone, not the baseline a raw is
/// shown brighter by (`Source::baseline`), so a lightness of 1 is the
/// sensor's white at an exposure of nothing and the highlights above
/// the display's white stay apart on the scale.
pub fn sample(px: [f32; 3], ab: Option<[f32; 2]>, exposure: f32) -> Sample {
    let gain = 2f32.powf(exposure);
    let lab = oklab(px.map(|v| v * gain));
    let [a, b] = ab.map_or([lab[1], lab[2]], |ab| ab.map(|v| v * gain.cbrt()));
    Sample {
        lightness: lab[0],
        a,
        b,
    }
}

/// A mask's rasters, one entry per component: its brushes painted
/// from nothing for a picture `aspect` (height over width) tall, its
/// learned shapes from `learned` by component index. A component
/// switched off is nothing, and its brush is not painted at all.
pub fn rasterize(
    mask: &Mask,
    aspect: f32,
    learned: impl Fn(usize) -> Option<Arc<Raster>>,
) -> Vec<Option<RasterRef>> {
    mask.components
        .iter()
        .enumerate()
        .map(|(i, c)| match &c.shape {
            _ if !c.enabled => None,
            greycard_edit::mask::Shape::Brush { strokes } => {
                Some(RasterRef(Arc::new(Raster::of(strokes, aspect))))
            }
            s if s.is_learned() => learned(i).map(RasterRef),
            _ => None,
        })
        .collect()
}

/// How many local adjustments a picture may carry: the shader's
/// loop bound, and the size of a per-pixel array there. Nothing is
/// paid for the ones not used.
pub const MAX_LOCALS: usize = greycard_edit::MAX_MASKS;

const MID_GREY: f32 = 0.18;

/// Stops a raw is brightened by before its own exposure: the exposure
/// slider at zero is this, so a raw with nothing done to it lands
/// where the camera's JPEG and Lightroom put it rather than 0.8 stops
/// under both (notes §141). This is the default; a body measured apart
/// from the rest has its own ([`greycard_edit::baseline`]), which its
/// develop's [`Source`] carries. Added where the exposure turns into a
/// gain, here, in [`pick`] and in the viewport's uniform, so it acts
/// exactly as the slider does, the guide plane included. Never to a
/// picture that is not a raw, which is the camera's JPEG or the like
/// already ([`Source::baseline`]). The display curve's white is placed
/// from this one, not from a body's.
pub const BASELINE_EXPOSURE: f32 = greycard_edit::baseline::DEFAULT;

/// Luminance weights of the working space, Rec.2020.
const LUMA: [f32; 3] = [0.2627, 0.6780, 0.0593];

/// About how long the guide plane's long edge is, in its own texels.
/// The plane is a smoothed log luminance, so it carries nothing at the
/// picture's own scale; holding its size fixed makes the radius and
/// the regularizer below mean the same thing on a 24 MP frame as on a
/// 45 MP one, and keeps it small enough to hand the GPU whole.
const GUIDE_EDGE: usize = 1024;
/// The guided filter's window, in guide texels: a fortieth of the long
/// edge each way, so the region a pixel is read as part of is about a
/// twentieth of the frame across.
const GUIDE_RADIUS: usize = 25;
/// Its regularizer, in stops squared: the knee between what is
/// texture and what is a region. A window whose log luminance varies
/// by about its square root, 1.2 stops, keeps half its shape in the
/// guide, less below and more above, so the plane is a map of the
/// scene's regions rather than a picture of it.
///
/// It was 2 under the plain guided filter, which left a window half
/// over a five-stop edge a quarter of the other side: a sky read
/// darker for the ridge under it, a wide faint halo. Under the steeper
/// knee ([`greycard_core::guided::smooth`]) the same window keeps a
/// twentieth, and 1.4 leaves the texture of rock and water the contrast
/// that did, within 4%.
const GUIDE_EPS: f32 = 1.4;
/// The variance, in stops squared, a window's line may leave and still
/// count as much as one that fits: a third of a stop's spread, over the
/// noise and under a region boundary.
const GUIDE_WINDOW_FIT: f32 = 0.1;
/// The variance, in stops squared, under which the cells about a pixel
/// are one level and [`Guide::at`] reads their mean: the regularizer
/// of its line, where nothing about it is fine structure.
const GUIDE_FIT_EPS: f32 = 0.1;
/// What fine structure adds to that regularizer, in its own variances,
/// and the knee under which it adds less, in stops squared
/// ([`GuideCells::hold`]): `8 v² / (v + 6)`. Twigs against a bright sky
/// vary by 5 or 6 and the line lets go of them; about a ridge it comes
/// to a few tenths, and the line stays.
const GUIDE_STRUCTURE: f32 = 8.0;
const GUIDE_STRUCTURE_KNEE: f32 = 6.0;
/// The reach of a neighborhood, in cells each way: about 30 pixels
/// across at 24 MP, several twigs and gaps.
const GUIDE_STRUCTURE_RADIUS: usize = 2;
/// How far, in cells each way, an even neighborhood is looked for:
/// twice the reach, so beside a ridge the plain sky and the plain rock
/// are both in it.
const GUIDE_EVEN_RADIUS: usize = 4;
/// The floor of the guide's log luminance, in stops under mid grey:
/// below this is under any sensor's noise, and without it a pixel at
/// zero would drag a whole window down.
const GUIDE_FLOOR: f32 = -12.0;

/// Where the tone equalizer reads a pixel's place in the scene: the
/// log luminance over mid grey of the developed picture, in stops,
/// smoothed by the guided filter so that texture is gone and a region
/// boundary is not, at a reduced scale ([`GUIDE_EDGE`]).
///
/// Of the picture before any exposure, as [`local_ab`] is: the finish
/// adds the exposure at the pixel and takes the contrast's power,
/// which in stops is a shift and a scale.
#[derive(Debug, Clone, PartialEq)]
pub struct Guide {
    pub width: usize,
    pub height: usize,
    /// Source pixels to a guide texel each way.
    pub scale: usize,
    pub data: Vec<f32>,
    /// The cells ([`GuideCells`]) of the picture the finish takes, which
    /// [`Guide::at`] places a pixel's own luminance among: the plane's
    /// own before its filter, or a film's print's ([`Guide::over`]).
    pub cells: Vec<f32>,
    /// The regularizer of [`Guide::at`]'s line about each cell
    /// ([`GuideCells::hold`]), of the same picture as the cells.
    pub hold: Vec<f32>,
    /// The frame's own range as the plane reads it, in the same stops:
    /// its median region and its top, the 99th percentile of the
    /// plane ([`FRAME_TOP`]). Where the highlights ramp sits is placed
    /// by these ([`FrameRange`]).
    pub range: [f32; 2],
    /// The picture before its sharpen on the masks' grid, which a
    /// refined mask is made against ([`crate::refine`]): made only
    /// for an edit that refines a mask, and set beside the plane by
    /// whoever made it ([`Guide::with_picture`]).
    pub picture: Option<Arc<crate::refine::MaskPicture>>,
    /// The scene a film printed, under the print of it alone
    /// ([`Guide::over`]).
    pub before_film: Option<Arc<BeforeFilm>>,
}

impl Guide {
    /// A plane that has not been made yet: nothing at all. The worker
    /// holds one on a base until `guide_plane` has run, and the two
    /// places that take a plane — `export::render` and
    /// `Renderer::set_guide` — both drop an empty one and fall back to
    /// the pixel's own luminance, which is the honest answer for a
    /// plane that does not exist. [`Guide::at`] would say mid grey
    /// everywhere, which is not, so nothing is meant to call it here.
    pub const NONE: Self = Self {
        width: 0,
        height: 0,
        scale: 1,
        data: Vec::new(),
        cells: Vec::new(),
        hold: Vec::new(),
        range: [0.0, 0.0],
        picture: None,
        before_film: None,
    };

    /// This plane with the scene a film printed beside it.
    pub fn with_before_film(self, before: BeforeFilm) -> Self {
        Self {
            before_film: Some(Arc::new(before)),
            ..self
        }
    }

    /// This plane with `picture` beside it.
    pub fn with_picture(&self, picture: Option<Arc<crate::refine::MaskPicture>>) -> Self {
        Self {
            picture,
            ..self.clone()
        }
    }

    /// The frame's range as the render places the highlights by it:
    /// this plane's, or [`FRAME_TYPICAL`] for a plane not made yet,
    /// which the render drops.
    pub fn frame_range(&self) -> [f32; 2] {
        if self.data.is_empty() {
            FRAME_TYPICAL
        } else {
            self.range
        }
    }

    /// The range of the texels whose centers `within` admits, given in
    /// fractions of a `w` by `h` picture; the whole plane's when it
    /// admits none. For a converted negative, whose frame is not all
    /// picture.
    pub fn range_within(&self, w: usize, h: usize, within: impl Fn(f32, f32) -> bool) -> [f32; 2] {
        let center = |i: usize, n: usize| (i as f32 + 0.5) * self.scale as f32 / n as f32;
        let held: Vec<f32> = (0..self.data.len())
            .filter(|i| within(center(i % self.width, w), center(i / self.width, h)))
            .map(|i| self.data[i])
            .collect();
        if held.is_empty() {
            self.range
        } else {
            plane_range(&held)
        }
    }

    /// The guide at a continuous source position, for a pixel whose own
    /// log luminance over mid grey is `own` ([`guide_luminance`]).
    ///
    /// A cell is several pixels across, and one a ridge cuts holds rock
    /// and sky: read between cells alone, the sky's last few pixels
    /// take a gain part way to the rock's and glow. So the plane is
    /// read as He and Sun's fast guided filter (2015) reads its own
    /// reduced one, by a line: over the three by three cells about the
    /// pixel, weighted by a quadratic B-spline, the least-squares line
    /// from the cells' own values to the plane's, read at the pixel's.
    /// Its slope is held to 0..1, so the region read never moves
    /// faster than the pixel does and the shifts cannot turn an edge
    /// back; where the cells are one level it is their mean.
    ///
    /// Twigs against a sky are an edge too, at every pixel, and a gain
    /// each would bring twig and gap together and leave the thicket
    /// flat. There the line's regularizer rises ([`GuideCells::hold`]),
    /// the slope falls, and the two are read as the one region they are.
    ///
    /// The shader's `guide_at` is the same arithmetic.
    pub fn at(&self, x: f32, y: f32, own: f32) -> f32 {
        if self.data.is_empty() {
            return 0.0;
        }
        let s = self.scale as f32;
        let (gx, gy) = (x / s, y / s);
        let (x0, y0) = (gx.floor(), gy.floor());
        // From the middle cell's center, -0.5 to 0.5.
        let spline = |t: f32| {
            [
                0.5 * (0.5 - t) * (0.5 - t),
                0.75 - t * t,
                0.5 * (0.5 + t) * (0.5 + t),
            ]
        };
        let (wx, wy) = (spline(gx - x0 - 0.5), spline(gy - y0 - 0.5));
        let cell = |i: isize, j: isize| {
            let cx = (x0 as isize + i).clamp(0, self.width as isize - 1) as usize;
            let cy = (y0 as isize + j).clamp(0, self.height as isize - 1) as usize;
            cy * self.width + cx
        };
        // About the middle cell's value, so the squares stay small.
        let about = self.cells[cell(0, 0)];
        let (mut g, mut c, mut cc, mut cg) = (0.0f32, 0.0f32, 0.0f32, 0.0f32);
        let mut hold = 0.0f32;
        for (j, wy) in wy.iter().enumerate() {
            for (i, wx) in wx.iter().enumerate() {
                let k = cell(i as isize - 1, j as isize - 1);
                let w = wx * wy;
                let (vg, vc) = (self.data[k] - about, self.cells[k] - about);
                g += w * vg;
                c += w * vc;
                cc += w * vc * vc;
                cg += w * vc * vg;
                hold += w * self.hold[k];
            }
        }
        let slope = ((cg - c * g) / ((cc - c * c).max(0.0) + hold)).clamp(0.0, 1.0);
        about + g + slope * (own - about - c)
    }

    /// This plane under a later picture of the same frame, a film's
    /// print: the regions stay the scene's, and the cells are the
    /// print's, since a pixel is placed among cells of its own picture.
    pub fn over(&self, print: &WorkingImage) -> Self {
        self.over_cells(GuideCells::of_image(print))
    }

    /// [`Guide::over`] for a print made of the picture reduced by
    /// `factor` ([`crate::reduce::reduce_to_cover`]), `full` the
    /// picture's own size: the cells are this plane's, each the mean of
    /// the print's pixels it lies over, as of the print laid up on the
    /// picture's pixels.
    pub fn over_reduced(&self, print: &WorkingImage, factor: usize, full: (usize, usize)) -> Self {
        self.over_cells(GuideCells::of_reduced(print, factor, full))
    }

    /// [`Guide::over`] by the print's `cells`, measured already.
    pub fn over_cells(&self, cells: GuideCells) -> Self {
        if (cells.width, cells.height) != (self.width, self.height) {
            debug_assert!(self.data.is_empty(), "a print of another size");
            return self.clone();
        }
        Self {
            width: self.width,
            height: self.height,
            scale: self.scale,
            data: self.data.clone(),
            hold: cells.hold(),
            cells: cells.data,
            range: self.range,
            picture: self.picture.clone(),
            before_film: self.before_film.clone(),
        }
    }

    /// The plane alone at a continuous source position, bilinear, the
    /// edges clamped: a source position of `scale * (i + 0.5)` is texel
    /// `i`'s center. No render reads it so.
    pub fn between(&self, x: f32, y: f32) -> f32 {
        if self.data.is_empty() {
            return 0.0;
        }
        let s = self.scale as f32;
        let (gx, gy) = (x / s - 0.5, y / s - 0.5);
        let (x0, y0) = (gx.floor(), gy.floor());
        let (fx, fy) = (gx - x0, gy - y0);
        let cx = |v: f32| (v as isize).clamp(0, self.width as isize - 1) as usize;
        let cy = |v: f32| (v as isize).clamp(0, self.height as isize - 1) as usize;
        let (xa, xb) = (cx(x0), cx(x0 + 1.0));
        let (ya, yb) = (cy(y0), cy(y0 + 1.0));
        let (a, b) = (
            self.data[ya * self.width + xa],
            self.data[ya * self.width + xb],
        );
        let (c, d) = (
            self.data[yb * self.width + xa],
            self.data[yb * self.width + xb],
        );
        let top = a + (b - a) * fx;
        let bottom = c + (d - c) * fx;
        top + (bottom - top) * fy
    }
}

/// A pixel's own place in the guide's stops: its log luminance over mid
/// grey, held at the guide's floor.
#[inline]
pub fn guide_luminance(px: [f32; 3]) -> f32 {
    let y = LUMA[0] * px[0] + LUMA[1] * px[1] + LUMA[2] * px[2];
    (y.max(1e-6) / MID_GREY).log2().max(GUIDE_FLOOR)
}

/// The guide plane of a developed picture: the mean log luminance of
/// each cell of the reduced grid, then the guided filter against
/// itself.
///
/// The mean is of the log, not the log of the mean: a geometric mean,
/// so a specular speck in a cell moves the region's reading by its
/// share of the cell and not by its height.
pub fn guide_plane(image: &WorkingImage) -> Guide {
    let cells = GuideCells::of_image(image);
    let (scale, gw, gh) = (cells.scale, cells.width, cells.height);
    let data = cells.filtered();
    let range = plane_range(&data);
    Guide {
        width: gw,
        height: gh,
        scale,
        data,
        hold: cells.hold(),
        cells: cells.data,
        range,
        picture: None,
        before_film: None,
    }
}

/// The guide plane's reduced grid before its filter: each cell's mean
/// log luminance ([`guide_plane`]'s first half), for a picture read
/// pixel by pixel. What a stage before the guide's tap measures the
/// frame's range on, before and after it changes some pixels, so it
/// can hand the tap the difference ([`GuideCells::redo`]).
#[derive(Debug, Clone, PartialEq)]
pub struct GuideCells {
    /// The picture's size.
    pub picture: (usize, usize),
    /// Source pixels to a cell each way.
    pub scale: usize,
    /// Cells across and down.
    pub width: usize,
    pub height: usize,
    /// Each cell's mean, row by row.
    pub data: Vec<f32>,
    /// Each cell's variance about it, in stops squared.
    pub spread: Vec<f32>,
}

impl GuideCells {
    /// The cells of `image`.
    fn of_image(image: &WorkingImage) -> Self {
        Self::of(image.width, image.height, &|x, y| image.pixel(x, y))
    }

    /// The cells of a `w` by `h` picture whose pixel (x, y) is
    /// `pixel(x, y)`, in the working space: the grid [`guide_plane`]
    /// lays on a picture of that size, each cell's mean to the bit
    /// [`guide_plane`]'s for the same pixels.
    pub fn of(w: usize, h: usize, pixel: &(impl Fn(usize, usize) -> [f32; 3] + Sync)) -> Self {
        let (scale, (gw, gh)) = Self::grid(w, h);
        let mut data = vec![0.0f32; gw * gh];
        let mut spread = vec![0.0f32; gw * gh];
        let cells = Self {
            picture: (w, h),
            scale,
            width: gw,
            height: gh,
            data: Vec::new(),
            spread: Vec::new(),
        };
        if gw > 0 {
            data.par_chunks_mut(gw)
                .zip(spread.par_chunks_mut(gw))
                .enumerate()
                .for_each(|(gy, (data, spread))| {
                    for (gx, (d, s)) in data.iter_mut().zip(spread).enumerate() {
                        (*d, *s) = cells.measure(gx, gy, pixel);
                    }
                });
        }
        Self {
            data,
            spread,
            ..cells
        }
    }

    /// The cells of a `full` picture of which `image` is the reduced one
    /// by `factor`: those of `image` with each pixel laid over the block
    /// it stands for, read once a pixel and weighed by its share of the
    /// cell.
    fn of_reduced(image: &WorkingImage, factor: usize, full: (usize, usize)) -> Self {
        let factor = factor.max(1);
        let mut cells = Self::of(0, 0, &|_, _| [0.0; 3]);
        cells.picture = full;
        (cells.scale, (cells.width, cells.height)) = Self::grid(full.0, full.1);
        // The reduced pixels under a span of the picture's, and how many
        // of the span's each covers.
        let under = |span: std::ops::Range<usize>, most: usize| {
            (span.start / factor..=(span.end - 1) / factor).map(move |i| {
                let n = ((i + 1) * factor).min(span.end) - (i * factor).max(span.start);
                (i.min(most - 1), n as f32)
            })
        };
        let measured: Vec<(f32, f32)> = (0..cells.width * cells.height)
            .into_par_iter()
            .map(|i| {
                let (xs, ys) = cells.span(i % cells.width, i / cells.width);
                let n = (xs.len() * ys.len()) as f32;
                let (mut acc, mut squares) = (0.0f32, 0.0f32);
                for (y, wy) in under(ys, image.height) {
                    for (x, wx) in under(xs.clone(), image.width) {
                        let v = guide_luminance(image.pixel(x, y));
                        acc += wx * wy * v;
                        squares += wx * wy * v * v;
                    }
                }
                let mean = acc / n;
                (mean, (squares / n - mean * mean).max(0.0))
            })
            .collect();
        (cells.data, cells.spread) = measured.into_iter().unzip();
        cells
    }

    /// What a cell's log luminance is read by ([`guide_luminance`]), for
    /// a twin elsewhere: the weights, the mid grey, and the floor.
    pub const READ_BY: ([f32; 3], f32, f32) = (LUMA, MID_GREY, GUIDE_FLOOR);

    /// The grid over a `w` by `h` picture: source pixels to a cell each
    /// way, and the cells across and down.
    pub fn grid(w: usize, h: usize) -> (usize, (usize, usize)) {
        let scale = w.max(h).div_ceil(GUIDE_EDGE).max(1);
        (scale, (w.div_ceil(scale), h.div_ceil(scale)))
    }

    /// The cells of a `picture` this large, measured elsewhere: each
    /// one's mean and variance, row by row over [`GuideCells::grid`].
    pub fn measured(picture: (usize, usize), data: Vec<f32>, spread: Vec<f32>) -> Self {
        let (scale, (width, height)) = Self::grid(picture.0, picture.1);
        assert_eq!((data.len(), spread.len()), (width * height, width * height));
        Self {
            picture,
            scale,
            width,
            height,
            data,
            spread,
        }
    }

    /// The pixels of cell (`gx`, `gy`): columns, then rows.
    pub fn span(&self, gx: usize, gy: usize) -> (std::ops::Range<usize>, std::ops::Range<usize>) {
        let (w, h) = self.picture;
        let s = self.scale;
        (gx * s..((gx + 1) * s).min(w), gy * s..((gy + 1) * s).min(h))
    }

    /// Cell (`gx`, `gy`)'s mean log luminance over mid grey, a row at a
    /// time, left to right, as [`guide_plane`] always summed it, and the
    /// variance about it.
    fn measure(
        &self,
        gx: usize,
        gy: usize,
        pixel: &impl Fn(usize, usize) -> [f32; 3],
    ) -> (f32, f32) {
        let (xs, ys) = self.span(gx, gy);
        let n = (xs.len() * ys.len()) as f32;
        let (mut acc, mut squares) = (0.0f32, 0.0f32);
        for y in ys {
            for x in xs.clone() {
                let v = guide_luminance(pixel(x, y));
                acc += v;
                squares += v * v;
            }
        }
        let mean = acc / n;
        (mean, (squares / n - mean * mean).max(0.0))
    }

    /// The cells again where `changed` says a cell's pixels changed,
    /// read through `pixel`; every other cell keeps its bits.
    pub fn redo(
        &mut self,
        pixel: &(impl Fn(usize, usize) -> [f32; 3] + Sync),
        changed: &(impl Fn(std::ops::Range<usize>, std::ops::Range<usize>) -> bool + Sync),
    ) {
        let gw = self.width;
        if gw == 0 {
            return;
        }
        let mut data = std::mem::take(&mut self.data);
        let mut spread = std::mem::take(&mut self.spread);
        data.par_chunks_mut(gw)
            .zip(spread.par_chunks_mut(gw))
            .enumerate()
            .for_each(|(gy, (data, spread))| {
                for (gx, (d, s)) in data.iter_mut().zip(spread).enumerate() {
                    let (xs, ys) = self.span(gx, gy);
                    if changed(xs, ys) {
                        (*d, *s) = self.measure(gx, gy, pixel);
                    }
                }
            });
        self.data = data;
        self.spread = spread;
    }

    /// The plane: the guided filter over the cells, as [`guide_plane`]
    /// makes it.
    pub fn filtered(&self) -> Vec<f32> {
        greycard_core::guided::smooth(
            &self.data,
            self.width,
            self.height,
            GUIDE_RADIUS,
            GUIDE_EPS,
            GUIDE_WINDOW_FIT,
        )
    }

    /// The regularizer of [`Guide::at`]'s line about each cell:
    /// [`GUIDE_FIT_EPS`], and more in fine structure.
    ///
    /// What tells twigs against a sky from a ridge under one is whether
    /// anything near is even. Each cell's neighborhood
    /// ([`GUIDE_STRUCTURE_RADIUS`]) has a variance, its cells' and their
    /// pixels' together, and the harmonic mean of those farther about
    /// ([`GUIDE_EVEN_RADIUS`]) follows the least of them: next to
    /// nothing beside a ridge, where the sky a little way up is plain,
    /// and the thicket's own inside a thicket.
    pub fn hold(&self) -> Vec<f32> {
        let mean = |v: &[f32], r| greycard_core::guided::box_mean(v, self.width, self.height, r);
        if self.data.is_empty() {
            return Vec::new();
        }
        let squares: Vec<f32> = self
            .data
            .iter()
            .zip(&self.spread)
            .map(|(m, v)| m * m + v)
            .collect();
        let even: Vec<f32> = mean(&squares, GUIDE_STRUCTURE_RADIUS)
            .iter()
            .zip(&mean(&self.data, GUIDE_STRUCTURE_RADIUS))
            .map(|(s, m)| 1.0 / ((s - m * m).max(0.0) + GUIDE_FIT_EPS))
            .collect();
        mean(&even, GUIDE_EVEN_RADIUS)
            .iter()
            .map(|e| {
                let v = (1.0 / e - GUIDE_FIT_EPS).max(0.0);
                GUIDE_FIT_EPS + GUIDE_STRUCTURE * v * v / (v + GUIDE_STRUCTURE_KNEE)
            })
            .collect()
    }

    /// The frame's range as the plane made of these cells reads it
    /// ([`Guide::range`]).
    pub fn range(&self) -> [f32; 2] {
        plane_range(&self.filtered())
    }
}

/// Where the frame's top is read, as a quantile of the guide plane: a
/// region, not a speck, since the plane is smoothed, and short of its
/// very brightest so that a lamp in the frame does not stand for it.
const FRAME_TOP: f32 = 0.99;

/// The median and the [`FRAME_TOP`] quantile of a plane.
pub fn plane_range(data: &[f32]) -> [f32; 2] {
    if data.is_empty() {
        return [0.0, 0.0];
    }
    let mut v = data.to_vec();
    let mut at = |q: f32| {
        let i = ((v.len() - 1) as f32 * q).round() as usize;
        *v.select_nth_unstable_by(i, f32::total_cmp).1
    };
    [at(0.5), at(FRAME_TOP)]
}

/// One working-space pixel through `to_out` (the working space to the
/// output's linear primaries, rows) to its sRGB-encoded value, as the
/// shader does it for sRGB. The point curves act on the encoded
/// working-space value, before the matrix, so every output space sees
/// the same picture; the color curves after them, in Oklab.
///
/// `locals` are the local adjustments with their masks' values at
/// this pixel. Each blends into the parameters by its weight: stops
/// and shifts add, contrast adds its excess over one, the mixer's
/// bands add, a point curve adds its departure from the line before
/// the global curve, and the color shifts add.
#[cfg(any(test, feature = "testing"))]
pub fn finish_pixel(
    px: [f32; 3],
    global: &Baked,
    locals: &[(&Baked, f32)],
    to_out: &[[f32; 3]; 3],
) -> [f32; 3] {
    finish_pixel_with(
        px, global, locals, 0.0, None, None, None, None, None, to_out,
    )
}

/// `finish_pixel` through a look table. The tests' way in to the one
/// stage `finish_pixel` leaves out.
#[cfg(test)]
pub fn finish_pixel_look(
    px: [f32; 3],
    global: &Baked,
    look: Option<&lut::Look>,
    to_out: &[[f32; 3]; 3],
) -> [f32; 3] {
    finish_pixel_with(px, global, &[], 0.0, None, None, None, None, look, to_out)
}

/// `finish_pixel` with `stops` more exposure at this pixel, the
/// vignette's (or as many on the picture as shown, after the look
/// table, where the global look says [`Baked::vignette_shown`]), and
/// `grain` laid on the encoded output, both places in the frame
/// rather than a look; `reference`, the means of Oklab a and b of the
/// source about this pixel ([`Reference`]), which the mixer and the
/// black and white read their hue and their chroma
/// from when it is given; and `guide`, the smoothed log luminance of
/// the source there ([`Guide`]), which the three exposure shifts read
/// their region from.
///
/// Without a guide the shifts read the pixel's own luminance, which is
/// what §19 shipped and what this now falls back to: the droppers'
/// [`pick`], which reads one pixel and has no plane, and the tests
/// that call `finish_pixel` on a color alone.
// One pixel's own inputs, each a different stage's, in the hot loop.
#[inline]
#[allow(clippy::too_many_arguments)]
pub fn finish_pixel_with(
    px: [f32; 3],
    global: &Baked,
    locals: &[(&Baked, f32)],
    stops: f32,
    grain: Option<[f32; 3]>,
    reference: Option<Reference>,
    guide: Option<(f32, [f32; 2])>,
    detail: Option<([f32; 5], &DetailMeta)>,
    look: Option<&lut::Look>,
    to_out: &[[f32; 3]; 3],
) -> [f32; 3] {
    let c = finish_pixel_display(px, global, locals, stops, reference, guide, detail, look);
    finish_pixel_output(c, global, grain, to_out)
}

/// What the finish reads of the global look alone, the same at every
/// pixel of a frame: worked out once for it.
#[derive(Debug, Clone, Copy)]
struct Placed {
    /// The stops the picture is put at before any mask or vignette, and
    /// the gain of them.
    exposure: f32,
    gain: f32,
    /// The display white where the frame's baseline puts the clip, or
    /// where the profile's curve reaches one when it renders.
    white: White,
    /// Where the highlights ramp sits, what a merge keeps over it, and
    /// where the white point pivots.
    span: [f32; 2],
    kept: Option<Kept>,
    pivot: f32,
}

impl Placed {
    /// For `global` on a frame whose guide plane has `range`
    /// ([`Guide::range`]), if it has a plane.
    fn of(global: &Baked, range: Option<[f32; 2]>) -> Self {
        let exposure = global.source.baseline(&global.light) + global.light.exposure;
        let white = White::of(global.source, &global.light).under(global.profile_curve());
        // The frame's range is placed by the picture's own exposure and
        // contrast, not a pixel's, so a mask that brightens a region
        // moves it up the highlights ramp.
        let range = range.unwrap_or(FRAME_TYPICAL);
        let contrast = global.light.tone.contrast;
        let read_at = exposure + global.source.region_stops();
        let span = highlights_span(range, read_at, contrast);
        Placed {
            exposure,
            gain: 2f32.powf(exposure),
            white,
            span,
            kept: Kept::of(
                range,
                read_at,
                contrast,
                global.source.headroom(),
                white.stops,
            ),
            pivot: global.source.whites_pivot(span, contrast),
        }
    }
}

/// The first part of [`finish_pixel_with`]: everything up to the look
/// table, the picture display-referred in the linear working space,
/// where the output sharpen reads and writes it
/// ([`crate::output_sharpen`]).
#[inline]
#[allow(clippy::too_many_arguments)]
pub fn finish_pixel_display(
    px: [f32; 3],
    global: &Baked,
    locals: &[(&Baked, f32)],
    stops: f32,
    reference: Option<Reference>,
    guide: Option<(f32, [f32; 2])>,
    detail: Option<([f32; 5], &DetailMeta)>,
    look: Option<&lut::Look>,
) -> [f32; 3] {
    let placed = Placed::of(global, guide.map(|(_, range)| range));
    let guide = guide.map(|(g, _)| g);
    finish_pixel_placed(
        px, global, &placed, locals, stops, reference, guide, detail, look,
    )
}

/// [`finish_pixel_display`] with the frame's own values worked out
/// already.
#[inline]
#[allow(clippy::too_many_arguments)]
fn finish_pixel_placed(
    px: [f32; 3],
    global: &Baked,
    placed: &Placed,
    locals: &[(&Baked, f32)],
    stops: f32,
    reference: Option<Reference>,
    guide: Option<f32>,
    detail: Option<([f32; 5], &DetailMeta)>,
    look: Option<&lut::Look>,
) -> [f32; 3] {
    // What stands for light goes on before the tonemapper: here for the
    // display curves below, and before the film for a film, which is a
    // tonemapper already behind a print (`film_light::expose`), so a
    // print takes neither the masks' Detail, which is measured on the
    // scene, nor their white, nor any exposure.
    let spent = global.source.is_film();
    // The masks' Detail first, from the develop's bands at this pixel,
    // on the developed picture in the develop's white, as the develop
    // puts the global's on: the dehaze's airlight and its bound are of
    // that picture, and the fade toward the clip reads it.
    // Let in as the shader's texture holds it (`Halves::from_image`):
    // finite and in the half float's range, a NaN at zero.
    let mut px = px.map(greycard_core::image::admit);
    if let Some((bands, meta)) = detail.filter(|_| !spent)
        && let Some(k) = crate::detail::amounts(locals)
    {
        px = crate::detail::apply(px, bands, k, meta);
    }
    // Then the locals' white balances, as the develop's own is under
    // everything else: the look after it reads the picture at the
    // white the masks ask for. The masks' weights were read before it
    // (`finish_with`), so a range mask never moves under its own white.
    let (px, reference) = match white_at(locals).filter(|_| !spent) {
        Some(m) => rebalanced(px, reference, &m),
        None => (px, reference),
    };
    // The vignette in the exposure, or on the picture as shown below.
    let scene_stops = if global.vignette_shown { 0.0 } else { stops };
    let mut exposure = placed.exposure + scene_stops;
    let profile = global.profile_curve();
    let white = placed.white;
    let mut t = global.light.tone;
    let mut mixer = global.mixer.effective();
    let mut color = global.color.effective();
    // The tint adds as a vector, `amount` in the hue's direction, so
    // two masks at half a hue each make one at the hue between them.
    let mut tint = global.tint.vector();
    let mut shaded = global.curves.shaded;
    for (b, w) in locals {
        exposure += w * b.light.exposure;
        t.contrast += w * (b.light.tone.contrast - 1.0);
        t.highlights += w * b.light.tone.highlights;
        t.midtones += w * b.light.tone.midtones;
        t.shadows += w * b.light.tone.shadows;
        t.whites += w * b.light.tone.whites;
        t.blacks += w * b.light.tone.blacks;
        if b.mixer.enabled {
            mixer.enabled = true;
            for i in 0..BANDS {
                mixer.hue[i] += w * b.mixer.hue[i];
                mixer.saturation[i] += w * b.mixer.saturation[i];
                mixer.luminance[i] += w * b.mixer.luminance[i];
            }
        }
        if b.color.enabled {
            color.enabled = true;
            color.saturation += w * b.color.saturation;
            color.vibrance += w * b.color.vibrance;
        }
        let v = b.tint.vector();
        tint[0] += w * v[0];
        tint[1] += w * v[1];
        shaded |= b.curves.shaded;
    }
    let tint = Tint::from_vector(tint);
    t.contrast = t.contrast.max(MIN_CONTRAST);
    // A mask's exposure or the vignette's makes a gain of the pixel's own;
    // a print takes none, whatever they sum to.
    let gain = if spent {
        1.0
    } else if exposure == placed.exposure {
        placed.gain
    } else {
        2f32.powf(exposure)
    };
    let mut c = px.map(|v| v * gain);
    // The black and white is the picture's, not a local's: a mask
    // carries a look, and half a mono picture is not one.
    let bw = global.bw.effective();
    if oklab_pass_acts(&mixer, &color, &bw, &tint) {
        // Oklab's a and b scale with the cube root of a gain, so the
        // source's mean is the exposed picture's mean, scaled.
        let reference = reference.map(|r| r.scaled(gain.cbrt()));
        c = mix_with(c, &mixer, &color, &bw, &tint, reference);
    }
    // The guide is the scene's, before any exposure: the exposure at
    // this pixel is a shift of it in stops and the contrast a scale,
    // which is what the power about mid grey is in stops.
    // A film took the scene's exposure and the masks' and the vignette's,
    // so the finish puts none on, but the plane is the scene's from
    // before them all: its regions are read at the sum of them.
    let region_stops = global.source.region_stops();
    let g = guide.map(|g| t.contrast * (g + exposure + region_stops));
    let (span, kept, pivot) = (placed.span, placed.kept, placed.pivot);
    let shaped = shape_pivoted(c, &t, g, span, pivot, kept, white.stops, true);
    c = match profile {
        Some(p) => p.apply(shaped),
        None => global.source.curve_at(shaped, global.display_curve, &white),
    };
    // A profile's curve can leave the working cube under zero; the lower
    // faces at held hue take the clamp's place there
    // (`gamut::into_working`). The clamp below is the tables' index, and
    // every other curve's range is in it already.
    if profile.is_some() {
        c = crate::gamut::into_working(c);
    }
    c = [0, 1, 2].map(|k| {
        let x = encode(c[k].clamp(0.0, 1.0));
        let mut x2 = x;
        for (b, w) in locals {
            x2 += w * (lookup(&b.curves, k, x) - x);
        }
        decode(lookup(&global.curves, k, x2.clamp(0.0, 1.0)))
    });
    if shaded {
        c = shade_by(c, |l| {
            let mut shift = color_shift(&global.curves, l);
            for (b, w) in locals {
                let s = color_shift(&b.curves, l);
                shift[0] += w * s[0];
                shift[1] += w * s[1];
            }
            shift
        });
    }
    // The look table, last before the output transform: the picture
    // is display-referred by here, which is the only place a table
    // made for a display can be read (notes §78). `Look::at` is the
    // whole stage — into the table's primaries, clipped into them,
    // encoded, looked up tetrahedrally, decoded, back, blended by the
    // strength — and the shader does the same arithmetic.
    // Where the gamut op follows, the table reads the color brought to
    // its cube and adds its change to the color as it came
    // (`gamut::look_kept`), so the output brings it in once. Under AgX's
    // rail, which takes nothing over one, the table clips at its entry
    // as it always did (`Look::at`), so an AgX picture with a look is
    // what it was.
    if let Some(look) = look {
        c = if global.agx_railed() {
            look.at(c)
        } else {
            crate::gamut::look_kept(look, c)
        };
    }
    // The vignette on the picture as shown: after the display curve,
    // every point and color curve and the look table, so a bright edge
    // darkens with the rest, and before the output sharpen and the
    // grain, which go over it as they go over the picture.
    if global.vignette_shown && stops != 0.0 {
        c = greycard_edit::Vignette::shown(c, stops);
    }
    c
}

/// The rest of [`finish_pixel_with`]: the display-referred working
/// space color `c` into the output space, encoded, the grain on it.
#[inline]
pub fn finish_pixel_output(
    c: [f32; 3],
    global: &Baked,
    grain: Option<[f32; 3]>,
    to_out: &[[f32; 3]; 3],
) -> [f32; 3] {
    let op = crate::gamut::op_for(to_out, gamut_params(global.source));
    finish_pixel_through(c, global, op.as_ref(), grain, to_out)
}

/// [`finish_pixel_output`] with the output's gamut op ([`crate::gamut`])
/// made already.
#[inline]
fn finish_pixel_through(
    c: [f32; 3],
    global: &Baked,
    op: Option<&crate::gamut::Op>,
    grain: Option<[f32; 3]>,
    to_out: &[[f32; 3]; 3],
) -> [f32; 3] {
    let mut s = [
        to_out[0][0] * c[0] + to_out[0][1] * c[1] + to_out[0][2] * c[2],
        to_out[1][0] * c[0] + to_out[1][1] * c[1] + to_out[1][2] * c[2],
        to_out[2][0] * c[0] + to_out[2][1] * c[1] + to_out[2][2] * c[2],
    ];
    // Under AgX the output's guard rail in place of the clip's zeroing:
    // a color the output space cannot hold is offset onto its face at
    // held luminance, as Blender forms for an sRGB or P3 display
    // (`agx::output_rail`). Nothing to do in Rec.2020, where the
    // formation leaves nothing under zero, and nothing on the other
    // curves. The weights are the matrix's, kept from the last pixel.
    // AgX keeps its own; every other curve's output goes through the
    // gamut op ([`crate::gamut`]).
    if global.agx_railed() {
        s = crate::agx::output_rail(s, rail_weights(to_out));
    } else if let Some(op) = op {
        s = op.apply(c);
    }
    let e = s.map(|v| encode(v.clamp(0.0, 1.0)));
    match grain {
        Some(noise) => Grain::apply(noise, e),
        None => e,
    }
}

/// The white balance at a pixel, as a matrix on the developed picture:
/// the locals' own, each blended in by its weight as every other
/// parameter is, `I + Σ wᵢ (Mᵢ − I)`, so two masks at half each are one
/// at full and a feathered edge walks between the two whites. `None`
/// where no local with one is.
#[inline]
pub fn white_at(locals: &[(&Baked, f32)]) -> Option<Matrix3> {
    let mut out: Option<Matrix3> = None;
    for (b, w) in locals {
        let Some(m) = &b.white else { continue };
        let acc = out.get_or_insert([[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]]);
        for (r, row) in acc.iter_mut().enumerate() {
            for (c, v) in row.iter_mut().enumerate() {
                let id = if r == c { 1.0 } else { 0.0 };
                *v += w * (m[r][c] - id);
            }
        }
    }
    out
}

/// `px` through a local white balance `m`, and `reference`, the means
/// of Oklab a and b about it that the mixer and the black and white
/// read a hue from, taken with it: each mean is rebuilt as a color at
/// the pixel's own lightness, put through the same matrix and read
/// again, so a wall a mask turns from orange to grey is grey to the
/// mixer too. The shader's `rebalanced` is the same arithmetic.
#[inline]
pub fn rebalanced(
    px: [f32; 3],
    reference: Option<Reference>,
    m: &Matrix3,
) -> ([f32; 3], Option<Reference>) {
    let out = apply3(m, px);
    let reference = reference.map(|r| {
        OKLAB.with(|ok| {
            let l = oklab(px)[0];
            let through = |lab: [f32; 3]| oklab(apply3(m, ok.to_rgb(lab)));
            let [_, a, b] = through([l, r.mean[0], r.mean[1]]);
            Reference {
                mean: [a, b],
                wide: r.wide.map(through),
            }
        })
    });
    (out, reference)
}

/// The gamut op's thresholds for a source: a scene's knees, or a
/// picture already rendered for a display at thresholds of one, so
/// nothing inside its output moves.
#[inline]
pub fn gamut_params(source: Source) -> crate::gamut::Params {
    if source.is_scene() {
        crate::gamut::Params::SCENE
    } else {
        crate::gamut::Params::EDGE
    }
}

/// The output rail's weights for `to_out`, computed once per matrix
/// on each thread: the finish hands every pixel the same matrix.
fn rail_weights(to_out: &[[f32; 3]; 3]) -> [f32; 3] {
    thread_local! {
        static RAIL: std::cell::Cell<([[f32; 3]; 3], [f32; 3])> =
            const { std::cell::Cell::new(([[0.0; 3]; 3], [0.0; 3])) };
    }
    RAIL.with(|cell| {
        let (m, w) = cell.get();
        if m == *to_out {
            return w;
        }
        let w = crate::agx::rail_weights_for(to_out);
        cell.set((*to_out, w));
        w
    })
}

/// What a pixel is where the droppers read it, under the global look
/// alone. The tone shifts read the pixel's own luminance here, not the
/// guide plane: a dropper answers for one pixel and is handed one, so
/// at a strong highlights or whites setting its reading of a small
/// bright detail differs from what the picture shows for it.
///
/// Its Oklab hue after the exposure, where the mixer sees it;
/// its encoded values after the tone curve, where the point curves
/// do; and its Oklab lightness after them, where the color curves
/// do. The same stages as `finish_pixel_with`, without the locals,
/// the highlights placed by the frame's `range`
/// ([`Guide::frame_range`]) as the render places them, a merge's
/// pull with them.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Picked {
    /// Degrees, as `Mixer::at` takes it.
    pub hue: f32,
    pub encoded: [f32; 3],
    /// The encoded luminance, the master curve's x for it.
    pub luma: f32,
    pub lightness: f32,
    /// Its Oklab hue last, after the color curves and whatever grading
    /// `curves` was baked with: the wheels' and the tint's own hue
    /// circle.
    pub shown_hue: f32,
    /// Its Oklab chroma there, alongside `shown_hue`.
    pub shown_chroma: f32,
}

// The sections as each caller has them: from an edit or a look, not one Baked.
#[allow(clippy::too_many_arguments)]
pub fn pick(
    px: [f32; 3],
    light: &Light,
    mixer: &Mixer,
    color: &Color,
    bw: &BlackWhite,
    tint: &Tint,
    curves: &CurveLut,
    source: Source,
    display_curve: DisplayCurve,
    profile: Option<&ProfileTone>,
    range: [f32; 2],
) -> Picked {
    let placed = profile
        .filter(|_| source.is_scene())
        .map(|p| p.placed(source, light));
    let profile = placed.as_ref();
    // Each section as it acts, as `finish_pixel_with` takes it: a
    // switch off is nothing to do, whatever its sliders still say.
    let (mixer, color, bw) = (mixer.effective(), color.effective(), bw.effective());
    // And the tint through the vector the finish blends looks with,
    // so the dropper reads the tint the render applies.
    let tint = Tint::from_vector(tint.vector());
    let gain = 2f32.powf(source.baseline(light) + light.exposure);
    let mut c = px.map(|v| v * gain);
    let hue = oklab(c)[2].atan2(oklab(c)[1]).to_degrees();
    if oklab_pass_acts(&mixer, &color, &bw, &tint) {
        c = mix_with(c, &mixer, &color, &bw, &tint, None);
    }
    let picture_exposure = source.baseline(light) + light.exposure + source.region_stops();
    let span = highlights_span(range, picture_exposure, light.tone.contrast);
    let white = White::of(source, light).under(profile);
    let kept = Kept::of(
        range,
        picture_exposure,
        light.tone.contrast,
        source.headroom(),
        white.stops,
    );
    let pivot = source.whites_pivot(span, light.tone.contrast);
    let shaped = shape_pivoted(c, &light.tone, None, span, pivot, kept, white.stops, true);
    c = match profile {
        Some(p) => p.apply(shaped),
        None => source.curve_at(shaped, display_curve, &white),
    };
    if profile.is_some() {
        c = crate::gamut::into_working(c);
    }
    let encoded = c.map(|v| encode(v.clamp(0.0, 1.0)));
    let luma = encode((LUMA[0] * c[0] + LUMA[1] * c[1] + LUMA[2] * c[2]).clamp(0.0, 1.0));
    let shaded = [0, 1, 2].map(|k| decode(lookup(curves, k, encoded[k])));
    let shown = if curves.shaded {
        shade_by(shaded, |l| color_shift(curves, l))
    } else {
        shaded
    };
    let lab = oklab(shown);
    Picked {
        hue,
        encoded,
        luma,
        lightness: oklab(shaded.map(|v| v * shade_fade(shaded[0].max(shaded[1]).max(shaded[2]))))
            [0],
        shown_hue: lab[2].atan2(lab[1]).to_degrees().rem_euclid(360.0),
        shown_chroma: lab[1].hypot(lab[2]),
    }
}

/// The band an Oklab hue falls mostly in, with its weight there.
pub fn nearest_band(hue_degrees: f32) -> (usize, f32) {
    let [a, b] = Mixer::weights(hue_degrees);
    if a.1 >= b.1 { a } else { b }
}

/// A working-space pixel in Oklab: lightness, a, b.
pub fn oklab(c: [f32; 3]) -> [f32; 3] {
    OKLAB.with(|ok| {
        let lms = apply3(&ok.to_lms, c).map(|v| v.abs().cbrt().copysign(v));
        apply3(&LMS_TO_LAB, lms)
    })
}

/// Oklab's matrices for the working space live in the engine, so the
/// mixer here, the shader they are handed to and the develop's
/// defringe all read one hue.
pub use greycard_core::color::{LAB_TO_LMS, LMS_TO_LAB, Oklab, SRGB_TO_LMS, apply3};

thread_local! {
    static OKLAB: Oklab = Oklab::for_working_space();
    static SRGB_FROM_LMS: [[f32; 3]; 3] =
        greycard_core::color::invert3(SRGB_TO_LMS).expect("Ottosson's matrix inverts");
}

/// An Oklab color as encoded sRGB, clipped: for the panel's pictures
/// of colors, not the pipeline.
pub fn oklab_to_srgb(lab: [f32; 3]) -> [f32; 3] {
    let lms = apply3(&LAB_TO_LMS, lab).map(|v| v * v * v);
    SRGB_FROM_LMS.with(|m| apply3(m, lms).map(|v| encode(v.clamp(0.0, 1.0))))
}

/// The mixer and the global color on one scene-linear pixel: to
/// Oklab, the band's shift of hue, scale of chroma and scale of
/// lightness, then vibrance and saturation's further scale of chroma,
/// back. Negative channels keep their sign through the cube root, as
/// the shader does it. The mixer reads the pixel's own hue and
/// chroma; `mix_with` takes a local mean instead.
#[cfg(test)]
#[inline]
pub fn mix(c: [f32; 3], mixer: &Mixer, color: &Color) -> [f32; 3] {
    mix_with(c, mixer, color, &BlackWhite::OFF, &Tint::OFF, None)
}

/// `mix`, with the mixer's hue and its confidence read from
/// `reference`, the mean Oklab a and b about the pixel, when given,
/// and the bands' values faded by `confidence` of that chroma
/// (`mixer.rs`): near grey the hue is noise, and a band's gain on it
/// is speckle. The shift, scale and gain still act on the pixel's own
/// a and b. Vibrance and saturation scale the pixel's chroma as before.
///
/// `bw`, on, throws the chroma away whatever the mixer and the
/// sliders did with it, and its weight is one more gain on the
/// lightness, read from the hue, chroma, and lightness of the
/// reference's wide mean where it has one (`BlackWhite::light`), else
/// from the mixer's mean and the pixel's own lightness.
/// Nothing after this pass *scales* chroma, so the picture stays
/// neutral until something adds color back.
///
/// `tint` is the last word, after the conversion and by addition, as
/// the grading wheels are: a mono picture takes a local tint and is
/// hand-colored there, which is what a Color mask is for, and no
/// slider that scales chroma can undo the conversion. On a color
/// picture it blends the pixel's a and b toward the tint's hue, at its
/// own chroma or a floor that follows the lightness (`tint.rs`).
#[inline]
pub fn mix_with(
    c: [f32; 3],
    mixer: &Mixer,
    color: &Color,
    bw: &BlackWhite,
    tint: &Tint,
    reference: Option<Reference>,
) -> [f32; 3] {
    OKLAB.with(|ok| {
        let lms = apply3(&ok.to_lms, c).map(|v| v.abs().cbrt().copysign(v));
        let lab = apply3(&LMS_TO_LAB, lms);
        let own = (lab[1] * lab[1] + lab[2] * lab[2]).sqrt();
        let hue = lab[2].atan2(lab[1]).to_degrees();
        let [ra, rb] = reference.map_or([lab[1], lab[2]], |r| r.mean);
        let seen = rb.atan2(ra).to_degrees();
        let trust = confidence((ra * ra + rb * rb).sqrt());
        let (shift, chroma_scale, light_scale) = mixer.at_with(seen, trust);
        let hue = hue + shift;
        let mut chroma = own * chroma_scale * light_scale;
        if color.enabled {
            chroma *= color.scale(chroma, hue);
        }
        // The pixel's own a and b scaled by the chroma's change and
        // turned by the shift alone, not rebuilt from the hue through a
        // cosine and a sine: the shader's are held only to an absolute
        // 2^-11, and a saturated primary's near-zero channel, which the
        // round trip lands either side of zero, took that as its sign
        // (the shader's `mix_color` is the same arithmetic).
        let k = if own > 0.0 { chroma / own } else { 0.0 };
        let (mut a, mut b) = (lab[1] * k, lab[2] * k);
        if shift != 0.0 {
            let (sn, cs) = shift.to_radians().sin_cos();
            (a, b) = (a * cs - b * sn, a * sn + b * cs);
        }
        let mut lab = if bw.enabled {
            let [wl, wa, wb] = reference.and_then(|r| r.wide).unwrap_or([lab[0], ra, rb]);
            let filtered = bw.light(wrap360(wb.atan2(wa).to_degrees()), wa.hypot(wb), wl);
            [lab[0] * light_scale * filtered, 0.0, 0.0]
        } else {
            [lab[0] * light_scale, a, b]
        };
        if !tint.is_identity() {
            let [a, b] = tint.applied(lab[0], lab[1], lab[2]);
            lab[1] = a;
            lab[2] = b;
        }
        let lms = apply3(&LAB_TO_LMS, lab).map(|v| v * v * v);
        snap_residue(apply3(&ok.from_lms, lms))
    })
}

/// Whether the Oklab pass (`mix_with`) would change anything: a mixer
/// with a band moved, a color slider moved, the black and white on, or
/// a tint. Not the switches alone: the mixer's is on by default, and a
/// pass that changes nothing still costs its round trip's rounding,
/// which a channel at zero comes back from as a signed residue that the
/// gains after it can raise to whole levels. The shader's `mix_color`
/// is called on the same test.
pub fn oklab_pass_acts(mixer: &Mixer, color: &Color, bw: &BlackWhite, tint: &Tint) -> bool {
    !mixer.is_identity() || !color.is_identity() || bw.enabled || !tint.is_identity()
}

/// Below this share of a pixel's largest channel, a channel out of the
/// Oklab pass is that pass's rounding and not the picture: a channel at
/// zero beside a lit one comes back as about 1e-7 of it, of either sign
/// and a different one on the GPU (whose cube root is a `pow`), and a
/// contrast under one or a stacked gain makes that whole levels on one
/// side only. Held to zero on both sides; no color the pass makes on
/// purpose is that close to the edge of the gamut.
const RESIDUE: f32 = 1e-6;

/// `c` with every channel under [`RESIDUE`] of its largest at zero, as
/// the shader's `mix_color` ends.
#[inline]
fn snap_residue(c: [f32; 3]) -> [f32; 3] {
    let top = c[0].abs().max(c[1].abs()).max(c[2].abs());
    c.map(|v| if v.abs() < RESIDUE * top { 0.0 } else { v })
}

/// The mean Oklab a and b of the source about every pixel, a box of
/// `MEAN_RADIUS` each way with the edges clamped, for `mix_with`:
/// what the mixer reads a hue from, so a near-grey pixel's noise
/// does not choose its band. Of the source before any exposure; the
/// finish scales it by the cube root of the gain.
pub fn local_ab(image: &WorkingImage) -> Vec<[f32; 2]> {
    local_ab_at(image, 1.0)
}

/// [`local_ab`] of a picture `reach` of its pixels to a pixel of the
/// full-size develop: the box spans the same part of the scene at any
/// size, so a smaller export reads the hue the viewport reads. Its
/// half-width is `MEAN_RADIUS` and a half full-size pixels, at least
/// the pixel itself, and a tap the box covers in part counts for that
/// part. At a reach of one it is the plain 5x5.
pub fn local_ab_at(image: &WorkingImage, reach: f32) -> Vec<[f32; 2]> {
    box_ab(&pixel_lab(image), image.width, image.height, reach)
}

/// What the mixer and the black and white read a pixel's hue and chroma
/// from, of the source about it: `mean`, the mixer's 5x5 of Oklab a and
/// b ([`local_ab`]), and `wide`, the black and white's wider mean of
/// Oklab L, a, and b ([`wide_lab_at`]), only where the black and white
/// acts.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Reference {
    pub mean: [f32; 2],
    pub wide: Option<[f32; 3]>,
}

/// The mixer's mean alone: no wide one, so the black and white reads
/// that too.
impl From<[f32; 2]> for Reference {
    fn from(mean: [f32; 2]) -> Self {
        Self { mean, wide: None }
    }
}

impl Reference {
    /// The means of the picture at a gain whose cube root is `k`:
    /// Oklab's L, a, and b scale with it.
    pub fn scaled(self, k: f32) -> Self {
        Self {
            mean: self.mean.map(|v| v * k),
            wide: self.wide.map(|lab| lab.map(|v| v * k)),
        }
    }
}

/// `v` brought into [0, 360) as the shader's `wrap360` brings it, to
/// the same rounding.
#[inline]
fn wrap360(v: f32) -> f32 {
    v - 360.0 * (v / 360.0).floor()
}

/// The largest magnitude of a sample the means read: far past any light
/// the develop lets in ([`greycard_core::image::SAMPLE_LIMIT`]). The
/// shader's `TAP_LIMIT`.
pub const TAP_LIMIT: f32 = 1e30;

/// Every pixel's own Oklab L, a, and b; NaN for a pixel the means leave
/// out, one with a channel that is no number or past [`TAP_LIMIT`]. The
/// shader's `texel_kept` tests the texel before the preview's white
/// balance, which this picture has in it, so the two leave out the same
/// NaNs and infinities, and a finite sample differs only within a
/// white balance's gain of the limit, far past any light.
fn pixel_lab(image: &WorkingImage) -> Vec<[f32; 3]> {
    image
        .data
        .par_chunks(3)
        .map(|px| {
            if px.iter().all(|v| v.abs() <= TAP_LIMIT) {
                oklab([px[0], px[1], px[2]])
            } else {
                [f32::NAN; 3]
            }
        })
        .collect()
}

/// The black and white's mean of Oklab L, a, and b about every pixel:
/// a cross-bilateral mean over a grid of taps
/// ([`greycard_edit::bw::wide_step`] pixels apart, `WIDE_TAPS` a side),
/// each pixel's own L, a, and b, weighed by how near its a and b are to
/// `local`, the pixel's 5x5 mean ([`local_ab_at`]), over the pixel's own
/// lightness ([`greycard_edit::bw::WIDE_SIGMA`]); the pixel's own
/// lightness and that mean count as one tap more. A tap across a color
/// edge counts for little, so the weight a pixel reads stays the color
/// it sits in, and one within the noise counts whole, so the noise of a
/// demosaiced picture's chroma, blotchy at ten pixels and more,
/// averages out. Every tap scales alike with a gain, and so does the
/// distance it is weighed by, so the mean's saturation is the same at
/// any exposure. The edges clamped, and the mean rounded to half floats
/// ([`half_of`]); the shader's `wide_lab` is the same arithmetic.
pub fn wide_lab_at(image: &WorkingImage, local: &[[f32; 2]], reach: f32) -> Vec<[f32; 3]> {
    wide_lab(&pixel_lab(image), local, image.width, image.height, reach)
}

fn wide_lab(lab: &[[f32; 3]], local: &[[f32; 2]], w: usize, h: usize, reach: f32) -> Vec<[f32; 3]> {
    use greycard_edit::bw::{WIDE_LIGHT_FLOOR, WIDE_SIGMA, WIDE_TAPS, wide_step};
    let step = wide_step(reach) as isize;
    let offsets: Vec<isize> = (-WIDE_TAPS..=WIDE_TAPS)
        .map(|i| i as isize * step)
        .collect();
    let mut out = vec![[0.0f32; 3]; w * h];
    out.par_chunks_mut(w.max(1))
        .enumerate()
        .for_each(|(y, line)| {
            for (x, o) in line.iter_mut().enumerate() {
                let m = local[y * w + x];
                let own = lab[y * w + x][0];
                let sigma = WIDE_SIGMA * own.max(WIDE_LIGHT_FLOOR);
                let k = -0.5 / (sigma * sigma);
                let (mut acc, mut total) = ([own, m[0], m[1]], 1.0f32);
                for dy in &offsets {
                    let sy = (y as isize + dy).clamp(0, h as isize - 1) as usize;
                    for dx in &offsets {
                        let sx = (x as isize + dx).clamp(0, w as isize - 1) as usize;
                        let t = lab[sy * w + sx];
                        // A tap that is no number counts for nothing,
                        // or the mean about every pixel it reaches is
                        // none (the shader's `wide_lab_in`).
                        if !t.iter().all(|v| v.is_finite()) {
                            continue;
                        }
                        let (da, db) = (t[1] - m[0], t[2] - m[1]);
                        let wt = (k * (da * da + db * db)).exp();
                        for c in 0..3 {
                            acc[c] += wt * t[c];
                        }
                        total += wt;
                    }
                }
                *o = acc.map(|v| half_of(v / total));
            }
        });
    out
}

/// `v` to the nearest half float, and to zero under the least normal
/// one: the wide mean as the viewport holds it in a texture of half
/// floats, so the picture is one wherever the mean is read from (the
/// shader's `half_of`).
fn half_of(v: f32) -> f32 {
    let h = half::f16::from_f32(v).to_f32();
    if h.abs() < half::f16::MIN_POSITIVE.to_f32() {
        0.0
    } else {
        h
    }
}

/// The box mean of [`local_ab_at`] over the pixels' own a and b.
fn box_ab(ab: &[[f32; 3]], w: usize, h: usize, reach: f32) -> Vec<[f32; 2]> {
    let half = ((MEAN_RADIUS as f32 + 0.5) * reach).max(0.5);
    let r = (half - 0.5).ceil() as isize;
    let weights: Vec<f32> = (-r..=r)
        .map(|d| (half + 0.5 - d.abs() as f32).clamp(0.0, 1.0))
        .collect();
    let n = 2.0 * half;
    // Along the rows, then down the columns, edges clamped both ways.
    let mut rows = vec![[0.0f32; 2]; w * h];
    rows.par_chunks_mut(w)
        .zip(ab.par_chunks(w))
        .for_each(|(out, row)| {
            for (x, o) in out.iter_mut().enumerate() {
                let mut acc = [0.0f32; 2];
                for (d, k) in (-r..=r).zip(&weights) {
                    let sx = (x as isize + d).clamp(0, w as isize - 1) as usize;
                    acc[0] += k * row[sx][1];
                    acc[1] += k * row[sx][2];
                }
                *o = [acc[0] / n, acc[1] / n];
            }
        });
    let mut out = vec![[0.0f32; 2]; w * h];
    out.par_chunks_mut(w).enumerate().for_each(|(y, line)| {
        for (x, o) in line.iter_mut().enumerate() {
            let mut acc = [0.0f32; 2];
            for (d, k) in (-r..=r).zip(&weights) {
                let sy = (y as isize + d).clamp(0, h as isize - 1) as usize;
                acc[0] += k * rows[sy * w + x][0];
                acc[1] += k * rows[sy * w + x][1];
            }
            *o = [acc[0] / n, acc[1] / n];
            // A tap that is no number would make the whole box none,
            // a square of the picture as wide as the mean; worked out
            // again without it, as the shader's `local_ab_in` leaves
            // it out. Only where the box came out so: a picture of
            // numbers takes the sums above alone.
            if !(o[0].is_finite() && o[1].is_finite()) {
                *o = box_ab_finite(ab, w, h, x, y, r, &weights);
            }
        }
    });
    out
}

/// [`box_ab`]'s mean about `(x, y)` over the taps whose a and b are
/// both numbers, by the share of the weight they hold: zero where none
/// is. Taps in rows, then columns, as the shader sums them.
fn box_ab_finite(
    ab: &[[f32; 3]],
    w: usize,
    h: usize,
    x: usize,
    y: usize,
    r: isize,
    weights: &[f32],
) -> [f32; 2] {
    let (mut acc, mut total) = ([0.0f32; 2], 0.0f32);
    for (dy, ky) in (-r..=r).zip(weights) {
        let sy = (y as isize + dy).clamp(0, h as isize - 1) as usize;
        for (dx, kx) in (-r..=r).zip(weights) {
            let sx = (x as isize + dx).clamp(0, w as isize - 1) as usize;
            let t = ab[sy * w + sx];
            let k = ky * kx;
            if k > 0.0 && t[1].is_finite() && t[2].is_finite() {
                acc[0] += k * t[1];
                acc[1] += k * t[2];
                total += k;
            }
        }
    }
    if total > 0.0 {
        [acc[0] / total, acc[1] / total]
    } else {
        [0.0; 2]
    }
}

/// The color curves on one pixel: to Oklab, a and b shifted by what
/// the curves say at its lightness, back.
#[cfg(test)]
pub fn shade(c: [f32; 3], curves: &CurveLut) -> [f32; 3] {
    shade_by(c, |l| color_shift(curves, l))
}

/// The light, linear and in the largest channel, under which the color
/// shifts read a pixel as black, and from which they read it as it is,
/// faded in between. Oklab's lightness is a cube root, unbounded in
/// slope at zero, and a shift of a and b at lightness zero (a color
/// curve's end at black, a grading's shadows wheel) gives black a
/// color that the lightness then moves by its cube. A pixel the point
/// curves take to black comes out of them with a residue that differs
/// between the CPU and the shader: a mask's weight a rounding short of
/// one leaves 6e-8 of the encoded value before the master curve, whose
/// table rises at most 255 times as fast (a cell of 1/255 holds at most
/// the whole range), so up to 1.5e-5 encoded and 1.2e-6 linear, and a
/// fused multiply-add per local adds its own. Read through the cube
/// root, 1e-9 is a lightness of 1e-3 and 3e-7 of 7e-3, and the shift
/// at black turned them into casts 2.7 to 6.8 levels apart (seeds 13,
/// 50, 98 and 138 of the random parity test): the export's own color
/// there was set by light a thousandth of a level deep, and a mask
/// weight of 0.99999994 rather than 1 moved it. The black point is
/// over that bound with a margin, and the fade to `SHADE_LIGHT` is as
/// short as the parity test passes with, so as few pixels as can be
/// are read differently: under a strong shift at black those pixels
/// do change, since the cast the shift gave them was a steep function
/// of their sub-level light (the notes measure it). The shader's
/// `SHADE_BLACK` and `SHADE_LIGHT` are these.
pub const SHADE_BLACK: f32 = 2e-6;
pub const SHADE_LIGHT: f32 = 4e-6;

/// How much of its light the color shifts read in a pixel whose
/// largest channel is `top`: none under [`SHADE_BLACK`], all of it
/// from [`SHADE_LIGHT`], and between them the cube of `t (2 - t)`, `t`
/// the way across. The lightness read, a cube root, is then the
/// pixel's own scaled by `t (2 - t)`: rising from black with a bounded
/// slope, where a smoothstep's square at its foot would give the cube
/// root back a slope without bound, and meeting the pixel's own at
/// `SHADE_LIGHT` with no corner, where the cube of `t` alone met it
/// three times as steep.
#[inline]
fn shade_fade(top: f32) -> f32 {
    let t = ((top - SHADE_BLACK) / (SHADE_LIGHT - SHADE_BLACK)).clamp(0.0, 1.0);
    let g = t * (2.0 - t);
    g * g * g
}

/// To Oklab, a and b shifted by `shift` of the lightness, back. Under
/// [`SHADE_LIGHT`] the shift is worked out on the light faded by
/// [`shade_fade`] and its change added to the pixel as it is, so a
/// residue under [`SHADE_BLACK`] is read as black and kept as light.
#[inline]
pub fn shade_by(c: [f32; 3], shift: impl Fn(f32) -> [f32; 2]) -> [f32; 3] {
    let top = c[0].max(c[1]).max(c[2]);
    if top >= SHADE_LIGHT {
        return shade_full(c, shift);
    }
    let read = c.map(|v| v * shade_fade(top));
    let shaded = shade_full(read, shift);
    [0, 1, 2].map(|k| c[k] - read[k] + shaded[k])
}

#[inline]
fn shade_full(c: [f32; 3], shift: impl Fn(f32) -> [f32; 2]) -> [f32; 3] {
    OKLAB.with(|ok| {
        let lms = apply3(&ok.to_lms, c).map(|v| v.abs().cbrt().copysign(v));
        let mut lab = apply3(&LMS_TO_LAB, lms);
        let [da, db] = shift(lab[0]);
        lab[1] += da;
        lab[2] += db;
        let lms = apply3(&LAB_TO_LMS, lab).map(|v| v * v * v);
        apply3(&ok.from_lms, lms)
    })
}

/// Where shadows acts, in stops over mid grey as the guide reads
/// them: full three and a half stops under mid grey and nothing at
/// it (§98). A smoothstep of `a` stops over a width `w` has a peak
/// slope of `1.5 a / w`, 0.86 at the slider's ±2, so on its own it
/// never turns the curve back.
const SHADOWS_RAMP: (f32, f32) = (-3.5, 0.0);

/// The range a frame without a guide plane is taken to have, as
/// [`Guide::range`] has it: the median and the top of a typical frame
/// of the reference set (§250), in scene stops over mid grey.
pub const FRAME_TYPICAL: [f32; 2] = [-1.7, 1.1];

/// The least and the most of a frame the highlights ramp spans, in
/// stops (§250). Its span is the frame's own from the median to the
/// top, held to these: the least keeps the ramp's slope under one on
/// a frame whose whole range sits within a stop of grey (the watch's
/// is 0.8), the most keeps it off the shadows of a low-key frame,
/// whose median sits five stops under its lamps.
const HIGHLIGHTS_SPAN: (f32, f32) = (1.6, 3.5);
/// Where on the span the highlights rise, from nothing to the peak,
/// as a share of it: 0 is its foot, the median where the span is the
/// frame's own, and 1 its top. From under the median, so a region
/// there takes a fifth of the peak, where Lightroom's takes a tenth
/// or two of a stop (§143); full in the bright mid-tones.
const HIGHLIGHTS_RISE: (f32, f32) = (-0.3, 0.75);
/// Where it eases back, from the peak to a little past the frame's
/// top, and by how much of the peak, and the peak itself: Lightroom's
/// -100 pulls hardest in the bright mid-tones and gives the brightest
/// regions a half to two thirds of that (§146).
const HIGHLIGHTS_EASE: (f32, f32) = (0.75, 1.2);
const HIGHLIGHTS_EASE_DEPTH: f32 = 0.5;
const HIGHLIGHTS_PEAK: f32 = 0.42;

/// Where the highlights ramp sits in a frame, in stops over mid grey
/// as [`shape`] reads a region: the foot of its span and the span.
/// `range` is the frame's median and top in scene stops
/// ([`Guide::range`]), brought to the picture's exposure and contrast
/// as a region's reading is. The span hangs from the top, so a frame
/// whose range is held to [`HIGHLIGHTS_SPAN`] keeps the ramp on its
/// brightest regions.
pub fn highlights_span(range: [f32; 2], exposure: f32, contrast: f32) -> [f32; 2] {
    let contrast = contrast.max(MIN_CONTRAST);
    let top = contrast * (range[1] + exposure);
    let median = contrast * (range[0] + exposure);
    span_of(median, top)
}

/// The span of a frame whose median and top read `median` and `top`:
/// hung from the top, the width held to [`HIGHLIGHTS_SPAN`].
#[inline]
fn span_of(median: f32, top: f32) -> [f32; 2] {
    let width = (top - median).clamp(HIGHLIGHTS_SPAN.0, HIGHLIGHTS_SPAN.1);
    [top - width, width]
}

/// What a frame with headroom keeps over display white, as the
/// highlights slider's negative travel reaches it: a merge's
/// ([`Baseline::headroom`]). The highlights ramp alone takes about
/// 0.6 stops off a frame's top at -100, enough for a frame whose top
/// is its clip at display white and not for one whose top is three
/// stops over it. So on such a frame the negative travel first pulls
/// the top down, `share` of the way from where it reads to display
/// white, and the ramp then acts as on a frame with its top there: at
/// -100 the brightest region the frame keeps lands where the clip of
/// a frame with no headroom does.
///
/// The pull is a compression of the region readings in stops, from
/// a knee [`HIGHLIGHTS_SPAN`]'s least under display white, so what
/// reads further under white than that never moves: the median too,
/// unless it sits within 1.6 stops of white, and a median there is
/// pulled down with the rest. Over the knee it takes `share` of the
/// excess times `ramp(g - knee) / ramp(top - knee)`, where `ramp(u)` is
/// `u - KEPT_KNEE * (1 - e^(-u / KEPT_KNEE))`: a soft knee whose slope
/// rises from nothing to one, so the pulled reading's slope runs from
/// one at the knee down to `1 - share * excess / ramp(top - knee)`.
/// With the top `excess` over white that is never under
/// `1.1 / (excess + 1.1)`, over a fifth for a merge of four stops,
/// and a top further over (an excess held to the headroom) only
/// raises it.
/// Its slope never reaches zero, so it never turns the curve back,
/// and the highlights ramp after it, on a span of at least the least,
/// cannot either. In region readings, so what is inside a region keeps
/// its contrast and only the regions are brought together, as the
/// highlights ramp's own shift is.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Kept {
    /// The frame's median and top as a region reads them: stops over
    /// mid grey at the picture's exposure and contrast.
    median: f32,
    top: f32,
    /// Where the pull starts: [`HIGHLIGHTS_SPAN`]'s least under
    /// display white.
    knee: f32,
    /// What the full travel takes off the top: how far it reads over
    /// display white, at most the headroom at the picture's contrast.
    excess: f32,
}

impl Kept {
    /// A frame's kept range for its `range` ([`Guide::range`]) at the
    /// picture's `exposure` and `contrast`, as [`highlights_span`]
    /// places it, `headroom` stops of it kept over a display white
    /// `white_stops` over mid grey. Nothing for a frame with no
    /// headroom, or one whose top the exposure has already brought
    /// under display white.
    pub fn of(
        range: [f32; 2],
        exposure: f32,
        contrast: f32,
        headroom: f32,
        white_stops: f32,
    ) -> Option<Kept> {
        if headroom <= 0.0 {
            return None;
        }
        let contrast = contrast.max(MIN_CONTRAST);
        let top = contrast * (range[1] + exposure);
        let median = contrast * (range[0] + exposure);
        let excess = (top - white_stops).min(contrast * headroom);
        if excess <= 0.0 {
            return None;
        }
        let knee = white_stops - HIGHLIGHTS_SPAN.0;
        Some(Kept {
            median,
            top,
            knee,
            excess,
        })
    }

    /// The share of the pull a blended highlights asks for: its
    /// negative travel, held to the slider's
    /// ([`greycard_edit::kept::share`]).
    #[inline]
    fn share(highlights: f32) -> f32 {
        greycard_edit::kept::share(highlights)
    }

    /// A region reading `g` with `share` of the pull on it
    /// ([`greycard_edit::kept::pull`]).
    #[inline]
    fn pull(&self, g: f32, share: f32) -> f32 {
        greycard_edit::kept::pull(g, share, self.knee, self.top, self.excess)
    }

    /// The highlights span with `share` of the pull on the frame's
    /// median and top.
    #[inline]
    fn span(&self, share: f32) -> [f32; 2] {
        span_of(self.pull(self.median, share), self.pull(self.top, share))
    }
}

/// How much of the highlights slider a region takes, by where it sits
/// in the frame's span ([`highlights_span`]): rising over
/// [`HIGHLIGHTS_RISE`] to [`HIGHLIGHTS_PEAK`], then easing back by
/// [`HIGHLIGHTS_EASE_DEPTH`] of that over [`HIGHLIGHTS_EASE`] and
/// holding there. Placed by the frame's own range rather than in fixed stops
/// (§250, the question §146 left open): the same slider reaches the
/// mid-tones of a flat frame and the sky of a contrasty one, as
/// Lightroom's does. Its peak slope at the slider's limit is
/// `2 * 1.5 * 0.42 / 1.05 / span`, 0.75 at the least span, and
/// easing `2 * 1.5 * 0.42 * 0.5 / 0.45 / span`, 0.875.
fn highlights_weight(g: f32, span: [f32; 2]) -> f32 {
    let u = (g - span[0]) / span[1];
    HIGHLIGHTS_PEAK
        * smoothstep(HIGHLIGHTS_RISE.0, HIGHLIGHTS_RISE.1, u)
        * (1.0 - HIGHLIGHTS_EASE_DEPTH * smoothstep(HIGHLIGHTS_EASE.0, HIGHLIGHTS_EASE.1, u))
}

/// How much of the midtones slider the middle of the frame takes: a
/// slider of ±2 moves it 0.875 of a stop either way.
pub const MIDTONES_PEAK: f32 = 0.4375;
/// How far under the highlights span's foot the midtones bell is full,
/// in stops: half a stop, so it sits under the highlights ramp's rise
/// rather than on it.
pub const MIDTONES_UNDER_FOOT: f32 = 0.5;
/// How far the midtones bell reaches either way from where it is full,
/// in stops: to nothing 1.75 under, so what shadows owns three and a
/// half stops under grey on a typical frame is its own, and 1.75 over,
/// a stop and a quarter over the span's foot, so it is next to nothing
/// where the highlights ramp is strongest and nothing at the frame's
/// top, the span being never narrower than 1.6 stops. With
/// [`MIDTONES_PEAK`] it sets the bell's steepest slope at the slider's
/// limit, `1.5 * 2 * MIDTONES_PEAK / MIDTONES_REACH` or 0.75, so on its
/// own it never turns the curve back.
pub const MIDTONES_REACH: f32 = 1.75;
/// What the midtones that reaches [`midtones_weight`] is held to, once
/// a picture's and its masks' are summed: the slider's own limit, where
/// the bell's slope is the 0.75 above. Unheld, a mask at the limit over
/// a picture at it would double that and fold the curve.
pub const MIDTONES_LIMIT: f32 = 2.0;
/// What the shadows and the highlights that reach the region shifts
/// are held to, once summed as the midtones is ([`MIDTONES_LIMIT`]): the
/// sliders' own limit, where shadows' least slope is 0.14 and
/// highlights' 0.125. A mask at the limit over a picture at it would
/// take either under zero and fold the tones.
pub const SHADOWS_LIMIT: f32 = 2.0;
/// As [`SHADOWS_LIMIT`].
pub const HIGHLIGHTS_LIMIT: f32 = 2.0;

/// How much of the midtones slider a region takes, by where it sits
/// in the frame's span ([`highlights_span`]): a bell, full
/// [`MIDTONES_UNDER_FOOT`] under the span's foot (the frame's median
/// where the span is its own, the middle of the frame), falling by a
/// smoothstep to nothing [`MIDTONES_REACH`] either way. Placed by the
/// frame's range as highlights is, so it finds the middle of a low-key
/// frame and of a high-key one alike; the ends stay where they are,
/// black at black and the frame's top at its top. Where the highlights
/// ramp is strongest it is nothing, but for a four-hundredth of its
/// peak on the least span; where it is full, highlights takes at most a
/// sixteenth of its own, on the widest span.
///
/// Not exposure, which moves every tone alike; not contrast, a power
/// about mid grey that moves the two ends apart and holds the middle;
/// and not the curve's Lights and Darks, which act per pixel on the
/// encoded picture at fixed places on the output and so flatten or
/// steepen the texture they move. This moves the middle and holds the
/// ends, by region, so a region keeps its texture.
#[inline]
fn midtones_weight(g: f32, span: [f32; 2]) -> f32 {
    let d = g - (span[0] - MIDTONES_UNDER_FOOT);
    MIDTONES_PEAK * (1.0 - smoothstep(0.0, 1.0, d.abs() / MIDTONES_REACH))
}

/// Scene white, in stops over mid grey: where a channel at the
/// sensor's clip lands after the white balance and the matrix, on the
/// cameras measured (§19). Display white, where the shoulder reaches
/// one and the white point aims, is it with the baseline added.
const SCENE_WHITE_STOPS: f32 = 2.47;

/// How far the whites that reaches [`white_point`] may go either way.
///
/// The slider is ±2 (§98; ±1 under §85), and the value that arrives
/// is not the slider's: a local adjustment's whites is added to the
/// picture's in `finish_pixel_with`, so the global look at plus one
/// under two masks at plus one hands this a three. The exponent
/// `DISPLAY_WHITE_STOPS / (DISPLAY_WHITE_STOPS - whites)` has a pole at
/// display white itself — a white point asked to sit where the white
/// already is, which is a division by zero and, past it, a
/// negative exponent that turns the top of the scale over. Unheld, a
/// blended whites near the pole takes a pixel a few stops over grey
/// to an infinity in the shoulder, which quantizes to black.
///
/// So: the slider's own top, two stops, which is 1.27 short of the
/// pole, where the exponent is 2.6 — a luminance 1.27 stops over mid
/// grey is brought to white; and, the other way, short of where the
/// eased exponent's slope first reaches zero, which the monotonic
/// test's arithmetic puts at 0.407, an exponent a whites of -4.76
/// gives. Held at -3.5, where it is 0.48.
///
/// The display white is the frame's ([`White`]): a body with a lower
/// baseline than the default brings it, and the pole with it, nearer
/// grey: at a baseline `b` the slider's top is `0.47 + b` stops short
/// of the pole, 0.99 at the GFX 100S II's 0.52.
const WHITES_RANGE: (f32, f32) = (-3.5, 2.0);

/// How far short of the pole the whites is held, in stops, whatever
/// the display white: what a body at a baseline of zero would have
/// at the slider's top. A frame's own white ([`White::at`]) is never
/// that near, so there the hold is [`WHITES_RANGE`]'s alone; a
/// profile curve's ([`White::under`]) is where that curve reaches
/// one, which can be under the slider's top, and there this holds
/// the exponent to the one a whites this short of the pole gives.
const WHITES_POLE_GAP: f32 = SCENE_WHITE_STOPS - WHITES_RANGE.1;

/// Where the white point pivots, in stops over mid grey as [`shape`]
/// reads a region, held: the foot of the frame's span
/// ([`highlights_span`]): the frame's median where the span is its own,
/// brought to the picture's exposure and contrast, and hung from its
/// top as the highlights ramp is.
/// Never over mid grey, where the slider's range was chosen
/// against the pole (a pivot over grey brings the pole nearer), and
/// never more than two and a half stops under it, so a low-key frame's
/// whites stays off its shadows.
const WHITES_PIVOT: (f32, f32) = (-2.5, 0.0);
/// The highest the white point pivots on a film's print, in stops over
/// mid grey: a print has mid grey over mid grey, so its pivot can sit
/// there where a scene's cannot. At 0.8 Whites at its least has an
/// exponent of 0.414, still over the 0.407 that folds the curve
/// ([`WHITES_RANGE`]); a pivot any higher would come to it.
const PRINT_PIVOT_TOP: f32 = 0.8;

/// The white point's pivot for a frame's span: [`WHITES_PIVOT`] holds
/// its foot.
fn whites_pivot(span: [f32; 2]) -> f32 {
    span[0].clamp(WHITES_PIVOT.0, WHITES_PIVOT.1)
}

/// The whites control: a white point pivoted at the foot of the
/// frame's span (by [`whites_pivot`]: the median where the span is the
/// frame's own, under it on a frame narrower than the least span, over
/// it on one wider than the most; it was mid grey before, §250's next
/// step), before the shoulder. What follows says mid grey where the
/// pivot is grey; with the pivot `f` stops over it the stops are
/// counted from `f`, and the exponent is `(3.27 - f) / (3.27 - f -
/// whites)`, which over [`WHITES_PIVOT`] is never steeper than at grey,
/// so [`WHITES_RANGE`] still holds the pole off. On a film's print the
/// pivot may sit over grey, up to [`PRINT_PIVOT_TOP`], and the exponent
/// is steeper there: 5.3 at the slider's top against 2.6 at grey, with
/// [`WHITES_POLE_GAP`] holding the pole off. A luminance `whites` stops under display white, where the
/// raw clips and the shoulder reaches white (§145), is brought to
/// display white, and everything over mid grey with it, by a power
/// about mid grey on the luminance: nothing below mid grey, and above
/// it the stops over grey scaled by `3.27 / (3.27 - whites)` (§149).
/// So whites at minus one puts the clip a stop further out and
/// compresses the top three and a quarter stops evenly towards grey, which is highlight
/// compression with no halo because it is global; whites at plus one
/// clips a stop earlier and stretches the top. A zeroed edit is not
/// touched.
///
/// Not a stretch in linear light: pivoted at mid grey that leaves a
/// knee whose slope ratio is 0.45 at minus one, which shows on a
/// gradient crossing grey. The power's knee is 0.71 and is eased away:
/// the exponent runs from one at mid grey to its value a stop above,
/// by a smoothstep, so the curve is smooth through grey and exact from
/// a stop over it, which is everywhere the white point can be at the
/// slider's range. Monotonic while the exponent is over 0.41.
///
/// A gain on the luminance rather than a power per channel, as the
/// shifts are, so a color keeps its hue and its channel ratios.
///
/// The whites it is given is held to [`WHITES_RANGE`] first, because
/// the value that reaches it is not the slider's, and up only to
/// [`WHITES_POLE_GAP`] short of the pole, because the display white is
/// not always the frame's.
///
/// Display white is `white_stops` over mid grey: the frame's
/// ([`White`]).
#[inline]
fn white_point(c: [f32; 3], whites: f32, pivot: f32, white_stops: f32) -> [f32; 3] {
    if whites == 0.0 {
        return c;
    }
    let y = LUMA[0] * c[0] + LUMA[1] * c[1] + LUMA[2] * c[2];
    let u = (y.max(1e-12) / MID_GREY).log2() - pivot;
    if u <= 0.0 {
        return c;
    }
    let reach = white_stops - pivot;
    let top = (reach - WHITES_POLE_GAP).clamp(0.0, WHITES_RANGE.1);
    // `max` and `min`, not `clamp`: `top` is never under the floor, and
    // a NaN in it, from a NaN white or pivot, holds the whites at the floor alone
    // where `clamp` would panic.
    let w = whites.max(WHITES_RANGE.0).min(top);
    let p = reach / (reach - w);
    let p = 1.0 + (p - 1.0) * smoothstep(0.0, 1.0, u);
    let gain = 2f32.powf(u * (p - 1.0));
    c.map(|v| v * gain)
}

/// The edit's shape of the scene before the curve: contrast about mid
/// grey per channel, then the exposure shifts by region, then the
/// white point, then the black point. Never negative on the way out,
/// since the curve is only meant for a positive scene.
///
/// `guide` is the tone equalizer's read of the region this pixel sits
/// in, in stops over mid grey and already brought to this pixel's
/// exposure and contrast; the pixel's own luminance stands in where
/// there is none (`finish_pixel_with` says where that is). Reading a
/// smoothed luminance is the whole difference: within a region the
/// shift is one constant, so a gain is all it is and the texture keeps
/// every bit of its contrast, where a shift by the pixel's own
/// luminance flattens what it touches.
///
/// The white point pivots at the foot of the frame's span, as the
/// highlights ramp is placed by the frame's range (§250), and comes
/// after it, on the pixel's own luminance.
///
/// Shadows first, then midtones on the region where shadows put it,
/// then highlights on where midtones put it: each on its own never
/// turns the curve back, and one after the other neither can the
/// three, wherever the frame's range has put the highlights ramp and
/// the midtones bell (§250). Added side by side, as §98 had them, that
/// held only while the ramps were fixed.
#[inline]
#[cfg(test)]
fn shape(c: [f32; 3], t: &greycard_edit::Tone, guide: Option<f32>, span: [f32; 2]) -> [f32; 3] {
    shape_at(c, t, guide, span, None, DISPLAY_WHITE_STOPS)
}

/// [`shape`] with its white point aiming at a display white
/// `white_stops` over mid grey: a [`White`]'s.
#[inline]
#[cfg(test)]
fn shape_at(
    c: [f32; 3],
    t: &greycard_edit::Tone,
    guide: Option<f32>,
    span: [f32; 2],
    kept: Option<Kept>,
    white_stops: f32,
) -> [f32; 3] {
    shape_rolled(c, t, guide, span, kept, white_stops, true)
}

/// [`shape_at`], its roll over white taken or not: not, it is the white
/// point alone, as 0.12 had it, which the tests hold the roll against.
#[inline]
#[cfg(test)]
fn shape_rolled(
    c: [f32; 3],
    t: &greycard_edit::Tone,
    guide: Option<f32>,
    span: [f32; 2],
    kept: Option<Kept>,
    white_stops: f32,
    roll: bool,
) -> [f32; 3] {
    let pivot = whites_pivot(span);
    shape_pivoted(c, t, guide, span, pivot, kept, white_stops, roll)
}

/// The shape itself ([`shape`]), its white point pivoted at `pivot`
/// ([`Source::whites_pivot`]).
// One pixel's own inputs, in the hot loop.
#[inline]
#[allow(clippy::too_many_arguments)]
fn shape_pivoted(
    c: [f32; 3],
    t: &greycard_edit::Tone,
    guide: Option<f32>,
    span: [f32; 2],
    pivot: f32,
    kept: Option<Kept>,
    white_stops: f32,
    roll: bool,
) -> [f32; 3] {
    // A contrast of one is the power that gives each channel back.
    let c = if t.contrast == 1.0 {
        c.map(|v| MID_GREY * (v.max(0.0) / MID_GREY))
    } else {
        c.map(|v| MID_GREY * (v.max(0.0) / MID_GREY).powf(t.contrast))
    };
    // With no shift set the region's gain is one, but for what is not
    // finite, which goes the long way.
    let still = t.shadows == 0.0 && t.midtones == 0.0 && t.highlights == 0.0;
    let mut read = c.iter().chain(&span).chain(&guide);
    if still && read.all(|v| v.is_finite()) {
        return ends(c, t, pivot, white_stops, roll);
    }
    let g = guide.unwrap_or_else(|| {
        let y = LUMA[0] * c[0] + LUMA[1] * c[1] + LUMA[2] * c[2];
        (y.max(1e-6) / MID_GREY).log2()
    });
    let lifted = g + t.shadows.clamp(-SHADOWS_LIMIT, SHADOWS_LIMIT)
        * (1.0 - smoothstep(SHADOWS_RAMP.0, SHADOWS_RAMP.1, g));
    // The middle on the frame's own span, as the whites' pivot is.
    let lifted = if t.midtones == 0.0 {
        lifted
    } else {
        lifted + t.midtones.clamp(-MIDTONES_LIMIT, MIDTONES_LIMIT) * midtones_weight(lifted, span)
    };
    // A frame with headroom: the negative travel pulls its kept range
    // under display white first, the ramp then on its span as pulled.
    // The whites keeps its pivot on the span as the frame has it.
    let highlights = t.highlights.clamp(-HIGHLIGHTS_LIMIT, HIGHLIGHTS_LIMIT);
    let (read, ramp_span) = match kept {
        Some(k) if highlights < 0.0 => {
            let share = Kept::share(highlights);
            (k.pull(lifted, share), k.span(share))
        }
        _ => (lifted, span),
    };
    let shifted = read + highlights * highlights_weight(read, ramp_span);
    let gain = 2f32.powf(shifted - g);
    ends(c.map(|v| v * gain), t, pivot, white_stops, roll)
}

/// The white point, its roll, and the black point: what [`shape`] does
/// after the regions.
#[inline]
fn ends(
    c: [f32; 3],
    t: &greycard_edit::Tone,
    pivot: f32,
    white_stops: f32,
    roll: bool,
) -> [f32; 3] {
    let pointed = white_point(c, t.whites, pivot, white_stops);
    let rolled = if roll {
        whites_roll(pointed, t.whites, white_stops)
    } else {
        pointed
    };
    black_point(rolled, t.blacks)
}

/// Whites down's reach over display white (issue 132): after the white
/// point, what it leaves over white is rolled under it, in order, by
/// [`greycard_edit::auto::whites_roll_pull`] on the pixel's brightest
/// channel, its stops from display white. The roll takes nothing from
/// a channel more than [`greycard_edit::auto::WHITES_ROLL_SOFT`] under
/// its knee, so what lands there is the white point's to the bit; over
/// the knee it has a slope of [`greycard_edit::auto::WHITES_ROLL_SLOPE`]
/// up to the reach, which lands on white. The knee sits under white,
/// a quarter of the reach: that band is the room the lights come into,
/// so it darkens what sits there on any frame, lights or none. A grey
/// 0.12 showed at 254 comes out 0.13, 0.48, 1.8, 5, and 10.9 levels
/// darker at Whites -0.25, -0.5, -1, -2, and -3.5 (Channels; AgX 0.64,
/// 1.6, 4.2, 9.4, and 17.8), and the band starts where 0.12 showed 253,
/// 252, 250, 246, and 237 (AgX 251, 250, 246, 239, and 228). One gain
/// on all three
/// channels, so the hue holds. Whites at zero and up is the white point
/// alone. The whites is held to [`WHITES_RANGE`] as the white point
/// holds it.
#[inline]
fn whites_roll(c: [f32; 3], whites: f32, white_stops: f32) -> [f32; 3] {
    if whites >= 0.0 {
        return c;
    }
    let n = c[0].max(c[1]).max(c[2]);
    let t = (n.max(1e-12) / MID_GREY).log2() - white_stops;
    let pull = greycard_edit::auto::whites_roll_pull(t, -whites.max(WHITES_RANGE.0));
    if pull == 0.0 {
        return c;
    }
    let gain = 2f32.powf(-pull);
    c.map(|v| v * gain)
}

/// The least the contrast summed over a pixel's looks may come to.
/// Each slider stops at 0.5, but a mask adds its excess over one, so
/// two stacked flattenings reach zero and three go under it: a power
/// of zero takes black to mid grey (0^0 is 1 here and undefined in
/// the shader), and a negative one turns the scene over. Neither is a
/// meaning on offer; two stacked flattenings cannot flatten past this.
/// The shader's `MIN_CONTRAST` is this.
const MIN_CONTRAST: f32 = 0.05;

/// The top of the blacks slider, where [`BLACKS_LIFT`] is reached.
const BLACKS_TOP: f32 = 0.3;
/// Stops a lift at the top of the slider gives the deep shadows, and
/// where it fades, in stops over mid grey: full at and under the
/// ramp's foot, nothing from its head. Measured against Lightroom's
/// +100 on a low-key frame (§144), which lifts the deep shadows about
/// 1.1 stops, the lower mid-tones about 0.6 and nothing a stop and a
/// half over grey. A peak slope of `1.5 * 1.2 / 6.5`, 0.28, so it
/// never turns the curve back.
const BLACKS_LIFT: f32 = 1.2;
const BLACKS_RAMP: (f32, f32) = (-5.0, 1.5);

/// The black point. Crushing, `blacks` under zero, puts `-blacks` of
/// mid grey at zero and holds scene white: an offset and a scale.
/// Lifting is not the same offset the other way, which adds a fixed
/// amount of light to every pixel and over a dark picture is a grey
/// veil (§143). It is a toe instead, a gain on the luminance that is
/// full in the deep shadows and fades out through the mid-tones, so
/// the shadows open, the blacks keep their shape and a color keeps
/// its hue.
#[inline]
fn black_point(c: [f32; 3], blacks: f32) -> [f32; 3] {
    if blacks <= 0.0 {
        let black = -blacks * MID_GREY;
        return c.map(|v| ((v - black) / (1.0 - black)).max(0.0));
    }
    let y = LUMA[0] * c[0] + LUMA[1] * c[1] + LUMA[2] * c[2];
    let u = (y.max(1e-9) / MID_GREY).log2();
    let fade = 1.0 - smoothstep(BLACKS_RAMP.0, BLACKS_RAMP.1, u);
    let gain = 2f32.powf(BLACKS_LIFT * blacks / BLACKS_TOP * fade);
    c.map(|v| v.max(0.0) * gain)
}

fn smoothstep(e0: f32, e1: f32, x: f32) -> f32 {
    let t = ((x - e0) / (e1 - e0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Where the display curve reaches white, in stops over mid grey: the
/// sensor's clip, scene white, where the default baseline puts it. A
/// channel the raw clipped shows as white, as a camera's JPEG and
/// Lightroom show it, and not as the pale grey Narkowicz's fit gives
/// it (§145). A body with a baseline of its own has its own
/// ([`White`]).
const DISPLAY_WHITE_STOPS: f32 = SCENE_WHITE_STOPS + BASELINE_EXPOSURE;
/// `MID_GREY * 2^DISPLAY_WHITE_STOPS`, and the gain that takes the fit
/// there to one. Constants because `powf` is not `const`; a test holds
/// them to what they name.
pub(crate) const DISPLAY_WHITE: f32 = 1.736_363;
const SHOULDER_GAIN: f32 = 1.114_332;

/// The display curve's white for the stops a frame renders at: where
/// the sensor's clip lands once the frame's baseline is on it, so a
/// channel the raw clipped is white whatever its body's baseline. In
/// stops over mid grey (where the shoulder reaches one and the white
/// point aims), as scene light, and the gain that takes the fit there
/// to one; and AgX with its white relative exposure fitted to it.
///
/// At [`BASELINE_EXPOSURE`] it is the constants above, to the bit, so a
/// body with the default baseline, and an older edit that keeps it,
/// renders as it did before the bodies had their own.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct White {
    pub stops: f32,
    pub white: f32,
    pub gain: f32,
    pub agx: &'static crate::agx::Agx,
}

impl White {
    /// The default baseline's white.
    pub fn default_white() -> White {
        White {
            stops: DISPLAY_WHITE_STOPS,
            white: DISPLAY_WHITE,
            gain: SHOULDER_GAIN,
            agx: crate::agx::punchy(),
        }
    }

    /// The white for a raw brightened by `baseline` stops. Made once a
    /// value for the process (AgX's fit is a bisection) and held a
    /// value a thread, since the finish asks it of every pixel.
    pub fn at(baseline: f32) -> White {
        if baseline == BASELINE_EXPOSURE {
            return White::default_white();
        }
        thread_local! {
            static LAST: std::cell::Cell<Option<(u32, White)>> =
                const { std::cell::Cell::new(None) };
        }
        let key = baseline.to_bits();
        if let Some((k, w)) = LAST.with(|l| l.get())
            && k == key
        {
            return w;
        }
        static MADE: std::sync::Mutex<Vec<(u32, White)>> = std::sync::Mutex::new(Vec::new());
        let mut made = MADE.lock().unwrap_or_else(|e| e.into_inner());
        let w = match made.iter().find(|(k, _)| *k == key) {
            Some((_, w)) => *w,
            None => {
                let stops = SCENE_WHITE_STOPS + baseline;
                let white = MID_GREY * 2f32.powf(stops);
                let w = White {
                    stops,
                    white,
                    gain: 1.0 / aces(white),
                    agx: crate::agx::punchy_at(white),
                };
                made.push((key, w));
                w
            }
        };
        LAST.with(|l| l.set(Some((key, w))));
        w
    }

    /// This white with the stops the Whites aim at and a merge's pull is
    /// placed under moved to where `profile`'s curve reaches one, when
    /// it renders in the display curve's place.
    #[inline]
    pub fn under(self, profile: Option<&ProfileTone>) -> White {
        match profile {
            Some(p) => White {
                stops: p.white_stops(),
                ..self
            },
            None => self,
        }
    }

    /// The white a frame of `source` renders at under `light` (the
    /// picture's): the default's for a picture, whose curve is a clip
    /// and whose white point aims where it always has.
    pub fn of(source: Source, light: &Light) -> White {
        match source {
            Source::Scene(_) => White::at(source.white_baseline(light)),
            Source::Display | Source::Film(_) => White::default_white(),
        }
    }
}

/// Narkowicz's fit of the ACES output transform.
fn aces(x: f32) -> f32 {
    (x * (2.51 * x + 0.03)) / (x * (2.43 * x + 0.59) + 0.14)
}

/// The display curve, per channel: Narkowicz's fit of the ACES output
/// transform up to mid grey, untouched, and over it a gain eased in by
/// a smoothstep in stops until it is [`SHOULDER_GAIN`] at
/// [`DISPLAY_WHITE`], where the fit reaches exactly one; clipped past
/// it. The fit alone reaches one only 5.3 stops over grey, two stops
/// past anything the sensor records, so the top of every picture sat
/// at 0.9 of white. Both factors rise, so the curve does; the slope it
/// meets white with is the fit's there, a tenth of a display stop per
/// scene stop, so the clip is a soft corner.
pub(crate) fn tone(x: f32) -> f32 {
    tone_at(x, DISPLAY_WHITE_STOPS, DISPLAY_WHITE, SHOULDER_GAIN)
}

/// [`tone`] reaching one at `white` (`stops` over mid grey), its gain
/// there `gain`: a [`White`]'s.
#[inline]
pub(crate) fn tone_at(x: f32, stops: f32, white: f32, gain: f32) -> f32 {
    if x <= MID_GREY {
        return aces(x).max(0.0);
    }
    if x >= white {
        return 1.0;
    }
    let u = (x / MID_GREY).log2();
    let gain = 1.0 + (gain - 1.0) * smoothstep(0.0, stops, u);
    (aces(x) * gain).min(1.0)
}

pub fn encode(v: f32) -> f32 {
    if v <= 0.0031308 {
        12.92 * v
    } else {
        1.055 * v.powf(1.0 / 2.4) - 0.055
    }
}

pub(crate) fn decode(v: f32) -> f32 {
    if v <= 0.04045 {
        v / 12.92
    } else {
        ((v + 0.055) / 1.055).powf(2.4)
    }
}

/// The encoded luminance of an encoded working-space pixel, as
/// [`pick`] reads `luma` off its pixel: where the master curve reads
/// it.
pub fn encoded_luma(encoded: [f32; 3]) -> f32 {
    let c = encoded.map(|v| decode(v.clamp(0.0, 1.0)));
    encode((LUMA[0] * c[0] + LUMA[1] * c[1] + LUMA[2] * c[2]).clamp(0.0, 1.0))
}

/// Whether some mask acts on the grain, over a picture whose acting
/// Amount is `picture` ([`Baked::grain`] on the global look): one that
/// reaches somewhere at some opacity with an Amount of its own, which
/// over the picture's grain may be either way and over none must add,
/// since a take from nothing is nothing. The one rule both for drawing
/// the field for the masks alone ([`grain_drawn`]) and for reading each
/// pixel's factor ([`grain_share`]): false wherever no mask can change
/// a pixel's grain, so the finish does no share work there.
pub fn masks_act_on_grain(picture: f32, locals: &[Local]) -> bool {
    locals.iter().any(|l| {
        l.enabled
            && l.opacity > 0.0
            && if picture > 0.0 {
                l.baked.grain != 0.0
            } else {
                l.baked.grain > 0.0
            }
    })
}

/// The picture's own grain under `source`: switched off on a film's
/// print whose film lays its own grain on ([`Source::Film`],
/// `Edit::film`'s Grain), which stands in for ours (§878); else the
/// edit's. A mask's Grain is its own and stays.
pub fn picture_grain(edit: &Edit, source: Source) -> Grain {
    film_grain(edit.grain, source, edit.film.grain_laid())
}

/// [`picture_grain`] of `grain`, `laid` what the film lays of its own:
/// the color of it nothing to a print of one color.
pub fn film_grain(grain: Grain, source: Source, laid: GrainLaid) -> Grain {
    if let Source::Film(print) = source
        && (laid.brightness || laid.color && !print.one_color)
    {
        Grain {
            enabled: false,
            ..grain
        }
    } else {
        grain
    }
}

/// The grain the frame's one field is drawn at and the picture's acting
/// Amount ([`greycard_edit::Grain::drawn`]), where `locals` is what the
/// finish is handed: with the picture's at none, drawn for the masks
/// when one acts on it ([`masks_act_on_grain`]).
pub fn grain_drawn(grain: &Grain, locals: &[Local]) -> Option<(Grain, f32)> {
    grain.drawn(masks_act_on_grain(grain.acting(), locals))
}

/// A pixel's factor on the drawn grain: the masks' Amounts there, each
/// by its weight, summed and through the detail's threshold
/// ([`crate::detail::soft`]) as a mask's Sharpen share is, added to the
/// picture's ([`Baked::grain`] on the global look) by
/// [`greycard_edit::grain::scale`]. The shader's `grain_share` is the
/// same arithmetic.
#[inline]
pub fn grain_share(global: &Baked, on: &[(&Baked, f32)]) -> f32 {
    let mut k = 0.0f32;
    for (b, w) in on {
        if b.grain != 0.0 {
            k += w * b.grain;
        }
    }
    greycard_edit::grain::scale(global.grain, crate::detail::soft(k))
}

/// The drawn grain at a pixel scaled by its factor ([`grain_share`]):
/// as it was at a share of one, to the bit; none at none.
#[inline]
pub fn grain_scaled(noise: Option<[f32; 3]>, share: f32) -> Option<[f32; 3]> {
    match noise {
        Some(n) if share == 1.0 => Some(n),
        Some(n) if share > 0.0 => Some(n.map(|v| v * share)),
        _ => None,
    }
}

/// The whole image through `to_out`, each encoded value through
/// `quantize`, interleaved. `position` gives a pixel's place in the
/// masks' units (the developed picture's width), through whatever
/// geometry the image has been through; `frame` the vignette's
/// exposure in stops and the grain at a pixel of the image.
///
/// `guide` is the tone equalizer's plane, made from the developed
/// picture before its geometry (`guide_plane`), so it is read through
/// `position` too and a crop, a turn or a resize all find the same
/// region they would in the viewport; `source` is that picture's width
/// in pixels, which is what `position`'s units are.
///
/// `sampled` is the picture the range masks read ([`sample`]) when it
/// is not `image`: the one from before the Detail section, or an
/// export's from before its output sharpen, the same size. The mixer
/// reads `image`.
///
/// `detail` is the develop's bands for the masks' Detail
/// ([`crate::detail::DetailPlanes`]) brought into the frame with the
/// picture, by the same geometry and resize, so a pixel's bands are at
/// that pixel of it: texture, clarity, haze, and structure, the size of
/// `image`.
///
/// The image at the full-size develop's scale: [`finish_reaching`] of
/// one that is not.
// The picture, the looks, the pixel maps, and the output: each its own.
#[allow(clippy::too_many_arguments)]
pub fn finish_with<T: Copy + Default + Send>(
    image: &WorkingImage,
    sampled: Option<&WorkingImage>,
    global: &Baked,
    locals: &[Local],
    position: impl Fn(usize, usize) -> (f32, f32) + Sync,
    frame: impl Fn(usize, usize) -> (f32, Option<[f32; 3]>) + Sync,
    guide: Option<(&Guide, f32)>,
    detail: Option<(&crate::detail::BandImages, &DetailMeta)>,
    look: Option<&lut::Look>,
    to_out: &[[f32; 3]; 3],
    quantize: impl Fn(f32) -> T + Sync,
) -> Vec<T> {
    finish_reaching(
        image, 1.0, sampled, global, locals, position, frame, guide, detail, look, to_out, quantize,
    )
}

/// [`finish_with`] of an image `reach` of its pixels to a pixel of the
/// full-size develop, as a resized export is: the mean a color
/// window and the mixer read a hue from spans the same part of the
/// scene as in the viewport ([`local_ab_at`]). The output sharpen is
/// not scaled by it: its radius is in this image's own pixels.
// The picture, the looks, the pixel maps, and the output: each its own.
#[allow(clippy::too_many_arguments)]
pub fn finish_reaching<T: Copy + Default + Send>(
    image: &WorkingImage,
    reach: f32,
    sampled: Option<&WorkingImage>,
    global: &Baked,
    locals: &[Local],
    position: impl Fn(usize, usize) -> (f32, f32) + Sync,
    frame: impl Fn(usize, usize) -> (f32, Option<[f32; 3]>) + Sync,
    guide: Option<(&Guide, f32)>,
    detail: Option<(&crate::detail::BandImages, &DetailMeta)>,
    look: Option<&lut::Look>,
    to_out: &[[f32; 3]; 3],
    quantize: impl Fn(f32) -> T + Sync,
) -> Vec<T> {
    finish_encoded(
        image,
        reach,
        sampled,
        global,
        locals,
        position,
        frame,
        guide,
        detail,
        look,
        to_out,
        |px, _, _| px.map(&quantize),
    )
}

/// [`finish_reaching`] with each output pixel, three channels under
/// the sRGB curve, encoded whole into `N` samples by `encode`: what a
/// grey export reduces to one channel at once, so no more than its
/// samples are ever held of the frame. `encode` is handed the pixel's
/// place, column and row, which an 8-bit export's dither is drawn by
/// ([`crate::export::dithered`]).
// The picture, the looks, the pixel maps, and the output: each its own.
#[allow(clippy::too_many_arguments)]
pub fn finish_encoded<T: Copy + Default + Send, const N: usize>(
    image: &WorkingImage,
    reach: f32,
    sampled: Option<&WorkingImage>,
    global: &Baked,
    locals: &[Local],
    position: impl Fn(usize, usize) -> (f32, f32) + Sync,
    frame: impl Fn(usize, usize) -> (f32, Option<[f32; 3]>) + Sync,
    guide: Option<(&Guide, f32)>,
    detail: Option<(&crate::detail::BandImages, &DetailMeta)>,
    look: Option<&lut::Look>,
    to_out: &[[f32; 3]; 3],
    encode: impl Fn([f32; 3], usize, usize) -> [T; N] + Sync,
) -> Vec<T> {
    finish_in_bands(
        SHARPEN_BAND,
        image,
        reach,
        sampled,
        global,
        locals,
        position,
        frame,
        guide,
        detail,
        look,
        to_out,
        encode,
    )
}

/// The rows of a band the output sharpen holds at the look table at a
/// time: on a 45 MP frame, 8256 pixels wide, 25 MB of color, where
/// the whole frame was a gigabyte; the band's reach above and below
/// (nine rows at most) made twice, 7% more.
const SHARPEN_BAND: usize = 256;

/// Whether a pixel's finish reads the mean the mixer and the black and
/// white take a hue from: only where one of them acts. The mixer is on
/// by default and moves nothing until a band is set.
fn reads_mean(global: &Baked, locals: &[Local]) -> bool {
    !global.mixer.is_identity()
        || global.bw.enabled
        || locals
            .iter()
            .any(|l| l.enabled && !l.baked.mixer.is_identity())
}

/// [`finish_reaching`], the output sharpen held `band` rows at a time.
#[allow(clippy::too_many_arguments)]
fn finish_in_bands<'l, T: Copy + Default + Send, const N: usize>(
    band: usize,
    image: &WorkingImage,
    reach: f32,
    sampled: Option<&WorkingImage>,
    global: &Baked,
    locals: &'l [Local],
    position: impl Fn(usize, usize) -> (f32, f32) + Sync,
    frame: impl Fn(usize, usize) -> (f32, Option<[f32; 3]>) + Sync,
    guide: Option<(&Guide, f32)>,
    detail: Option<(&crate::detail::BandImages, &DetailMeta)>,
    look: Option<&lut::Look>,
    to_out: &[[f32; 3]; 3],
    encode: impl Fn([f32; 3], usize, usize) -> [T; N] + Sync,
) -> Vec<T> {
    // The rows below would stop where the pixels do and leave the rest
    // black.
    assert!(
        image.data.len() >= image.width * image.height * 3,
        "a picture short of its pixels"
    );
    // The shader reads MAX_LOCALS masks at most: the plan and each
    // pixel's amounts take the same, or the CPU and the GPU would
    // diverge past sixteen.
    let locals = &locals[..locals.len().min(MAX_LOCALS)];
    // The black and white's wider mean only when it acts.
    let reference = reads_mean(global, locals).then(|| {
        let (w, h) = (image.width, image.height);
        let lab = pixel_lab(image);
        let local = box_ab(&lab, w, h, reach);
        let wide = global
            .bw
            .enabled
            .then(|| wide_lab(&lab, &local, w, h, reach));
        (local, wide)
    });
    let (reference, wide) = match reference {
        Some((local, wide)) => (Some(local), wide),
        None => (None, None),
    };
    // The range masks' sample, at the global exposure alone, and the
    // same mean of their picture only when a color window reads it:
    // the mixer's when that is the same picture.
    let reads = locals.iter().any(Local::reads_picture);
    let source = sampled.filter(|s| s.width == image.width && s.height == image.height);
    let mean = locals
        .iter()
        .any(Local::reads_color)
        .then(|| match (&reference, source) {
            (Some(_), None) => None,
            _ => Some(local_ab_at(source.unwrap_or(image), reach)),
        });
    let exposure = global.light.exposure;
    // The bands only where a local puts some on, and only of the
    // picture's own size.
    let detail = detail
        .filter(|_| {
            locals
                .iter()
                .any(|l| l.enabled && l.baked.detail != [0.0; 5])
        })
        .filter(|(d, _)| {
            crate::detail::fits(
                (d.width(), d.height()),
                image.width,
                image.height,
                "the finish",
            )
        });
    // Whether a local changes the grain where it reaches, which then
    // reads each pixel's factor from the masks' weights there
    // ([`grain_share`]): the rule the frame's field is drawn by.
    let grain_shared = masks_act_on_grain(global.grain, locals);
    // The same at every pixel: the frame's own values and the output's
    // gamut op.
    let placed = Placed::of(global, guide.map(|(plane, _)| plane.range));
    let op = crate::gamut::op_for(to_out, gamut_params(global.source));
    // A pixel up to the look table, display-referred in the working
    // space; the grain to lay over it at the output, as drawn; and its
    // factor on that grain, one where no mask acts on it.
    let display_at = |x: usize,
                      y: usize,
                      px: &[f32; 3],
                      on: &mut Vec<(&'l Baked, f32)>|
     -> ([f32; 3], Option<[f32; 3]>, f32) {
        on.clear();
        let mut g = None;
        let i = y * image.width + x;
        let ab = reference.as_ref().map(|r| Reference {
            mean: r[i],
            wide: wide.as_ref().map(|w| w[i]),
        });
        if !locals.is_empty() || guide.is_some() {
            let (u, v) = position(x, y);
            let s = reads.then(|| {
                let px = source.map_or(*px, |s| s.pixel(x, y));
                let mean_ab = match &mean {
                    Some(Some(m)) => Some(m[i]),
                    Some(None) => ab.map(|r| r.mean),
                    None => None,
                };
                sample(px, mean_ab, exposure)
            });
            for local in locals.iter().filter(|l| l.enabled) {
                // Scaled by its Opacity: a mask at half puts its look on
                // as its feather's half-way does.
                let w = local.weight_sampled(u, v, s) * local.opacity;
                if w > 0.0 {
                    on.push((&local.baked, w));
                }
            }
            g = guide.map(|(plane, sw)| {
                let own = guide_luminance(*px);
                plane.at(u * sw, v * sw, own)
            });
        }
        let (stops, grain) = frame(x, y);
        let share = if grain_shared {
            grain_share(global, on)
        } else {
            1.0
        };
        let bands = detail.map(|(d, meta)| (d.at(x, y), meta));
        (
            finish_pixel_placed(*px, global, &placed, on, stops, ab, g, bands, look),
            grain,
            share,
        )
    };
    let w = image.width;
    let mut out = vec![T::default(); w * image.height * N];
    // The picture's sharpen and the masks' shares of it, their terms,
    // and whether a mask's share makes each pixel's amounts its own.
    // Held at zero under AgX's rail, as before the gamut op.
    match crate::output_sharpen::Plan::finishing(&global.output_sharpen, locals)
        .map(|p| p.holding(global.agx_railed()))
    {
        // One pass, each pixel to its output at once.
        None => out
            .par_chunks_mut(w * N)
            .zip(image.data.par_chunks(w * 3))
            .enumerate()
            .for_each(|(y, (row_out, row_in))| {
                let mut on = Vec::with_capacity(locals.len());
                for (x, (o, px)) in row_out
                    .as_chunks_mut::<N>()
                    .0
                    .iter_mut()
                    .zip(row_in.as_chunks::<3>().0)
                    .enumerate()
                {
                    let (c, grain, share) = display_at(x, y, px, &mut on);
                    let grain = if grain_shared {
                        grain_scaled(grain, share)
                    } else {
                        grain
                    };
                    let e = finish_pixel_through(c, global, op.as_ref(), grain, to_out);
                    *o = encode(e, x, y);
                }
            }),
        // A band of rows at a time to the look table, with the rows its
        // blur reads above and below, since the sharpen reads each
        // pixel's neighbors there; then the band to the output, its
        // grain drawn again. Only a band is ever held, and a band comes
        // out as the same rows of the whole frame would.
        Some(plan) => {
            let h = image.height;
            let reach_rows = plan.reach();
            let (shared, terms) = (plan.shared, plan.terms());
            for y0 in (0..h).step_by(band.max(1)) {
                let count = band.max(1).min(h - y0);
                let lo = y0.saturating_sub(reach_rows);
                let hi = (y0 + count + reach_rows).min(h);
                let mut held = vec![[0.0f32; 3]; w * (hi - lo)];
                // Each pixel's amounts, only where a mask puts a share on:
                // the picture's and the shares under the masks' weights,
                // a term's each.
                let mut amounts = vec![0.0f32; if shared { w * (hi - lo) * terms } else { 0 }];
                // Each pixel's share of the grain, only where a local
                // scales it, for the output pass, which reads no mask.
                let mut shares = vec![1.0f32; if grain_shared { w * (hi - lo) } else { 0 }];
                let row = |r: usize,
                           row_held: &mut [[f32; 3]],
                           row_in: &[f32],
                           amounts: Option<&mut [f32]>,
                           shares: Option<&mut [f32]>| {
                    let mut on = Vec::with_capacity(locals.len());
                    let mut amounts = amounts;
                    let mut shares = shares;
                    for (x, (o, px)) in row_held
                        .iter_mut()
                        .zip(row_in.as_chunks::<3>().0)
                        .enumerate()
                    {
                        let (c, _, share) = display_at(x, lo + r, px, &mut on);
                        *o = c;
                        if let Some(a) = amounts.as_deref_mut() {
                            plan.amounts_at(&on, &mut a[x * terms..(x + 1) * terms]);
                        }
                        if let Some(s) = shares.as_deref_mut() {
                            s[x] = share;
                        }
                    }
                };
                let rows_in = image.data[lo * w * 3..hi * w * 3].par_chunks(w * 3);
                // Each read only where it is made, and so not empty.
                let row_amounts = amounts.par_chunks_mut((w * terms).max(1));
                let row_shares = shares.par_chunks_mut(w.max(1));
                if shared && grain_shared {
                    held.par_chunks_mut(w)
                        .zip(row_amounts)
                        .zip(row_shares)
                        .zip(rows_in)
                        .enumerate()
                        .for_each(|(r, (((h, a), g), i))| row(r, h, i, Some(a), Some(g)));
                } else if shared {
                    held.par_chunks_mut(w)
                        .zip(row_amounts)
                        .zip(rows_in)
                        .enumerate()
                        .for_each(|(r, ((h, a), i))| row(r, h, i, Some(a), None));
                } else if grain_shared {
                    held.par_chunks_mut(w)
                        .zip(row_shares)
                        .zip(rows_in)
                        .enumerate()
                        .for_each(|(r, ((h, g), i))| row(r, h, i, None, Some(g)));
                } else {
                    held.par_chunks_mut(w)
                        .zip(rows_in)
                        .enumerate()
                        .for_each(|(r, (h, i))| row(r, h, i, None, None));
                }
                let band_amounts =
                    shared.then(|| &amounts[(y0 - lo) * w * terms..(y0 - lo + count) * w * terms]);
                let sharpened = crate::output_sharpen::sharpen_plan_rows(
                    &held,
                    w,
                    hi - lo,
                    y0 - lo,
                    count,
                    &plan,
                    band_amounts,
                );
                drop(held);
                out[y0 * w * N..(y0 + count) * w * N]
                    .par_chunks_mut(w * N)
                    .zip(sharpened.par_chunks(w))
                    .enumerate()
                    .for_each(|(r, (row_out, row))| {
                        for (x, (o, c)) in row_out
                            .as_chunks_mut::<N>()
                            .0
                            .iter_mut()
                            .zip(row)
                            .enumerate()
                        {
                            let mut grain = frame(x, y0 + r).1;
                            if grain_shared {
                                grain = grain_scaled(grain, shares[(y0 - lo + r) * w + x]);
                            }
                            let e = finish_pixel_through(*c, global, op.as_ref(), grain, to_out);
                            *o = encode(e, x, y0 + r);
                        }
                    });
            }
        }
    }
    out
}

/// The parts of `edit` the viewport cannot show over `shown`'s
/// develop: everything the engine does, less the white balance,
/// which the shader previews. The demosaic is compared as it runs on
/// a frame of `mosaic`: two choices that resolve to one method are
/// the same picture.
pub fn not_previewed(
    edit: &Edit,
    shown: &Edit,
    mosaic: Option<greycard_core::raw::Mosaic>,
) -> Vec<&'static str> {
    let mut out = Vec::new();
    if edit.noise != shown.noise {
        out.push("denoise");
    }
    let runs = |e: &Edit| mosaic.map_or(e.demosaic, |m| e.demosaic.resolve(m));
    if runs(edit) != runs(shown) {
        out.push("demosaic");
    }
    if edit.camera != shown.camera {
        out.push("camera profile");
    }
    if edit.lens != shown.lens {
        out.push("lens correction");
    }
    if edit.retouch != shown.retouch {
        out.push("retouch");
    }
    if edit.detail != shown.detail {
        out.push("local contrast");
    }
    if edit.sharpen != shown.sharpen {
        out.push("sharpen");
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use greycard_edit::{Curves, Tone};

    /// The mean of the frame's hues is made only where a mixer or the
    /// black and white acts: not for the default edit, whose mixer is on
    /// with nothing set.
    #[test]
    fn the_hues_mean_is_made_only_where_it_is_read() {
        let local = |look: Look| {
            let adjustment = greycard_edit::Adjustment {
                id: 1,
                mask: Mask {
                    components: vec![greycard_edit::mask::Component {
                        shape: greycard_edit::mask::Shape::Linear {
                            from: [0.0, 0.3],
                            to: [0.0, 0.8],
                            curvature: 0.0,
                        },
                        ..Default::default()
                    }],
                    ..Default::default()
                },
                look,
                ..Default::default()
            };
            Local::of(&adjustment, 1.0, vec![None], None)
        };
        let reads =
            |edit: &Edit, locals: &[Local]| reads_mean(&Baked::global(edit, Source::SCENE), locals);
        let plain = Edit::default();
        assert!(plain.mixer.enabled);
        assert!(!reads(&plain, &[]));
        let mut look = Look::default();
        look.light.exposure = 1.0;
        assert!(!reads(&plain, &[local(look.clone())]));
        look.mixer.enabled = true;
        look.mixer.hue[2] = 0.3;
        assert!(reads(&plain, &[local(look)]));
        let mut mixed = Edit::default();
        mixed.mixer.saturation[1] = -0.2;
        assert!(reads(&mixed, &[]));
        mixed.mixer.enabled = false;
        assert!(!reads(&mixed, &[]));
        let mut mono = Edit::default();
        mono.bw.enabled = true;
        assert!(reads(&mono, &[]));
    }

    /// A tone at a contrast of one with no region set skips the powers that
    /// give one: the same bits as with them.
    #[test]
    fn a_tone_with_nothing_set_is_the_powers_to_the_bit() {
        let t = Tone {
            whites: 0.4,
            blacks: -0.3,
            ..Tone::default()
        };
        assert_eq!(
            [t.contrast, t.shadows, t.midtones, t.highlights],
            [1.0, 0.0, 0.0, 0.0]
        );
        let (span, pivot, stops) = (typical(), 1.0, SCENE_WHITE_STOPS);
        // Read at run time, so the powers are the library's.
        let one = std::hint::black_box(1.0f32);
        for i in 0..200_000u32 {
            let v = |k: u32| f32::from_bits((i * 3 + k).wrapping_mul(7_139) % 0x4700_0000);
            let px = [v(0), v(1), if i % 7 == 0 { -v(2) } else { v(2) }];
            let raised = px.map(|v| MID_GREY * (v.max(0.0) / MID_GREY).powf(one));
            let gain = 2f32.powf(std::hint::black_box(0.0));
            let want = ends(raised.map(|v| v * gain), &t, pivot, stops, true);
            for guide in [None, Some(-3.7), Some(2.2)] {
                let got = shape_pivoted(px, &t, guide, span, pivot, None, stops, true);
                assert_eq!(got.map(f32::to_bits), want.map(f32::to_bits), "{px:?}");
            }
        }
    }

    /// What is not finite goes the long way under a tone with nothing
    /// set: the regions' sum over it, which is mostly no number.
    #[test]
    fn a_tone_with_nothing_set_keeps_what_is_not_finite() {
        let t = Tone::default();
        let (pivot, stops) = (1.0, SCENE_WHITE_STOPS);
        let odd = [f32::NAN, f32::INFINITY, f32::NEG_INFINITY];
        let [low, wide] = typical();
        let mut cases = Vec::new();
        for v in odd {
            cases.push(([v, 0.2, 0.3], None, [low, wide]));
            cases.push(([0.1, 0.2, 0.3], Some(v), [low, wide]));
            cases.push(([0.1, 0.2, 0.3], None, [v, wide]));
            cases.push(([0.1, 0.2, 0.3], None, [low, v]));
        }
        let mut lost = 0;
        for (px, guide, span) in cases {
            let c = px.map(|v: f32| MID_GREY * (v.max(0.0) / MID_GREY));
            let g = guide.unwrap_or_else(|| {
                let y = LUMA[0] * c[0] + LUMA[1] * c[1] + LUMA[2] * c[2];
                (y.max(1e-6) / MID_GREY).log2()
            });
            let lifted = g + 0.0 * (1.0 - smoothstep(SHADOWS_RAMP.0, SHADOWS_RAMP.1, g));
            let gain = 2f32.powf(lifted + 0.0 * highlights_weight(lifted, span) - g);
            let want = ends(c.map(|v| v * gain), &t, pivot, stops, true);
            let got = shape_pivoted(px, &t, guide, span, pivot, None, stops, true);
            for (g, w) in got.iter().zip(&want) {
                assert!(
                    g.to_bits() == w.to_bits() || (g.is_nan() && w.is_nan()),
                    "{px:?} {guide:?} {span:?}: {got:?}, not {want:?}"
                );
            }
            lost += usize::from(gain.is_nan());
        }
        assert!(lost > 0);
    }

    /// A picture with rows missing is refused, not finished black there.
    #[test]
    #[should_panic(expected = "a picture short of its pixels")]
    fn a_picture_short_of_its_pixels_is_refused() {
        let mut image = WorkingImage::new(8, 6);
        image.data.truncate(8 * 5 * 3);
        finish_with(
            &image,
            None,
            &Baked::global(&Edit::default(), Source::SCENE),
            &[],
            |_, _| (0.0, 0.0),
            |_, _| (0.0, None),
            None,
            None,
            None,
            &crate::export::Space::Srgb.matrix(),
            |v| (v * 255.0) as u8,
        );
    }

    /// The scene before a film is kept on the viewport's own grid: every
    /// pixel of a small picture, and of a wide one a point in the middle
    /// of each step, row after row.
    #[test]
    fn the_scene_before_a_film_is_kept_on_the_viewports_grid() {
        let picture = |w: usize, h: usize| {
            let mut image = WorkingImage::new(w, h);
            for (i, px) in image.data.as_chunks_mut::<3>().0.iter_mut().enumerate() {
                *px = [(i % w) as f32, (i / w) as f32, 1.0];
            }
            image
        };
        let small = BeforeFilm::of(&picture(5, 3), Source::SCENE, PrintedOn::default());
        let (grid, across) = small.grid();
        assert_eq!((grid.len(), across), (15, 5));
        assert_eq!(grid[7], [2.0, 1.0, 1.0]);
        let wide = BeforeFilm::of(&picture(2050, 10), Source::SCENE, PrintedOn::default());
        let (grid, across) = wide.grid();
        assert_eq!((grid.len(), across), (2 * 512, 512));
        assert_eq!((grid[0], grid[513]), ([2.0, 2.0, 1.0], [6.0, 6.0, 1.0]));
    }

    /// The output sharpen held in bands of rows is the whole frame's,
    /// to the bit, across every seam: bands of seven rows over a frame
    /// of 45, a mask's look and the grain on it, against one band of
    /// the whole frame and against the frame finished to the look table
    /// and sharpened whole.
    #[test]
    fn the_output_sharpen_in_bands_is_the_whole_frames() {
        let (w, h) = (31, 45);
        let mut image = WorkingImage::new(w, h);
        for (i, v) in image.data.iter_mut().enumerate() {
            *v = ((i * 2654435761) % 997) as f32 / 997.0 * 0.6 + 0.01;
        }
        let mut edit = Edit::default();
        edit.output_sharpen.amount = 1.4;
        edit.output_sharpen.radius = 2.3;
        let mut look = Look::default();
        look.light.exposure = -0.7;
        let adjustment = greycard_edit::Adjustment {
            id: 1,
            mask: Mask {
                components: vec![greycard_edit::mask::Component {
                    shape: greycard_edit::mask::Shape::Linear {
                        from: [0.0, 0.3],
                        to: [0.0, 0.8],
                        curvature: 0.0,
                    },
                    ..Default::default()
                }],
                ..Default::default()
            },
            look,
            ..Default::default()
        };
        let locals = vec![Local::of(&adjustment, 1.0, vec![None], None)];
        let global = Baked::global(&edit, Source::SCENE);
        let to_out = crate::export::Space::Srgb.matrix();
        let grain = Grain {
            amount: 0.5,
            ..Grain::default()
        };
        // Each pixel with the place its encode was handed, which an
        // export's dither is drawn by.
        let run = |band: usize| {
            finish_in_bands(
                band,
                &image,
                1.0,
                None,
                &global,
                &locals,
                |x, y| ((x as f32 + 0.5) / w as f32, (y as f32 + 0.5) / w as f32),
                |x, y| {
                    let (fx, fy) = ((x as f32 + 0.5) / w as f32, (y as f32 + 0.5) / h as f32);
                    (0.0, Some(grain.at(fx, fy, w as f32 / h as f32)))
                },
                None,
                None,
                None,
                &to_out,
                |[r, g, b]: [f32; 3], x, y| [r, g, b, x as f32, y as f32],
            )
        };
        let placed = run(h);
        for (i, px) in placed.as_chunks::<5>().0.iter().enumerate() {
            assert_eq!([px[3], px[4]], [(i % w) as f32, (i / w) as f32]);
        }
        assert_eq!(run(7), placed);
        assert_eq!(run(1), placed);
        let whole: Vec<f32> = placed
            .as_chunks::<5>()
            .0
            .iter()
            .flat_map(|px| [px[0], px[1], px[2]])
            .collect();
        // And the frame to the look table, sharpened whole.
        let p = crate::output_sharpen::Params::of(&edit.output_sharpen).unwrap();
        let mut colors: Vec<[f32; 3]> = (0..w * h)
            .map(|i| {
                let (x, y) = (i % w, i / w);
                let (u, v) = ((x as f32 + 0.5) / w as f32, (y as f32 + 0.5) / w as f32);
                let m = locals[0].weight_sampled(u, v, None);
                let on: Vec<(&Baked, f32)> = if m > 0.0 {
                    vec![(&locals[0].baked, m)]
                } else {
                    Vec::new()
                };
                finish_pixel_display(image.pixel(x, y), &global, &on, 0.0, None, None, None, None)
            })
            .collect();
        crate::output_sharpen::sharpen(&mut colors, w, h, &p);
        for (i, c) in colors.iter().enumerate() {
            let (x, y) = (i % w, i / w);
            let (fx, fy) = ((x as f32 + 0.5) / w as f32, (y as f32 + 0.5) / h as f32);
            let g = Some(grain.at(fx, fy, w as f32 / h as f32));
            assert_eq!(
                finish_pixel_output(*c, &global, g, &to_out),
                [whole[i * 3], whole[i * 3 + 1], whole[i * 3 + 2]],
                "at {x},{y}"
            );
        }
        // Masks at settings of their own, three radii and a take: the
        // bands are the whole frame's still, the widest reach theirs.
        let own = |share: f32, radius: Option<f32>, threshold: Option<f32>, to: f32| {
            let mut a = adjustment.clone();
            a.mask.components[0].shape = greycard_edit::mask::Shape::Linear {
                from: [0.0, to - 0.3],
                to: [0.0, to],
                curvature: 0.0,
            };
            a.look.detail.output_sharpen = share;
            a.look.detail.output_sharpen_radius = radius;
            a.look.detail.output_sharpen_threshold = threshold;
            Local::of(&a, 1.0, vec![None], None)
        };
        let locals = vec![
            own(1.7, Some(3.0), Some(0.0), 0.4),
            own(0.6, Some(0.5), None, 0.7),
            own(-0.5, Some(2.0), None, 0.9),
            own(0.9, None, Some(0.03), 0.6),
        ];
        let plan = crate::output_sharpen::Plan::finishing(&edit.output_sharpen, &locals).unwrap();
        assert_eq!(plan.own.len(), 3);
        let run = |band: usize| {
            finish_in_bands(
                band,
                &image,
                1.0,
                None,
                &global,
                &locals,
                |x, y| ((x as f32 + 0.5) / w as f32, (y as f32 + 0.5) / w as f32),
                |x, y| {
                    let (fx, fy) = ((x as f32 + 0.5) / w as f32, (y as f32 + 0.5) / h as f32);
                    (0.0, Some(grain.at(fx, fy, w as f32 / h as f32)))
                },
                None,
                None,
                None,
                &to_out,
                |px: [f32; 3], _, _| px,
            )
        };
        let masked = run(h);
        assert_ne!(masked, whole);
        assert_eq!(run(7), masked);
        assert_eq!(run(1), masked);
    }

    /// A camera profile's tone curve takes the display curve's place
    /// on a scene, whichever of ours the edit names, and not on a
    /// picture; the Whites aim at its white; without one the finish is
    /// the display curve's, bit for bit; and the dropper reads it too.
    #[test]
    fn a_profiles_tone_curve_takes_the_display_curves_place() {
        let points: Vec<[f32; 2]> = (0..=16)
            .map(|i| {
                let x = i as f32 / 16.0;
                [x, x.powf(0.6)]
            })
            .collect();
        let curve = Arc::new(greycard_core::tone_curve::ToneCurve::new(&points).unwrap());
        let tone = ProfileTone::new(curve.clone(), Some(-0.5));
        let m = crate::export::Space::Rec2020.matrix();
        let gain = 2f32.powf(BASELINE_EXPOSURE);
        for how in DisplayCurve::ALL {
            let edit = Edit {
                display_curve: how,
                ..Edit::default()
            };
            let plain = Baked::global(&edit, Source::SCENE);
            let with = plain.clone().with_profile_tone(Some(tone.clone()));
            for v in [0.0, 0.02, 0.1, 0.18, 0.5, 2.0] {
                let out = finish_pixel([v; 3], &with, &[], &m);
                // At Adobe's baseline, ours less the lift, and the offset.
                let adobe = 2f32.powf(-0.5 - greycard_edit::baseline::ADOBE_GREY_LIFT);
                let want = encode(curve.at(v * gain * adobe));
                for k in out {
                    assert!((k - want).abs() < 2e-5, "{how:?} {v}: {out:?} {want}");
                }
                assert_eq!(
                    finish_pixel([v; 3], &plain.clone().with_profile_tone(None), &[], &m),
                    finish_pixel([v; 3], &plain, &[], &m)
                );
            }
            // A film's print takes no profile curve either.
            let print = Baked::global(&edit, Source::Film(FilmPrint::default()));
            assert!(
                print
                    .clone()
                    .with_profile_tone(Some(tone.clone()))
                    .profile_curve()
                    .is_none()
            );
            // A picture keeps its clip.
            let picture = Baked::global(&edit, Source::Display);
            assert_eq!(
                finish_pixel(
                    [0.3; 3],
                    &picture.clone().with_profile_tone(Some(tone.clone())),
                    &[],
                    &m
                ),
                finish_pixel([0.3; 3], &picture, &[], &m)
            );
        }
        // Whites at -1: the white point brings a luminance a stop over
        // the curve's white to white, and the roll over white takes it
        // under, keeping it over what was under it.
        let mut edit = Edit::default();
        edit.light.tone.whites = -1.0;
        let with = Baked::global(&edit, Source::SCENE).with_profile_tone(Some(tone.clone()));
        let over = 2f32.powf(0.5 + greycard_edit::baseline::ADOBE_GREY_LIFT) * 2.0 / gain;
        let out = finish_pixel([over; 3], &with, &[], &m);
        assert!(out[1] < 0.999 && out[1] > 0.9, "{out:?}");
        let under = finish_pixel([over * 0.9; 3], &with, &[], &m);
        assert!(under[1] < out[1], "{under:?} {out:?}");
        // The dropper.
        let picked = pick(
            [0.1; 3],
            &edit.light,
            &edit.mixer,
            &edit.color,
            &edit.bw,
            &edit.tint,
            &identity(),
            Source::SCENE,
            DisplayCurve::Channels,
            Some(&tone),
            FRAME_TYPICAL,
        );
        let rendered = finish_pixel([0.1; 3], &with, &[], &m);
        assert!((picked.encoded[1] - rendered[1]).abs() < 1e-5);
        // A DNG's own BaselineExposure is Adobe's: the curve reads the
        // picture at it, whatever our baseline, and only the curve does.
        let plain = Baked::global(&Edit::default(), Source::SCENE);
        for adobe in [-1.0f32, 0.0, 1.3] {
            let source = Source::Scene(Baseline::DEFAULT.with_dng(Some(adobe)));
            assert_eq!(
                source.adobe_lift(&Light::default()),
                adobe - BASELINE_EXPOSURE
            );
            let dng = Baked::global(&Edit::default(), source);
            assert_eq!(
                finish_pixel([0.1; 3], &dng, &[], &m),
                finish_pixel([0.1; 3], &plain, &[], &m),
                "the tag moves nothing without the curve"
            );
            let with = dng.with_profile_tone(Some(tone.clone()));
            let out = finish_pixel([0.1; 3], &with, &[], &m);
            let want = encode(curve.at(0.1 * 2f32.powf(adobe - 0.5)));
            assert!((out[1] - want).abs() < 2e-5, "{adobe}: {out:?} {want}");
        }
    }

    /// A frame's baseline keeps a DNG's own `BaselineExposure` for the
    /// profile's curve, and not one of ours: a merge's, or any file our
    /// writer wrote, carries our headroom there, not the maker's word.
    #[test]
    fn a_dngs_own_baseline_exposure_is_kept_and_ours_is_not() {
        let mut frame = crate::testing::frame();
        assert_eq!(Baseline::of_frame(&frame).dng(), None, "no tag");
        frame.dng.baseline_exposure = Some(0.7);
        assert_eq!(Baseline::of_frame(&frame).dng(), Some(0.7), "a DNG's own");
        frame.dng.ours = true;
        assert_eq!(Baseline::of_frame(&frame).dng(), None, "a DNG of ours");
        frame.dng.ours = false;
        frame.dng.merged = Some(greycard_core::merge::Tag::default());
        assert_eq!(Baseline::of_frame(&frame).dng(), None, "a merge");
        frame.dng.merged = None;
        frame.dng.baseline_exposure = Some(f32::NAN);
        assert_eq!(Baseline::of_frame(&frame).dng(), None, "not a number");
    }

    /// Auto (`greycard_edit::auto`) aims through the finish's numbers,
    /// copied there: they are these.
    #[test]
    fn autos_numbers_are_the_finishs() {
        use greycard_edit::auto;
        assert_eq!(auto::MID_GREY, MID_GREY);
        assert_eq!(auto::LUMA, LUMA);
        assert_eq!(auto::SCENE_WHITE, SCENE_WHITE_STOPS);
        // Its lift cap: the display curve gives 0.8 of white, encoded,
        // that many stops under display white.
        let at = MID_GREY * 2f32.powf(DISPLAY_WHITE_STOPS - auto::P90_UNDER_WHITE);
        assert!(
            (encode(tone(at)) - 0.8).abs() < 0.005,
            "{}",
            encode(tone(at))
        );
        // Where the top of the highlights ramp eases to.
        let top = highlights_weight(10.0, [0.0, 2.0]);
        assert!((top - auto::HIGHLIGHTS_AT_TOP).abs() < 1e-6, "{top}");
        assert_eq!(auto::HIGHLIGHTS_PEAK, HIGHLIGHTS_PEAK);
        assert_eq!(auto::SPAN, HIGHLIGHTS_SPAN);
        assert_eq!(auto::WHITES_PIVOT, WHITES_PIVOT);
        assert_eq!(auto::WHITES_FLOOR, WHITES_RANGE.0);
        assert_eq!(auto::PRINT_PIVOT_TOP, PRINT_PIVOT_TOP);
    }

    /// A paper's print of a grey `g` stops over mid grey, in stops over
    /// it: its white 0.85, its black 0.004.
    fn paper(g: f32) -> f32 {
        let x = (1.3 * g).exp2();
        ((0.004 + 0.846 * x / (x + 3.806)) / MID_GREY).log2()
    }

    /// A grey ramp across, in stops over mid grey from `lo` to `hi`.
    fn stops_ramp(lo: f32, hi: f32) -> WorkingImage {
        let (w, h) = (2000, 40);
        let mut image = WorkingImage::new(w, h);
        for (i, p) in image.data.as_chunks_mut::<3>().0.iter_mut().enumerate() {
            let t = ((i % w) as f32 + 0.5) / w as f32;
            p.fill(MID_GREY * (lo + (hi - lo) * t).exp2());
        }
        image
    }

    /// Auto's Whites over a print, through the finish's own white point:
    /// it takes the print's top toward white, and leaves it room, a tenth
    /// of a stop to a half, for the colors a table of greys does not show.
    #[test]
    fn autos_whites_lands_a_prints_top_under_white() {
        let edit = Edit::default();
        let baseline = Source::SCENE.baseline(&edit.light);
        for (lo, hi) in [(-5.0, 1.0), (-7.0, 0.0), (-4.0, 2.0)] {
            let before = BeforeFilm::of(&stops_ramp(lo, hi), Source::SCENE, PrintedOn::default());
            let print = FilmPrint::of(baseline, FilmPrint::GREYS.map(paper));
            let set = before.auto_light(print, &edit).expect("a raw's");
            assert!(set.whites > 0.1, "{lo} to {hi}: {set:?}");
            let source = Source::Film(FilmPrint::of(
                baseline + set.exposure,
                FilmPrint::GREYS.map(paper),
            ));
            let at = |q: f32| lo + (hi - lo) * q;
            let pivot = source.whites_pivot([at(0.5), at(0.99)], 1.0);
            let white = White::of(source, &edit.light).stops;
            let printed = MID_GREY * paper(at(0.995) + baseline + set.exposure).exp2();
            let shown = white_point([printed; 3], set.whites, pivot, white)[1];
            let under = -shown.log2();
            assert!((0.1..0.5).contains(&under), "{lo} to {hi}: {under} {set:?}");
            assert!(shown > printed * 1.05, "{lo} to {hi}: {set:?}");
        }
    }

    /// A merge's cut. With no film, what its kept range asks past
    /// Highlights' limit comes off the exposure. Under a film the
    /// shoulder holds that range, so the cut is what the shadows allow
    /// and no deeper. A merge with nothing to cut is exposed alike.
    #[test]
    fn a_merges_cut_is_no_deeper_under_a_film() {
        use greycard_edit::auto;
        let edit = Edit::default();
        let stops = 2.5;
        let source = Source::Scene(Baseline::DEFAULT.with_headroom(stops));
        let baseline = source.baseline(&edit.light);
        let both = |scene: &WorkingImage| {
            let before = BeforeFilm::of(scene, source, PrintedOn::default());
            let guide = guide_plane(scene);
            let headroom = source.auto_headroom(&guide);
            assert!(headroom.is_some());
            let off = auto::auto_light_kept(&before.histogram, baseline, headroom);
            let on = |exposure: f32| {
                let print = FilmPrint::of(baseline + exposure, FilmPrint::GREYS.map(paper));
                before.auto_light(print, &edit).expect("a raw's")
            };
            let first = on(0.0);
            assert_eq!(on(first.exposure), first, "a second press");
            (off, first)
        };
        // A dark subject under a sky well over white, as stored: the
        // headroom under where the develop shows it.
        let mut scene = stops_ramp(3.0 - stops, 5.0 - stops);
        let w = scene.width;
        for (i, p) in scene.data.as_chunks_mut::<3>().0.iter_mut().enumerate() {
            if i % w < w * 3 / 10 {
                p.fill(MID_GREY * (-2.0 - stops).exp2());
            }
        }
        let (off, on) = both(&scene);
        assert!(off.exposure < 0.0, "a cut: {off:?}");
        assert!(on.exposure >= off.exposure, "{on:?} {off:?}");
        // The cut the shadows refused is Highlights', by less than off
        // the scene, whose lights the shoulder has brought down.
        assert!(off.highlights < on.highlights, "{on:?} {off:?}");
        assert!(on.highlights < 0.0, "{on:?}");
        let (off, on) = both(&stops_ramp(-5.0 - stops, 0.5 - stops));
        assert_eq!(on.exposure, off.exposure);
    }

    /// Auto's reading of a merge's pull is the finish's at contrast
    /// one: the same reading, in Auto's stops (the body's baseline off),
    /// for merges of half a stop to six, ranges, exposures, readings
    /// from under the knee to over the top, and the whole travel.
    #[test]
    fn autos_pull_is_the_finishs() {
        use greycard_edit::auto::{Headroom, Pull};
        let light = Light::default();
        for body in [0.52, BASELINE_EXPOSURE] {
            for headroom in [0.5, 1.5, 2.92, 4.0, 6.0] {
                let source = Source::Scene(Baseline::of_stops(body).with_headroom(headroom));
                let white = White::of(source, &light).stops;
                for range in [[-4.2, 2.2], [-1.0, 0.0], [-6.0, -1.0]] {
                    for exposure in [-1.0, 0.0, 1.5] {
                        let finish = Kept::of(
                            range,
                            source.baseline(&light) + exposure,
                            1.0,
                            source.headroom(),
                            white,
                        );
                        let auto = Pull::of(
                            Headroom {
                                stops: source.headroom(),
                                range,
                            },
                            exposure,
                        );
                        assert_eq!(finish.is_some(), auto.is_some(), "{headroom} {range:?}");
                        let (Some(finish), Some(auto)) = (finish, auto) else {
                            continue;
                        };
                        for highlights in [0.0, -0.5, -1.0, -2.0] {
                            let share = Kept::share(highlights);
                            assert_eq!(share, Pull::share(highlights));
                            for g in [-3.0, 1.0, 2.0, 3.0, 4.5, 6.0, 9.0] {
                                let a = auto.at(g, share) + body;
                                let f = finish.pull(g + body, share);
                                assert!(
                                    (a - f).abs() < 1e-4,
                                    "{headroom} {range:?} {exposure} {highlights} {g}: {a} against {f}"
                                );
                            }
                        }
                    }
                }
            }
        }
    }

    /// Two demosaic choices that run as one method on the frame's
    /// mosaic are the same picture; two that do not, are not.
    #[test]
    fn a_peek_compares_the_demosaic_as_it_runs() {
        use greycard_core::raw::Mosaic;
        use greycard_edit::Demosaic;
        let shown = Edit {
            demosaic: Demosaic::Amaze,
            ..Edit::default()
        };
        let edit = Edit {
            demosaic: Demosaic::Markesteijn3Bilinear,
            ..Edit::default()
        };
        assert!(not_previewed(&edit, &shown, Some(Mosaic::XTrans)).is_empty());
        assert_eq!(
            not_previewed(&edit, &shown, Some(Mosaic::Bayer)),
            ["demosaic"]
        );
        assert_eq!(not_previewed(&edit, &shown, None), ["demosaic"]);
    }

    /// What the viewport can and cannot show over the develop it
    /// already has: the white balance the shader previews, so it is
    /// not named; everything the engine does is.
    #[test]
    fn a_peek_names_what_the_viewport_cannot_show() {
        let shown = Edit::default();
        let mut edit = shown.clone();
        assert!(not_previewed(&edit, &shown, None).is_empty());
        // The shader's own: exposure, the curve, the mixer, the
        // white balance. None of them is named.
        edit.light.exposure = 1.0;
        edit.curves.rgb = vec![[0.0, 0.1], [1.0, 1.0]];
        edit.white_balance = greycard_edit::WhiteBalance::Custom {
            temperature: 3200.0,
            tint: 0.01,
        };
        assert!(not_previewed(&edit, &shown, None).is_empty());
        // The engine's: all seven, each named once and in the order
        // they are asked about, so the status line reads the same
        // way every time. One mutation apiece, and each one on its
        // own names only itself.
        type Move = (&'static str, fn(&mut Edit));
        let moves: [Move; 7] = [
            ("denoise", |e| e.noise.enabled = !e.noise.enabled),
            ("demosaic", |e| e.demosaic = greycard_edit::Demosaic::Vng4),
            ("camera profile", |e| {
                e.camera.profile = greycard_edit::camera::ProfileChoice::Named("other".into())
            }),
            ("lens correction", |e| e.lens.enabled = !e.lens.enabled),
            ("retouch", |e| {
                e.retouch
                    .patches
                    .push(greycard_edit::retouch::Patch::default())
            }),
            ("local contrast", |e| e.detail.enabled = !e.detail.enabled),
            ("sharpen", |e| e.sharpen.enabled = !e.sharpen.enabled),
        ];
        for (name, apply) in moves {
            let mut alone = shown.clone();
            apply(&mut alone);
            assert_eq!(not_previewed(&alone, &shown, None), [name], "{name} alone");
        }
        // And all seven together come back in that order.
        let mut all = shown.clone();
        for (_, apply) in moves {
            apply(&mut all);
        }
        assert_eq!(
            not_previewed(&all, &shown, None),
            moves.map(|(name, _)| name)
        );
    }

    /// The straight line, baked.
    fn identity() -> CurveLut {
        Curves::default().bake()
    }

    /// A global look alone, as the tests had it before locals.
    fn fp(
        px: [f32; 3],
        light: &Light,
        mixer: &Mixer,
        curves: &CurveLut,
        m: &[[f32; 3]; 3],
    ) -> [f32; 3] {
        let global = Baked {
            light: *light,
            mixer: *mixer,
            color: Color::default(),
            bw: BlackWhite::OFF,
            tint: Tint::OFF,
            curves: *curves,
            source: Source::SCENE,
            display_curve: DisplayCurve::Channels,
            profile_tone: None,
            white: None,
            detail: [0.0; 5],
            output_share: 0.0,
            output_radius: None,
            output_threshold: None,
            output_sharpen: OutputSharpen::default(),
            vignette_shown: false,
            grain: 0.0,
        };
        finish_pixel(px, &global, &[], m)
    }

    /// The picture's own look, everything at its default: what the
    /// look table's tests put a table behind.
    fn plain_look() -> Baked {
        Baked {
            light: Light {
                baseline: None,
                enabled: true,
                exposure: 0.0,
                tone: Tone::default(),
            },
            mixer: Mixer::default(),
            color: Color::default(),
            bw: BlackWhite::OFF,
            tint: Tint::OFF,
            curves: identity(),
            source: Source::SCENE,
            display_curve: DisplayCurve::Channels,
            profile_tone: None,
            white: None,
            detail: [0.0; 5],
            output_share: 0.0,
            output_radius: None,
            output_threshold: None,
            output_sharpen: OutputSharpen::default(),
            vignette_shown: false,
            grain: 0.0,
        }
    }

    /// A table of one value everywhere, so what the strength does is
    /// plain to read.
    fn flat_table(to: [f32; 3]) -> Arc<lut::Lut3d> {
        let mut table = lut::Lut3d::identity(2);
        table.data.iter_mut().for_each(|px| *px = to);
        Arc::new(table)
    }

    /// A strong fading table (sRGB's primaries, at full strength).
    pub(crate) fn fading_table() -> lut::Look {
        let mut table = lut::Lut3d::identity(17);
        for v in table.data.iter_mut() {
            *v = [v[0] * 0.9 + 0.05, v[1].powf(1.1), v[2] * 0.85 + 0.1];
        }
        lut::Look::new(Arc::new(table), 1.0).unwrap()
    }

    /// An AgX picture with a look table is what it was before the gamut
    /// op: AgX's rail takes only what is under zero, so the table clips
    /// at its entry (`Look::at`), the display stage before it and the
    /// rail after it as they were. Over saturated and natural scene
    /// colors into sRGB, P3, and Rec.2020, to the bit. Reading the table
    /// at its cube (`gamut::look_kept`) left a strong fade's over-one to
    /// the final clamp: up to 125 levels apart in sRGB (review M1).
    #[test]
    fn an_agx_picture_with_a_look_is_what_it_was() {
        let look = fading_table();
        let edit = Edit {
            display_curve: DisplayCurve::Agx,
            ..Edit::default()
        };
        let global = Baked::global(&edit, Source::SCENE);
        assert!(global.agx_railed());
        let mut state = 0x9e37_79b9_u32;
        let mut unit = move || {
            state ^= state << 13;
            state ^= state >> 17;
            state ^= state << 5;
            (state >> 8) as f32 / (1u32 << 24) as f32
        };
        let colors: Vec<[f32; 3]> = (0..20_000)
            .map(|i| {
                let level = 0.02 * 2f32.powf(9.0 * unit());
                let c = [unit(), unit(), unit()];
                // Half saturated (a channel near nothing), half natural.
                let c = if i % 2 == 0 {
                    let k = (unit() * 3.0) as usize % 3;
                    let mut c = c;
                    c[k] *= 0.02;
                    c
                } else {
                    c.map(|v| 0.3 + 0.7 * v)
                };
                c.map(|v| v * level)
            })
            .collect();
        for space in [
            crate::export::Space::Srgb,
            crate::export::Space::DisplayP3,
            crate::export::Space::Rec2020,
        ] {
            let m = space.matrix();
            let mut worst = 0.0f32;
            for px in &colors {
                let got = finish_pixel_with(
                    *px,
                    &global,
                    &[],
                    0.0,
                    None,
                    None,
                    None,
                    None,
                    Some(&look),
                    &m,
                );
                // As it was: the display stage, the table as `Look::at`
                // has it, and the output with AgX's rail.
                let shown = finish_pixel_display(*px, &global, &[], 0.0, None, None, None, None);
                let want = finish_pixel_output(look.at(shown), &global, None, &m);
                for k in 0..3 {
                    worst = worst.max((got[k] - want[k]).abs());
                }
            }
            eprintln!(
                "{space:?}: an AgX look {:.3} levels from before",
                worst * 255.0
            );
            assert!(worst * 255.0 < 1e-3, "{space:?}: {} levels", worst * 255.0);
        }
    }

    /// An AgX picture with an output sharpen is what it was before the
    /// gamut op too: under AgX's rail the sharpen holds channels under
    /// zero at zero (`output_sharpen::Params::hold`) as it always did.
    /// A color curve puts channels under zero at the sharpen; the
    /// picture's sharpen alone, and a mask taking half of it off over a
    /// gradient (a negative share), into sRGB, P3, and Rec.2020, against
    /// the display stage, the sharpen held, and AgX's rail, composed as
    /// before, to the bit. Left unheld, 26 levels apart in sRGB (review
    /// of the no-tail build, fix-check).
    #[test]
    fn an_agx_picture_with_an_output_sharpen_is_what_it_was() {
        use crate::output_sharpen::{Plan, amount_at, sharpen_rows};
        let (w, h) = (96usize, 64usize);
        let mut state = 0x2545_f491_u32;
        let mut unit = move || {
            state ^= state << 13;
            state ^= state >> 17;
            state ^= state << 5;
            (state >> 8) as f32 / (1u32 << 24) as f32
        };
        let mut image = WorkingImage::new(w, h);
        for px in image.data.as_chunks_mut::<3>().0 {
            let level = 0.02 * 2f32.powf(8.0 * unit());
            let mut c = [unit(), unit(), unit()];
            if unit() < 0.5 {
                c[(unit() * 3.0) as usize % 3] *= 0.02;
            }
            *px = c.map(|v| v * level);
        }
        let mut edit = Edit {
            display_curve: DisplayCurve::Agx,
            curves: Curves {
                red_green: vec![[0.0, 0.85], [1.0, 0.85]],
                blue_yellow: vec![[0.0, 0.2], [1.0, 0.2]],
                ..Default::default()
            },
            ..Edit::default()
        };
        edit.output_sharpen.amount = 1.5;
        edit.output_sharpen.radius = 1.0;
        edit.output_sharpen.threshold = 0.0;
        let global = Baked::global(&edit, Source::SCENE);
        assert!(global.agx_railed());
        let mut look = Look::default();
        look.detail.enabled = true;
        look.detail.output_sharpen = -0.5;
        let adjustment = greycard_edit::Adjustment {
            id: 1,
            mask: Mask {
                components: vec![greycard_edit::mask::Component {
                    shape: greycard_edit::mask::Shape::Linear {
                        from: [0.0, 0.2],
                        to: [0.0, 0.5],
                        curvature: 0.0,
                    },
                    ..Default::default()
                }],
                ..Default::default()
            },
            look,
            ..Default::default()
        };
        let masked = vec![Local::of(&adjustment, 1.0, vec![None], None)];
        let at = |x: usize, y: usize| ((x as f32 + 0.5) / w as f32, (y as f32 + 0.5) / w as f32);
        for locals in [Vec::new(), masked] {
            // As it was: the display stage, the sharpen held, the rail.
            let mut amounts = Vec::with_capacity(w * h);
            let shown: Vec<[f32; 3]> = (0..w * h)
                .map(|i| {
                    let (x, y) = (i % w, i / w);
                    let (u, v) = at(x, y);
                    let on: Vec<(&Baked, f32)> = locals
                        .iter()
                        .map(|l| (&l.baked, l.weight_sampled(u, v, None)))
                        .filter(|(_, m)| *m > 0.0)
                        .collect();
                    amounts.push(amount_at(edit.output_sharpen.amount, &on));
                    finish_pixel_display(
                        image.pixel(x, y),
                        &global,
                        &on,
                        0.0,
                        None,
                        None,
                        None,
                        None,
                    )
                })
                .collect();
            let plan = Plan::finishing(&global.output_sharpen, &locals).unwrap();
            let (p, shared) = (plan.picture, plan.shared);
            assert_eq!(shared, !locals.is_empty());
            let sharpened = sharpen_rows(
                &shown,
                w,
                h,
                0,
                h,
                &p.holding(true),
                shared.then_some(&amounts[..]),
            );
            assert!(
                shown.iter().filter(|c| c.iter().any(|v| *v < 0.0)).count() > w * h / 20,
                "channels under zero at the sharpen"
            );
            for space in [
                crate::export::Space::Srgb,
                crate::export::Space::DisplayP3,
                crate::export::Space::Rec2020,
            ] {
                let m = space.matrix();
                let got = finish_with(
                    &image,
                    None,
                    &global,
                    &locals,
                    at,
                    |_, _| (0.0, None),
                    None,
                    None,
                    None,
                    &m,
                    |v: f32| v,
                );
                let mut worst = 0.0f32;
                for (i, c) in sharpened.iter().enumerate() {
                    let want = finish_pixel_output(*c, &global, None, &m);
                    for k in 0..3 {
                        worst = worst.max((got[i * 3 + k] - want[k]).abs());
                    }
                }
                eprintln!(
                    "{space:?}, {} masks: an AgX sharpen {:.3} levels from before",
                    locals.len(),
                    worst * 255.0
                );
                assert!(worst * 255.0 < 1e-3, "{space:?}: {} levels", worst * 255.0);
            }
        }
    }

    /// The look table runs after the tone curve and before the output
    /// matrix, and a strength of zero leaves the picture alone —
    /// exactly, not nearly, since the stage is skipped.
    #[test]
    fn the_look_table_goes_on_after_the_tone_curve() {
        let m = crate::export::Space::Srgb.matrix();
        let global = plain_look();
        let px = [0.3, 0.18, 0.09];
        let bare = finish_pixel_look(px, &global, None, &m);

        // Nothing of the table at zero.
        let off = lut::Look::new(flat_table([0.0; 3]), 0.0).unwrap();
        assert_eq!(finish_pixel_look(px, &global, Some(&off), &m), bare);

        // An identity table at full strength is the picture again,
        // within what the round trip through the table's primaries
        // and its encoding costs.
        let id = lut::Look::new(Arc::new(lut::Lut3d::identity(33)), 1.0).unwrap();
        let through = finish_pixel_look(px, &global, Some(&id), &m);
        for k in 0..3 {
            assert!((through[k] - bare[k]).abs() < 0.004, "{through:?} {bare:?}");
        }

        // A table that takes everything to black takes the picture
        // with it, and half of it takes it half way — in linear
        // light, which is where the blend happens, so the encoded
        // value lands well above half.
        let black = flat_table([0.0; 3]);
        let full = lut::Look::new(black.clone(), 1.0).unwrap();
        // To rounding: the table's change is added to the color as it
        // came (`gamut::look_kept`).
        let none = finish_pixel_look(px, &global, Some(&full), &m);
        assert!(none.iter().all(|v| v.abs() < 1e-5), "{none:?}");
        let half = lut::Look::new(black, 0.5).unwrap();
        let mid = finish_pixel_look(px, &global, Some(&half), &m);
        for k in 0..3 {
            assert!(mid[k] > 0.0 && mid[k] < bare[k], "{mid:?} {bare:?}");
            // Half the light is about 0.73 of the encoded value.
            let want = encode(decode(bare[k]) * 0.5);
            assert!((mid[k] - want).abs() < 0.01, "{mid:?} wanted {want}");
        }
    }

    /// A look is one stage of the finish, so the whole-image path
    /// runs it too, and the same table gives the same pixel either
    /// way.
    #[test]
    fn the_whole_image_goes_through_the_look_the_same_way() {
        let m = crate::export::Space::Srgb.matrix();
        let global = plain_look();
        let mut image = WorkingImage::new(2, 2);
        let pixels = [
            [0.5, 0.2, 0.1],
            [0.18; 3],
            [0.02, 0.4, 0.9],
            [1.2, 1.0, 0.8],
        ];
        for (out, px) in image.data.as_chunks_mut::<3>().0.iter_mut().zip(pixels) {
            *out = px;
        }
        // A table with a cross term: not a curve, so the whole path
        // has to be doing the lookup rather than getting away with a
        // straight line.
        let mut table = lut::Lut3d::identity(9);
        let last = 8.0;
        for b in 0..9 {
            for g in 0..9 {
                for r in 0..9 {
                    let (rf, gf, bf) = (r as f32 / last, g as f32 / last, b as f32 / last);
                    table.data[(b * 9 + g) * 9 + r] =
                        [rf * rf, gf * (1.0 - 0.3 * bf), (bf + gf * 0.2).min(1.0)];
                }
            }
        }
        let look = lut::Look::new(Arc::new(table), 0.7).unwrap();
        let out: Vec<u8> = finish_with(
            &image,
            None,
            &global,
            &[],
            |_, _| (0.0, 0.0),
            |_, _| (0.0, None),
            None,
            None,
            Some(&look),
            &m,
            |v| (v * 255.0).round() as u8,
        );
        for (i, px) in pixels.iter().enumerate() {
            let want =
                finish_pixel_look(*px, &global, Some(&look), &m).map(|v| (v * 255.0).round() as u8);
            assert_eq!(&out[i * 3..i * 3 + 3], &want, "pixel {i}");
        }
        // And it is not the picture without one.
        let bare: Vec<u8> = finish_with(
            &image,
            None,
            &global,
            &[],
            |_, _| (0.0, 0.0),
            |_, _| (0.0, None),
            None,
            None,
            None,
            &m,
            |v| (v * 255.0).round() as u8,
        );
        assert_ne!(out, bare);
    }

    #[test]
    fn mid_grey_and_white_land_where_the_curve_puts_them() {
        // The curve itself, so the baseline is taken back out: a scene
        // value here is where it meets the curve.
        let light = Light {
            baseline: None,
            enabled: true,
            exposure: -BASELINE_EXPOSURE,
            tone: Tone::default(),
        };
        let m = crate::export::Space::Srgb.matrix();
        let no_mix = Mixer::default();
        let id = identity();
        // Neutral in, neutral out: the matrix keeps grey grey.
        let g = fp([MID_GREY; 3], &light, &no_mix, &id, &m);
        assert!(
            (g[0] - g[1]).abs() < 1e-3 && (g[1] - g[2]).abs() < 1e-3,
            "{g:?}"
        );
        // The curve lifts mid grey about half a stop: 0.18 linear is
        // 0.46 encoded; the curve gives about 0.56.
        assert!(g[1] > 0.53 && g[1] < 0.60, "{g:?}");
        // Past display white the curve is white (the gamut op's rail
        // holds a white's luminance a ten-thousandth under one, two
        // millionths encoded); a stop under it, not.
        let w = fp([4.0; 3], &light, &no_mix, &id, &m);
        assert!((w[1] - 1.0).abs() < 1e-5, "{w:?}");
        let under = fp([DISPLAY_WHITE / 2.0; 3], &light, &no_mix, &id, &m);
        assert!(under[1] > 0.9 && under[1] < 0.99, "{under:?}");
        // Contrast leaves mid grey where it was and moves a stop above it.
        let hard = Light {
            baseline: None,
            enabled: true,
            exposure: -BASELINE_EXPOSURE,
            tone: Tone {
                contrast: 1.5,
                ..Tone::default()
            },
        };
        let g2 = fp([MID_GREY; 3], &hard, &no_mix, &id, &m);
        assert!((g2[1] - g[1]).abs() < 1e-4);
        let up = fp([MID_GREY * 2.0; 3], &light, &no_mix, &id, &m);
        let up2 = fp([MID_GREY * 2.0; 3], &hard, &no_mix, &id, &m);
        assert!(up2[1] > up[1] + 0.02, "{up:?} {up2:?}");
        // A stop of exposure is a stop.
        let plus = Light {
            exposure: 1.0 - BASELINE_EXPOSURE,
            ..light
        };
        let a = fp([MID_GREY; 3], &plus, &no_mix, &id, &m);
        assert!((a[1] - up[1]).abs() < 1e-5);
    }

    /// The Oklab pass runs only where it changes something, and a
    /// channel at zero beside a lit one comes out of it at zero rather
    /// than as its round trip's signed rounding, which a contrast under
    /// one and a stacked gain raised to whole levels.
    #[test]
    fn a_zero_channel_comes_out_of_the_oklab_pass_at_zero() {
        let edit = Edit::default();
        assert!(edit.mixer.enabled, "the mixer's switch is on by default");
        assert!(!oklab_pass_acts(
            &edit.mixer,
            &edit.color,
            &edit.bw,
            &edit.tint
        ));
        let mut mixer = Mixer::default();
        mixer.luminance[3] = 0.5;
        assert!(oklab_pass_acts(&mixer, &edit.color, &edit.bw, &edit.tint));
        for px in [
            [0.0, 4.2, 0.0],
            [0.0, 0.0, 9.2],
            [11.9, 0.0, 0.0],
            [0.0, 0.49, 0.24],
        ] {
            for mixer in [Mixer::default(), mixer] {
                let out = mix(px, &mixer, &Color::default());
                for k in 0..3 {
                    if px[k] == 0.0 {
                        assert_eq!(out[k], 0.0, "{px:?} -> {out:?}");
                    }
                }
            }
        }
        // And the whole finish at a stacked corner keeps a primary's
        // dark channels near where they would be with no pass at all:
        // within 1e-5 of zero, the gamut op's rebuilding of a face color
        // from its ray (about 1e-7 linear). A primary under the floor's
        // onset, which whitens a brighter one by design (`gamut::floor`).
        let mut corner = Edit::default();
        corner.light.tone.contrast = 0.5;
        corner.light.tone.whites = 2.0;
        let m = crate::export::Space::Rec2020.matrix();
        for green in [0.05f32, 0.15, 0.3] {
            let plain = finish_pixel(
                [0.0, green, 0.0],
                &Baked::global(&corner, Source::SCENE),
                &[],
                &m,
            );
            assert!(plain[1] > 0.2, "{green}: {plain:?}");
            assert!(
                plain[0].abs() < 1e-5 && plain[2].abs() < 1e-5,
                "{green}: {plain:?}"
            );
        }
    }

    /// Contrast summed under masks is held at `MIN_CONTRAST`: the
    /// picture's 0.5 and a mask's 0.5 over it would make a power of
    /// zero, which took black to mid grey, and a third would turn the
    /// scene over. Held, black stays black and the order of the tones
    /// holds.
    #[test]
    fn stacked_flattenings_do_not_flatten_past_the_floor() {
        let m = crate::export::Space::Srgb.matrix();
        let flat = |c: f32| {
            let mut look = Look::default();
            look.light.tone.contrast = c;
            look
        };
        let mut edit = Edit::default();
        edit.set_look(flat(0.5));
        let global = Baked::global(&edit, Source::SCENE);
        let local = Baked::of(&flat(0.5));
        for n in [1, 2] {
            let on = vec![(&local, 1.0); n];
            assert_eq!(finish_pixel([0.0; 3], &global, &on, &m), [0.0; 3], "{n}");
            let dark = finish_pixel([0.01; 3], &global, &on, &m)[1];
            let grey = finish_pixel([MID_GREY; 3], &global, &on, &m)[1];
            let light = finish_pixel([1.0; 3], &global, &on, &m)[1];
            assert!(dark < grey && grey < light, "{n}: {dark} {grey} {light}");
        }
    }

    /// Shadows and highlights summed under masks are held to the
    /// sliders' limit, as the midtones is: past it, the picture's and
    /// its masks' render as the limit on the picture alone, under one
    /// mask or several overlapping, either sign, on a plain frame and
    /// on a merge whose kept range the negative highlights pulls; at
    /// the limit and under it the sum is the sum, to the bit.
    #[test]
    fn summed_shadows_and_highlights_are_held_to_the_limit() {
        let m = crate::export::Space::Srgb.matrix();
        let toned = |highlights: bool, v: f32| {
            let mut look = Look::default();
            if highlights {
                look.light.tone.highlights = v;
            } else {
                look.light.tone.shadows = v;
            }
            look
        };
        let pixels: Vec<[f32; 3]> = (-14..=8)
            .map(|k| grey_at(k as f32 * 0.5))
            .chain([[0.6, 0.3, 0.9], [0.02, 0.05, 0.01], [3.0, 2.0, 1.2]])
            .collect();
        // A merge with two stops kept, its guide's top past white, so
        // the pull is in play under a negative highlights.
        let merge = Source::Scene(Baseline::DEFAULT.with_headroom(2.0));
        let range = [-1.5, 3.5];
        let picture = merge.baseline(&Edit::default().light);
        let kept = Kept::of(range, picture, 1.0, 2.0, DISPLAY_WHITE_STOPS);
        assert!(kept.is_some());
        for (source, guided) in [(Source::SCENE, false), (merge, true)] {
            let render = |highlights: bool, picture: f32, masks: &[(f32, f32)]| {
                let mut edit = Edit::default();
                edit.set_look(toned(highlights, picture));
                let global = Baked::global(&edit, source);
                let locals: Vec<Baked> = masks
                    .iter()
                    .map(|&(v, _)| Baked::of(&toned(highlights, v)))
                    .collect();
                let on: Vec<(&Baked, f32)> = locals
                    .iter()
                    .zip(masks)
                    .map(|(b, &(_, w))| (b, w))
                    .collect();
                pixels
                    .iter()
                    .map(|&px| {
                        let reading = (px[1] / MID_GREY).log2();
                        let guide = guided.then_some((reading, range));
                        finish_pixel_with(px, &global, &on, 0.0, None, None, guide, None, None, &m)
                    })
                    .collect::<Vec<_>>()
            };
            // The same masks with nothing to their tone: what a picture
            // at `v` renders as under them, the reference each sum is
            // held to, its locals' other passes the same.
            let zeroed =
                |masks: &[(f32, f32)]| masks.iter().map(|&(_, w)| (0.0, w)).collect::<Vec<_>>();
            for highlights in [false, true] {
                for s in [1.0f32, -1.0] {
                    let what = format!("{source:?}, highlights {highlights}, sign {s}");
                    // Past it: one mask, one in part, and several
                    // overlapping, over the picture or over nothing.
                    for (picture, masks) in [
                        (1.5, vec![(1.5, 1.0)]),
                        (1.5, vec![(2.0, 1.0)]),
                        (2.0, vec![(2.0, 0.75)]),
                        (1.0, vec![(1.0, 1.0), (1.0, 1.0)]),
                        (2.0, vec![(2.0, 1.0), (2.0, 0.5), (1.0, 1.0)]),
                        (0.0, vec![(1.5, 1.0), (1.5, 1.0)]),
                    ] {
                        let masks: Vec<_> = masks.iter().map(|&(v, w)| (v * s, w)).collect();
                        assert_eq!(
                            render(highlights, picture * s, &masks),
                            render(highlights, 2.0 * s, &zeroed(&masks)),
                            "{what}: {picture} under {masks:?}"
                        );
                    }
                    // At it, the sum is the limit's own.
                    for masks in [vec![(2.0 * s, 0.5)], vec![(0.5 * s, 1.0), (0.5 * s, 1.0)]] {
                        assert_eq!(
                            render(highlights, s, &masks),
                            render(highlights, 2.0 * s, &zeroed(&masks)),
                            "{what}: {masks:?}"
                        );
                    }
                    // Just under it, the sum, and not the limit.
                    let masks = [(0.875 * s, 1.0)];
                    let under = render(highlights, s, &masks);
                    assert_eq!(
                        under,
                        render(highlights, 1.875 * s, &zeroed(&masks)),
                        "{what}"
                    );
                    assert_ne!(
                        under,
                        render(highlights, 2.0 * s, &zeroed(&masks)),
                        "{what}"
                    );
                    // Against each other, the sum.
                    let masks = [(-1.5 * s, 1.0), (-s, 0.5)];
                    assert_eq!(
                        render(highlights, 2.0 * s, &masks),
                        render(highlights, 0.0, &zeroed(&masks)),
                        "{what}"
                    );
                }
            }
        }
    }

    /// The Light section switched off is its sliders undone, not the
    /// display curve taken away: a raw with nothing done to it looks
    /// the same with the section on or off, and one with the sliders
    /// set, off, looks like one with nothing done to it (issue #9).
    #[test]
    fn the_light_switch_off_keeps_the_base_curve() {
        let m = crate::export::Space::Srgb.matrix();
        let render = |edit: &Edit| {
            let global = Baked::global(edit, Source::SCENE);
            [
                [0.0; 3],
                [0.01, 0.02, 0.005],
                [MID_GREY; 3],
                [0.6, 0.3, 0.9],
                [2.0, 1.5, 1.0],
                [8.0; 3],
            ]
            .map(|px| finish_pixel(px, &global, &[], &m))
        };
        let plain = Edit::default();
        let mut off = Edit::default();
        off.light.enabled = false;
        assert_eq!(render(&off), render(&plain));
        let mut set = Edit::default();
        set.light.exposure = 1.5;
        set.light.tone = Tone {
            contrast: 1.4,
            highlights: -1.0,
            midtones: 0.6,
            shadows: 0.8,
            whites: 0.5,
            blacks: -0.1,
        };
        assert_ne!(render(&set), render(&plain));
        set.light.enabled = false;
        assert_eq!(render(&set), render(&plain));
        // And the curve is there: mid grey is lifted past its plain
        // encoding, and far over white is white.
        let out = render(&off);
        assert!(out[2][1] > encode(MID_GREY * 2f32.powf(BASELINE_EXPOSURE)) + 0.02);
        assert!((out[5][1] - 1.0).abs() < 1e-5);
        // The dropper reads it the same way.
        let px = [0.3, 0.2, 0.1];
        let pick_of = |e: &Edit| {
            pick(
                px,
                &e.light.effective(),
                &e.mixer,
                &e.color,
                &e.bw,
                &e.tint,
                &e.curves.bake_with(&e.grading),
                Source::SCENE,
                DisplayCurve::Channels,
                None,
                FRAME_TYPICAL,
            )
            .encoded
        };
        assert_eq!(pick_of(&set), pick_of(&plain));
    }

    /// The slider at zero is the baseline: a picture with nothing done
    /// to it is the one the slider at +0.8 gave before, and the slider
    /// still moves it by the stops it says (§141).
    #[test]
    fn the_default_develop_is_the_baseline_brighter() {
        let m = crate::export::Space::Srgb.matrix();
        let (no_mix, id) = (Mixer::default(), identity());
        let at = |exposure: f32, px: f32| {
            let light = Light {
                baseline: None,
                enabled: true,
                exposure,
                tone: Tone::default(),
            };
            fp([px; 3], &light, &no_mix, &id, &m)[1]
        };
        let lifted = MID_GREY * 2f32.powf(BASELINE_EXPOSURE);
        assert!((at(0.0, MID_GREY) - at(-BASELINE_EXPOSURE, lifted)).abs() < 1e-5);
        assert!(at(0.0, MID_GREY) > at(-BASELINE_EXPOSURE, MID_GREY) + 0.05);
        assert!((at(1.0, MID_GREY) - at(0.0, MID_GREY * 2.0)).abs() < 1e-5);
    }

    /// A body with a baseline of its own is the default's picture with
    /// the difference on the slider under the shoulder (over it the
    /// display white is the body's, [`White`]); an edit that keeps the
    /// zero it was made against renders on any body as it did before
    /// the bodies had their own; a picture takes none.
    #[test]
    fn a_body_s_baseline_is_the_slider_s_zero() {
        let (make, model) = crate::testing::GFX;
        let gfx = Source::raw(make, model);
        let b = greycard_edit::baseline::for_make_model(make, model);
        assert_eq!(
            b,
            greycard_edit::baseline::for_body(Some("Fujifilm GFX 100S II"))
        );
        assert_ne!(b, BASELINE_EXPOSURE, "the GFX is in the table");
        assert_eq!(gfx, Source::Scene(Baseline::of_stops(b)));
        assert_eq!(Source::raw("Canon", "Canon EOS R5 Mark II"), Source::SCENE);
        assert_eq!(Baseline::DEFAULT.stops(), BASELINE_EXPOSURE);
        assert_eq!(Source::default(), Source::SCENE);
        let plain = Light::default();
        let kept = Light {
            baseline: Some(greycard_edit::baseline::BEFORE_BODIES),
            ..Light::default()
        };
        assert!((gfx.baseline(&plain) - b).abs() < 1e-6);
        assert_eq!(gfx.baseline(&kept), BASELINE_EXPOSURE);
        assert_eq!(Source::SCENE.baseline(&plain), BASELINE_EXPOSURE);
        assert_eq!(Source::Display.baseline(&kept), 0.0);
        // A film's print spent the Exposure on its negative: it renders
        // at any Exposure as a picture does at none, never under AgX.
        let m = crate::export::Space::Srgb.matrix();
        let mut bright = Edit::default();
        bright.light.exposure = 1.5;
        bright.display_curve = DisplayCurve::Agx;
        let print = Baked::global(&bright, Source::Film(FilmPrint::default()));
        assert_eq!(
            Source::Film(FilmPrint::default()).baseline(&bright.light),
            -1.5
        );
        assert!(!print.agx_railed() && !Source::Film(FilmPrint::default()).is_scene());
        // The film's grain stands in for ours on its print at any
        // amount; at none, or on a scene, ours is the edit's.
        let mut grainy = Edit::default();
        grainy.grain.amount = 0.5;
        assert!(grainy.film.grain && grainy.grain.acting() > 0.0);
        assert_eq!(
            picture_grain(&grainy, Source::Film(FilmPrint::default())).acting(),
            0.0
        );
        assert_eq!(
            Baked::global(&grainy, Source::Film(FilmPrint::default())).grain,
            0.0
        );
        assert_eq!(picture_grain(&grainy, Source::SCENE), grainy.grain);
        grainy.film.set_grain(0.01);
        assert_eq!(
            picture_grain(&grainy, Source::Film(FilmPrint::default())).acting(),
            0.0
        );
        grainy.film.set_grain(0.0);
        assert_eq!(
            picture_grain(&grainy, Source::Film(FilmPrint::default())),
            grainy.grain
        );
        // Its color alone is grain too, but not on a print of one color,
        // which lays none.
        grainy.film.set_grain_color(Some(0.5));
        let color = FilmPrint::default();
        assert_eq!(picture_grain(&grainy, Source::Film(color)).acting(), 0.0);
        assert_eq!(
            picture_grain(&grainy, Source::Film(color.in_one_color(true))),
            grainy.grain
        );
        let picture = Baked::global(&Edit::default(), Source::Display);
        for px in [[0.0; 3], [0.2, 0.1, 0.05], [0.5; 3], [0.9, 0.95, 1.0]] {
            assert_eq!(
                finish_pixel(px, &print, &[], &m),
                finish_pixel(px, &picture, &[], &m)
            );
        }

        let m = crate::export::Space::Srgb.matrix();
        // Under the shoulder at either baseline: under mid grey once
        // brightened by the larger.
        let under = [[0.01, 0.02, 0.005], [0.05, 0.04, 0.03], [0.09, 0.08, 0.1]];
        let render = |edit: &Edit, source: Source| {
            let global = Baked::global(edit, source);
            under.map(|px| finish_pixel(px, &global, &[], &m))
        };
        let mut moved = Edit::default();
        moved.light.exposure = b - BASELINE_EXPOSURE;
        let (a, z) = (render(&Edit::default(), gfx), render(&moved, Source::SCENE));
        for (p, q) in a.iter().zip(&z) {
            for k in 0..3 {
                assert!((p[k] - q[k]).abs() < 1e-5, "{a:?} against {z:?}");
            }
        }
        // A sidecar from before at +0.3 on a GFX frame: as it was.
        let mut before = Edit::default();
        before.light.exposure = 0.3;
        let mut kept_edit = before.clone();
        kept_edit.light.baseline = Some(greycard_edit::baseline::BEFORE_BODIES);
        assert_eq!(render(&kept_edit, gfx), render(&before, Source::SCENE));
    }

    /// The display white is placed where the frame's baseline puts the
    /// sensor's clip: on a GFX 100S II frame at its default a channel
    /// at the clip is white under either curve, as it is on a body at
    /// the default baseline, and as it was not when the white stayed at
    /// the default's. At the default it is the constants, to the bit.
    /// With the clip lower the Whites slider's pole comes nearer: at +2
    /// the white sits 0.99 stops short of it (1.27 at the default),
    /// still past the slider's top.
    #[test]
    fn a_body_s_clip_is_white_at_its_baseline() {
        let (make, model) = crate::testing::GFX;
        let gfx = Source::raw(make, model);
        let b = greycard_edit::baseline::for_make_model(make, model);
        assert_eq!(White::at(BASELINE_EXPOSURE), White::default_white());
        let w = White::at(b);
        assert!((w.stops - (SCENE_WHITE_STOPS + b)).abs() < 1e-6);
        assert!((tone_at(w.white * 0.9999, w.stops, w.white, w.gain) - 1.0).abs() < 1e-3);
        assert_eq!(White::at(b), w, "made once and kept");
        assert!(
            w.stops - WHITES_RANGE.1 - WHITES_PIVOT.1 > 0.25,
            "the pole held off"
        );
        let m = crate::export::Space::Srgb.matrix();
        let clip = MID_GREY * 2f32.powf(SCENE_WHITE_STOPS);
        for curve in DisplayCurve::ALL {
            let edit = Edit {
                display_curve: curve,
                ..Edit::default()
            };
            let at = |source: Source, px: [f32; 3]| {
                finish_pixel(px, &Baked::global(&edit, source), &[], &m)
            };
            for source in [gfx, Source::SCENE] {
                let out = at(source, [clip; 3]);
                assert!(
                    out.iter().all(|v| *v >= 1.0 - 0.5 / 255.0),
                    "{curve:?} {out:?}"
                );
            }
            if curve == DisplayCurve::Channels {
                let out = at(gfx, [clip, 0.3, 0.2]);
                assert!(out[0] >= 1.0 - 0.5 / 255.0, "{out:?}");
            }
            // Through the default's white, a GFX clip fell short.
            let short =
                Source::SCENE.curve_at([clip * 2f32.powf(b); 3], curve, &White::default_white());
            assert!(short[1] < 0.99, "{curve:?} {short:?}");
        }
    }

    /// A body at the default baseline, and an older edit that keeps it
    /// on a body with its own, render as before the bodies had their
    /// own, to the bit: the same whites, the same curve, everywhere up
    /// to past the clip, under both curves and with the tone sliders
    /// set.
    #[test]
    fn the_default_baseline_renders_to_the_bit_as_before() {
        let (make, model) = crate::testing::GFX;
        let m = crate::export::Space::Srgb.matrix();
        let pixels: Vec<[f32; 3]> = (0..60)
            .map(|i| {
                let v = 0.002 * 1.17f32.powi(i);
                [v, v * 0.7, v * 1.3]
            })
            .collect();
        for curve in DisplayCurve::ALL {
            let mut edit = Edit {
                display_curve: curve,
                ..Edit::default()
            };
            edit.light.exposure = 0.4;
            edit.light.tone.whites = 1.5;
            edit.light.tone.highlights = -0.7;
            let mut kept = edit.clone();
            kept.light.baseline = Some(greycard_edit::baseline::BEFORE_BODIES);
            let bits = |edit: &Edit, source: Source| -> Vec<u32> {
                let global = Baked::global(edit, source);
                pixels
                    .iter()
                    .flat_map(|px| finish_pixel(*px, &global, &[], &m))
                    .map(f32::to_bits)
                    .collect()
            };
            let before = bits(&edit, Source::SCENE);
            assert_eq!(
                bits(&edit, Source::raw("Canon", "Canon EOS R5 Mark II")),
                before
            );
            assert_eq!(bits(&kept, Source::raw(make, model)), before);
            // The reference: the default's constants, through the
            // functions that never take a white.
            let global = Baked::global(&edit, Source::SCENE);
            for px in &pixels {
                let p = pick(
                    *px,
                    &global.light,
                    &global.mixer,
                    &global.color,
                    &global.bw,
                    &global.tint,
                    &global.curves,
                    Source::SCENE,
                    curve,
                    None,
                    FRAME_TYPICAL,
                );
                let q = pick(
                    *px,
                    &kept.light,
                    &global.mixer,
                    &global.color,
                    &global.bw,
                    &global.tint,
                    &global.curves,
                    Source::raw(make, model),
                    curve,
                    None,
                    FRAME_TYPICAL,
                );
                assert_eq!(p, q);
            }
            let tone_ref = shape([0.9, 0.5, 0.2], &edit.light.tone, None, typical())
                .map(|x| tone(x).to_bits());
            let white = White::default_white();
            let tone_new = shape_at(
                [0.9, 0.5, 0.2],
                &edit.light.tone,
                None,
                typical(),
                None,
                white.stops,
            )
            .map(|x| tone_at(x, white.stops, white.white, white.gain).to_bits());
            assert_eq!(tone_ref, tone_new);
        }
    }

    /// A picture that is not a raw has had its baseline and its curve
    /// from whatever rendered it: with nothing done to it, it comes out
    /// as it went in; a stop of exposure is still a stop; the Light
    /// sliders still act; and the droppers read it the same way.
    #[test]
    fn a_rendered_picture_takes_no_baseline_and_no_curve() {
        let m = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
        let picture = |tone: Tone, exposure: f32| Baked {
            light: Light {
                baseline: None,
                enabled: true,
                exposure,
                tone,
            },
            source: Source::Display,
            ..Baked::global(&Edit::default(), Source::Display)
        };
        let plain = picture(Tone::default(), 0.0);
        for px in [
            [0.0; 3],
            [0.02, 0.05, 0.01],
            [MID_GREY; 3],
            [0.6, 0.3, 0.9],
            [1.0; 3],
        ] {
            let out = finish_pixel(px, &plain, &[], &m);
            for k in 0..3 {
                assert!((out[k] - encode(px[k])).abs() < 1e-5, "{px:?} {out:?}");
            }
            let picked = pick(
                px,
                &plain.light,
                &plain.mixer,
                &plain.color,
                &plain.bw,
                &plain.tint,
                &plain.curves,
                Source::Display,
                DisplayCurve::Channels,
                None,
                FRAME_TYPICAL,
            );
            for k in 0..3 {
                assert!(
                    (picked.encoded[k] - out[k]).abs() < 1e-5,
                    "{picked:?} {out:?}"
                );
            }
        }
        let up = finish_pixel([0.1; 3], &picture(Tone::default(), 1.0), &[], &m);
        assert!((up[1] - encode(0.2)).abs() < 1e-5, "{up:?}");
        let hard = Tone {
            contrast: 1.5,
            ..Tone::default()
        };
        let a = finish_pixel(grey_at(1.0), &picture(hard, 0.0), &[], &m);
        assert!(a[1] > encode(MID_GREY * 2.0) + 0.02, "{a:?}");
        // The same scene as a raw is brighter and through the curve.
        let raw = Baked {
            source: Source::SCENE,
            ..plain.clone()
        };
        assert!(finish_pixel([MID_GREY; 3], &raw, &[], &m)[1] > encode(MID_GREY) + 0.05);
    }

    /// The highlights span of a typical frame at the default develop.
    fn typical() -> [f32; 2] {
        highlights_span(FRAME_TYPICAL, BASELINE_EXPOSURE, 1.0)
    }

    fn grey_at(stops: f32) -> [f32; 3] {
        [MID_GREY * 2f32.powf(stops); 3]
    }

    #[test]
    fn the_shifts_act_where_they_say() {
        let base = Tone::default();
        // What each gives where it is strongest, where it is nothing,
        // and the share of it mid grey takes: in a typical frame, whose
        // median sits 0.9 stops under grey and its top 1.9 over,
        // highlights peaks three quarters of the way up, eases back
        // towards the top (§146) and reaches under the median (§250), so
        // mid grey, the frame's upper mid-tones, takes two thirds of the
        // peak; shadows is full three and a half stops under grey and
        // nothing at it.
        for (field, at, peak, elsewhere, at_grey) in [
            ("highlights", 1.2, 0.42, -2.0, 0.2672),
            ("shadows", -3.5, 1.0, 0.0, 0.0),
        ] {
            let mut t = base;
            match field {
                "highlights" => t.highlights = 1.0,
                _ => t.shadows = 1.0,
            }
            // Its strongest, in stops, at a slider of one.
            let full = shape(grey_at(at), &t, None, typical())[1];
            assert!(
                ((full / shape(grey_at(at), &base, None, typical())[1]).log2() - peak).abs() < 0.01,
                "{field}: {full}"
            );
            // Nothing beyond its reach.
            assert_eq!(
                shape(grey_at(elsewhere), &t, None, typical()),
                shape(grey_at(elsewhere), &base, None, typical()),
                "{field}"
            );
            let grey = shape(grey_at(0.0), &t, None, typical())[1]
                / shape(grey_at(0.0), &base, None, typical())[1];
            assert!(
                (grey.log2() - at_grey).abs() < 2e-3,
                "{field} at grey: {grey}"
            );
        }
        // A color keeps its channel ratios through a shift.
        let t = Tone {
            highlights: -1.0,
            ..base
        };
        let c = shape([0.6, 0.4, 0.2], &t, None, typical());
        assert!(
            (c[0] / c[1] - 1.5).abs() < 1e-4 && (c[1] / c[2] - 2.0).abs() < 1e-4,
            "{c:?}"
        );
        // The black point: crushing puts that value at zero and holds
        // scene white.
        let crush = Tone {
            blacks: -0.2,
            ..base
        };
        assert_eq!(shape([MID_GREY * 0.2; 3], &crush, None, typical())[1], 0.0);
        assert!((shape([1.0; 3], &crush, None, typical())[1] - 1.0).abs() < 1e-6);
    }

    /// The shoulder reaches white where the raw clips, with the baseline
    /// in: nothing moves up to mid grey, the curve rises all the way,
    /// and the constants are what they name (§145).
    #[test]
    fn the_shoulder_reaches_white_at_the_sensors_clip() {
        let white = MID_GREY * 2f32.powf(DISPLAY_WHITE_STOPS);
        assert!((DISPLAY_WHITE - white).abs() < 1e-4, "{white}");
        assert!((aces(DISPLAY_WHITE) * SHOULDER_GAIN - 1.0).abs() < 1e-5);
        assert!((tone(DISPLAY_WHITE * 0.9999) - 1.0).abs() < 1e-3);
        for x in [0.0, 0.001, 0.02, 0.1, MID_GREY] {
            assert_eq!(tone(x), aces(x), "{x}");
        }
        // The raw's clip under the default develop: what the fit alone
        // showed as 0.90 of white is white.
        let clip = MID_GREY * 2f32.powf(SCENE_WHITE_STOPS) * 2f32.powf(BASELINE_EXPOSURE);
        assert!(aces(clip) < 0.9 && (tone(clip) - 1.0).abs() < 1e-3);
        let mut last = 0.0;
        for i in 0..=2000 {
            let x = MID_GREY * 2f32.powf(-10.0 + i as f32 * 0.01);
            let y = tone(x);
            assert!(y >= last, "turns back at {x}");
            last = y;
        }
    }

    /// Lifting the blacks is a toe, not a veil (§143, §144): black
    /// stays black, the deep shadows take the full lift in stops, the
    /// lift fades through the mid-tones and is gone a stop and a half
    /// over grey, and a color keeps its channel ratios.
    #[test]
    fn a_blacks_lift_opens_the_shadows_without_a_veil() {
        let lift = Tone {
            blacks: BLACKS_TOP,
            ..Tone::default()
        };
        let stops = |at: f32| {
            let v = MID_GREY * 2f32.powf(at);
            (shape([v; 3], &lift, None, typical())[1] / v).log2()
        };
        assert_eq!(shape([0.0; 3], &lift, None, typical()), [0.0; 3]);
        for deep in [-12.0, -8.0, -5.0] {
            assert!(
                (stops(deep) - BLACKS_LIFT).abs() < 1e-4,
                "{deep}: {}",
                stops(deep)
            );
        }
        assert!(
            stops(-3.0) > 0.8 && stops(-3.0) < BLACKS_LIFT,
            "{}",
            stops(-3.0)
        );
        assert!(stops(-1.7) > 0.4 && stops(-1.7) < 0.8, "{}", stops(-1.7));
        assert!(stops(BLACKS_RAMP.1).abs() < 1e-5);
        assert!(stops(2.47).abs() < 1e-5, "scene white is held");
        let half = Tone {
            blacks: BLACKS_TOP / 2.0,
            ..Tone::default()
        };
        let v = MID_GREY / 64.0;
        let at_half = (shape([v; 3], &half, None, typical())[1] / v).log2();
        assert!((at_half - BLACKS_LIFT / 2.0).abs() < 1e-4, "{at_half}");
        let c = shape([0.012, 0.006, 0.003], &lift, None, typical());
        assert!(
            (c[0] / c[1] - 2.0).abs() < 1e-4 && (c[1] / c[2] - 2.0).abs() < 1e-4,
            "{c:?}"
        );
    }

    #[test]
    fn every_corner_of_the_tone_controls_is_monotonic() {
        // §19's guard: no combination of the sliders at their limits
        // turns the curve back on itself, so a brighter scene value is
        // never a darker pixel. Each shift has a peak slope under one
        // at its limit (shadows 0.86, midtones 0.75, highlights 0.875)
        // and each reads where the one before put the region; the
        // white point is a power over 0.41 at its limit; the black
        // point is linear and the shoulder rises. So it holds on all
        // thirty-two corners, read
        // from the pixel's own luminance, which is the fallback path
        // and the one that can fold at all: read from the guide, a
        // shift is one constant across a region. At the default's
        // display white and at the GFX 100S II's, nearer grey, under
        // both curves.
        let m = crate::export::Space::Srgb.matrix();
        let no_mix = Mixer::default();
        let id = identity();
        let (make, model) = crate::testing::GFX;
        for (source, curve, corner) in [Source::SCENE, Source::raw(make, model)]
            .into_iter()
            .flat_map(|s| DisplayCurve::ALL.map(|c| (s, c)))
            .flat_map(|(s, c)| (0..32u32).map(move |k| (s, c, k)))
        {
            let sign = |bit: u32| if corner & (1 << bit) != 0 { 1.0 } else { -1.0 };
            let tone = Tone {
                highlights: 2.0 * sign(0),
                shadows: 2.0 * sign(1),
                whites: 2.0 * sign(2),
                blacks: 0.3 * sign(3),
                midtones: 2.0 * sign(4),
                ..Tone::default()
            };
            let light = Light {
                baseline: None,
                enabled: true,
                exposure: 0.0,
                tone,
            };
            let global = Baked {
                light,
                mixer: no_mix,
                color: Color::default(),
                bw: BlackWhite::OFF,
                tint: Tint::OFF,
                curves: id,
                source,
                display_curve: curve,
                profile_tone: None,
                white: None,
                detail: [0.0; 5],
                output_share: 0.0,
                output_radius: None,
                output_threshold: None,
                output_sharpen: OutputSharpen::default(),
                vignette_shown: false,
                grain: 0.0,
            };
            let mut last = -1.0;
            for i in 0..=1400 {
                let stops = -8.0 + i as f32 * 0.01;
                let v = finish_pixel(grey_at(stops), &global, &[], &m)[1];
                assert!(
                    v + 1e-6 >= last,
                    "{source:?} {curve:?} {tone:?} turns back at {stops} stops"
                );
                last = v;
            }
        }
    }

    #[test]
    fn no_frame_range_turns_the_shifts_back() {
        // The corners above at a typical frame's span; this at every
        // span a frame can give, the least to the most and its foot
        // from deep in the shadows to over white, where the highlights
        // ramp can sit on the steepest part of the shadows' (§250).
        // Shadows then highlights on where shadows put the region, each
        // with a slope under one, so the sum of the two never turns the
        // curve back. Whites after them, its pivot the span's foot
        // held, a power with an exponent over 0.41 wherever that is,
        // so the four corners of highlights and whites, with shadows
        // either way, hold too. Read from the pixel's own luminance,
        // the path that can fold. At the default's display white and at
        // the GFX 100S II's, nearer grey, where the whites' pole is.
        // Midtones between shadows and highlights, on the same span,
        // at both its limits on every corner of the other three.
        let (make, model) = crate::testing::GFX;
        let gfx = White::at(greycard_edit::baseline::for_make_model(make, model)).stops;
        for (white, corner) in [DISPLAY_WHITE_STOPS, gfx]
            .into_iter()
            .flat_map(|w| (0..16u32).map(move |k| (w, k)))
        {
            let sign = |bit: u32| if corner & (1 << bit) != 0 { 1.0 } else { -1.0 };
            let tone = Tone {
                highlights: 2.0 * sign(0),
                shadows: 2.0 * sign(1),
                whites: 2.0 * sign(2),
                midtones: 2.0 * sign(3),
                ..Tone::default()
            };
            for width in [HIGHLIGHTS_SPAN.0, 2.0, 2.8, HIGHLIGHTS_SPAN.1] {
                for k in 0..=24 {
                    let span = [-6.0 + k as f32 * 0.5, width];
                    let mut last = -1.0;
                    for i in 0..=1400 {
                        let stops = -8.0 + i as f32 * 0.01;
                        let v = shape_at(grey_at(stops), &tone, None, span, None, white)[1];
                        assert!(
                            v >= last,
                            "{tone:?} at {span:?}, white {white}, turns back at {stops} stops"
                        );
                        last = v;
                    }
                }
            }
        }
    }

    /// The region shifts' map in stops, on the pixel's own luminance:
    /// what `shape` makes of a grey `stops` over mid grey, in stops,
    /// with the white and black points left out.
    fn shifted(tone: &Tone, span: [f32; 2], stops: f32) -> f32 {
        let t = Tone {
            whites: 0.0,
            blacks: 0.0,
            ..*tone
        };
        (shape(grey_at(stops), &t, None, span)[1] / MID_GREY).log2()
    }

    /// Midtones moves the middle of the frame and holds its ends: at
    /// zero it is nothing, to the bit; it is full half a stop under the
    /// foot of the span (the frame's median), 0.4375 of a stop a stop
    /// of slider; nothing 1.75 stops either side of that, so nothing at
    /// the frame's top and past it; and it finds the middle of a
    /// low-key frame, a typical one, and a high-key one alike, by the
    /// frame's range.
    #[test]
    fn midtones_moves_the_middle_and_holds_the_ends() {
        let none = Tone::default();
        // Zero is the identity bit for bit, alone and beside the rest.
        let busy = Tone {
            contrast: 1.2,
            highlights: -1.0,
            shadows: 0.7,
            whites: -0.5,
            blacks: -0.05,
            ..none
        };
        let zero = Tone {
            midtones: 0.0,
            ..busy
        };
        for i in 0..=1200 {
            let stops = -8.0 + i as f32 * 0.01;
            let c = [0.6, 0.4, 0.2].map(|v| v * 2f32.powf(stops));
            assert_eq!(
                shape(c, &zero, None, typical()).map(f32::to_bits),
                shape(c, &busy, None, typical()).map(f32::to_bits)
            );
        }
        // The frames' ranges in scene stops, at no exposure: a low-key
        // interior five and a half stops from its median to its lamps,
        // a typical frame at the default develop, and a high-key frame
        // whose whole range sits within a stop over grey.
        for (name, range, exposure) in [
            ("low-key", [-4.67, 0.97], 0.0),
            ("typical", FRAME_TYPICAL, BASELINE_EXPOSURE),
            ("high-key", [0.4, 1.2], 0.0),
        ] {
            let span = highlights_span(range, exposure, 1.0);
            let [foot, width] = span;
            let median = range[0] + exposure;
            let top = range[1] + exposure;
            for m in [-2.0, -1.0, 1.0, 2.0] {
                let t = Tone {
                    midtones: m,
                    ..none
                };
                let moved = |stops: f32| shifted(&t, span, stops) - stops;
                // Full half a stop under the foot: 0.4375 of a stop a
                // stop of slider.
                let full = foot - MIDTONES_UNDER_FOOT;
                assert!(
                    (moved(full) - m * MIDTONES_PEAK).abs() < 1e-4,
                    "{name} {m}: {}",
                    moved(full)
                );
                // Nothing the reach under it, nor deeper; black is black.
                for under in [MIDTONES_REACH, 3.0, 6.0] {
                    assert!(moved(full - under).abs() < 1e-5, "{name} {m} {under}");
                }
                assert_eq!(shape([0.0; 3], &t, None, span), [0.0; 3]);
                // Nothing the reach over it, nor higher: the span is
                // never narrower than the reach over its foot, so the
                // frame's top is never moved.
                for over in [MIDTONES_REACH, MIDTONES_REACH + 1.0, 8.0] {
                    assert!(moved(full + over).abs() < 1e-5, "{name} {m} {over}");
                }
                assert!(width > MIDTONES_REACH - MIDTONES_UNDER_FOOT, "{name}");
                assert!(moved(top).abs() < 1e-5, "{name} {m}");
                // The middle moves more than anything else.
                for k in 0..=80 {
                    let s = foot - 4.0 + k as f32 * 0.1;
                    assert!(moved(s).abs() <= moved(full).abs() + 1e-5, "{name} {m} {s}");
                }
            }
            // The foot is the frame's median where the span is its own.
            if (HIGHLIGHTS_SPAN.0..=HIGHLIGHTS_SPAN.1).contains(&(top - median)) {
                assert!((foot - median).abs() < 1e-5, "{name}");
            }
            let t = Tone {
                midtones: 2.0,
                ..none
            };
            let at = |s: f32| shifted(&t, span, s) - s;
            eprintln!(
                "{name}: foot {foot:.2}, width {width:.2}; at +2 half a stop under the foot \
                 {:.3}, the foot {:.3}, the median {:.3}, grey {:.3}, a stop under the foot \
                 {:.3}, a stop over {:.3}, the top {:.3}",
                at(foot - MIDTONES_UNDER_FOOT),
                at(foot),
                at(median),
                at(0.0),
                at(foot - 1.0),
                at(foot + 1.0),
                at(top)
            );
        }
        // The typical frame by the numbers, at the slider's limit:
        // 0.875 of a stop half a stop under its median, 0.70 at the
        // median and a stop under it alike, a tenth at mid grey, a
        // twentieth a stop over the median, and nothing where the
        // highlights peak nor at the top.
        let t = Tone {
            midtones: 2.0,
            ..none
        };
        let at = |s: f32| shifted(&t, typical(), s) - s;
        assert!((at(-1.4) - 0.875).abs() < 1e-4, "{}", at(-1.4));
        assert!((at(-0.9) - 0.7015).abs() < 1e-3, "{}", at(-0.9));
        assert!((at(-1.9) - 0.7015).abs() < 1e-3, "{}", at(-1.9));
        assert!((at(0.0) - 0.091).abs() < 2e-3, "{}", at(0.0));
        assert!((at(0.1) - 0.0485).abs() < 2e-3, "{}", at(0.1));
        assert!(at(1.2).abs() < 1e-5, "{}", at(1.2));
        assert!(at(1.9).abs() < 1e-5, "{}", at(1.9));
        // A color keeps its channel ratios.
        let c = shape([0.06, 0.04, 0.02], &t, None, typical());
        assert!(
            (c[0] / c[1] - 1.5).abs() < 1e-4 && (c[1] / c[2] - 2.0).abs() < 1e-4,
            "{c:?}"
        );
        // A summed midtones past the slider's limit, a mask's over the
        // picture's, is held there.
        let past = Tone {
            midtones: 3.5,
            ..none
        };
        assert_eq!(
            shape(grey_at(-0.9), &past, None, typical()),
            shape(grey_at(-0.9), &t, None, typical())
        );
    }

    /// The least slope of the three region shifts' map over every
    /// corner of shadows, midtones, and highlights at their limits and
    /// every span the frame's range can give: what the monotonic
    /// sweeps hold is positive with this margin.
    #[test]
    fn the_region_shifts_keep_a_margin_on_every_corner() {
        let mut least = (f32::MAX, Tone::default(), [0.0; 2], 0.0);
        let mut least_without = f32::MAX;
        for corner in 0..8u32 {
            let sign = |bit: u32| if corner & (1 << bit) != 0 { 1.0 } else { -1.0 };
            for with in [true, false] {
                let tone = Tone {
                    highlights: 2.0 * sign(0),
                    shadows: 2.0 * sign(1),
                    midtones: if with { 2.0 * sign(2) } else { 0.0 },
                    ..Tone::default()
                };
                for width in [HIGHLIGHTS_SPAN.0, 2.0, 2.8, HIGHLIGHTS_SPAN.1] {
                    for k in 0..=48 {
                        let span = [-6.0 + k as f32 * 0.25, width];
                        let step = 0.005;
                        let mut last = shifted(&tone, span, -9.0);
                        for i in 1..=3200 {
                            let s = -9.0 + i as f32 * step;
                            let v = shifted(&tone, span, s);
                            let slope = (v - last) / step;
                            if with && slope < least.0 {
                                least = (slope, tone, span, s);
                            }
                            if !with {
                                least_without = least_without.min(slope);
                            }
                            last = v;
                        }
                    }
                }
            }
        }
        eprintln!(
            "least slope with midtones {:.4} ({:?} at {:?}, {:.2} stops); without {least_without:.4}",
            least.0, least.1, least.2, least.3
        );
        // Each step's own least: shadows 0.14, midtones 0.25,
        // highlights 0.125; the product is the floor, and the sweep
        // finds 0.017 against 0.020 without midtones, shadows and
        // midtones at +2 and highlights at -2 on the least span, just
        // over where the midtones bell is full, where each is falling
        // at once.
        assert!(least.0 > 0.14 * 0.25 * 0.125, "{least:?}");
        assert!(least_without > 0.14 * 0.125, "{least_without}");
    }

    #[test]
    fn the_highlights_span_is_the_frames_own_held_to_its_least_and_most() {
        // A typical frame: from its median to its top, at the
        // default develop.
        let [foot, width] = highlights_span(FRAME_TYPICAL, BASELINE_EXPOSURE, 1.0);
        assert!(
            (foot + 0.9).abs() < 1e-5 && (width - 2.8).abs() < 1e-5,
            "{foot} {width}"
        );
        // The picture's exposure moves the span with the frame, so the
        // same regions take the same share; its contrast scales it.
        let up = highlights_span(FRAME_TYPICAL, BASELINE_EXPOSURE + 1.0, 1.0);
        assert!((up[0] - foot - 1.0).abs() < 1e-5 && (up[1] - width).abs() < 1e-5);
        let steep = highlights_span(FRAME_TYPICAL, BASELINE_EXPOSURE, 1.2);
        assert!((steep[1] - 1.2 * width).abs() < 1e-5, "{steep:?}");
        // A flat frame, the watch's 0.8 stops, takes the least span,
        // hung from its top, so its median is half way up the rise.
        let flat = highlights_span([-0.42, 0.38], 0.0, 1.0);
        assert!(
            (flat[0] - (0.38 - HIGHLIGHTS_SPAN.0)).abs() < 1e-5,
            "{flat:?}"
        );
        assert!(highlights_weight(-0.42, flat) > 0.6 * HIGHLIGHTS_PEAK);
        // A low-key frame, five and a half stops from its median to
        // its lamps, the most: its median is under the ramp's foot.
        let deep = highlights_span([-4.67, 0.97], 0.0, 1.0);
        assert!((deep[1] - HIGHLIGHTS_SPAN.1).abs() < 1e-5, "{deep:?}");
        assert_eq!(highlights_weight(-4.67, deep), 0.0);
        // A typical frame's median takes a fifth of the peak, and a
        // region a stop under it nothing.
        let t = [foot, width];
        let at_median = highlights_weight(foot, t) / HIGHLIGHTS_PEAK;
        assert!((at_median - 0.1983).abs() < 1e-3, "{at_median}");
        assert_eq!(highlights_weight(foot - 1.0, t), 0.0);
        // Over the top it holds what the ease leaves.
        let past = highlights_weight(foot + 2.0 * width, t);
        assert!((past - HIGHLIGHTS_PEAK * (1.0 - HIGHLIGHTS_EASE_DEPTH)).abs() < 1e-6);
    }

    /// The greys our display curve prints, as a film at `stops` would.
    fn print_like_ours(stops: f32) -> Source {
        Source::Film(FilmPrint::of(
            stops,
            FilmPrint::GREYS.map(|g| (tone(MID_GREY * g.exp2()) / MID_GREY).log2()),
        ))
    }

    /// Shadows and Whites over a film's print move the regions they
    /// move with no film, at the Exposure the film was given: on a dark
    /// room, its regions in stops before any exposure, printed by our
    /// own display curve, a print with a real one's contrast.
    #[test]
    fn shadows_and_whites_act_on_a_print_where_they_do_on_the_scene() {
        let range = [-3.18, 0.7];
        let m = crate::export::Space::Srgb.matrix();
        for exposure in [0.0f32, 1.0] {
            let mut edit = Edit::default();
            edit.light.exposure = exposure;
            let stops = Source::SCENE.baseline(&edit.light) + exposure;
            for (what, tone_of) in [
                (
                    "shadows",
                    Tone {
                        shadows: 2.0,
                        ..Tone::default()
                    },
                ),
                (
                    "whites",
                    Tone {
                        whites: 2.0,
                        ..Tone::default()
                    },
                ),
            ] {
                for region in [-5.0f32, -3.6, -2.0, -0.3, 0.7] {
                    let moved = |source: Source, px: [f32; 3]| {
                        let shown = |t: Tone| {
                            let mut e = edit.clone();
                            e.light.tone = t;
                            let global = Baked::global(&e, source);
                            let guide = Some((region, range));
                            finish_pixel_with(
                                px,
                                &global,
                                &[],
                                0.0,
                                None,
                                None,
                                guide,
                                None,
                                None,
                                &m,
                            )[1]
                        };
                        (shown(tone_of) - shown(Tone::default())) * 255.0
                    };
                    let scene = moved(Source::SCENE, grey_at(region));
                    let printed = grey_at(region + stops).map(tone);
                    let print = moved(print_like_ours(stops), printed);
                    assert_eq!(
                        scene > 2.0,
                        print > 2.0,
                        "{what} at {region}, exposure {exposure}: {scene} {print}"
                    );
                }
            }
        }
    }

    /// A mask that changes the contrast reads its region on a film's
    /// print as with no film: the reading takes the mask's contrast and
    /// the span the picture's, the film's stops in both. Over a film
    /// that only exposed the picture, each slider makes what it makes
    /// of the picture under that Exposure.
    #[test]
    fn a_masks_contrast_reads_a_print_as_it_reads_the_picture() {
        let m = crate::export::Space::Srgb.matrix();
        let range = [-3.18, 0.7];
        let stops = 1.3f32;
        let film = Source::Film(FilmPrint::of(stops, FilmPrint::GREYS));
        let mut moved = [0; 4];
        for contrast in [0.6f32, 1.5] {
            for (slider, moved) in moved.iter_mut().enumerate() {
                for region in [-5.0f32, -3.6, -2.0, -0.9, -0.3, 0.7] {
                    let shown = |source: Source, by: f32| {
                        let mut e = Edit::default();
                        let mut px = grey_at(region);
                        if source.is_film() {
                            px = grey_at(region + stops);
                        } else {
                            e.light.exposure = stops;
                        }
                        e.light.tone.contrast = 1.2;
                        let mut look = Look::default();
                        look.light.tone.contrast = contrast;
                        let t = &mut look.light.tone;
                        *[
                            &mut t.shadows,
                            &mut t.midtones,
                            &mut t.highlights,
                            &mut t.whites,
                        ][slider] = by;
                        let (global, local) = (Baked::global(&e, source), Baked::of(&look));
                        let guide = Some((region, range));
                        let locals = [(&local, 1.0)];
                        finish_pixel_with(
                            px, &global, &locals, 0.0, None, None, guide, None, None, &m,
                        )[1]
                    };
                    let (off, on) = (shown(Source::Display, 1.0), shown(film, 1.0));
                    assert!(
                        (off - on).abs() < 1e-4,
                        "slider {slider}, contrast {contrast}, at {region}: {off} {on}"
                    );
                    if (on - shown(film, 0.0)).abs() > 0.01 {
                        *moved += 1;
                    }
                }
            }
        }
        assert!(moved.iter().all(|n| *n > 0), "{moved:?}");
    }

    /// Whites down over a print never folds the tones, wherever the
    /// print has the scene's pivot.
    #[test]
    fn whites_down_on_a_print_keeps_the_tones_in_order() {
        for lift in [0.0f32, 0.6, 3.0] {
            let source = Source::Film(FilmPrint::of(0.8, FilmPrint::GREYS.map(|g| g + lift)));
            for contrast in [0.5f32, 1.0, 2.0] {
                let pivot = source.whites_pivot([0.0, 1.6], contrast);
                assert!(pivot <= PRINT_PIVOT_TOP);
                let t = Tone {
                    whites: WHITES_RANGE.0,
                    ..Tone::default()
                };
                let mut last = f32::MIN;
                for i in -600..=330 {
                    let px = grey_at(i as f32 / 100.0);
                    let v = shape_pivoted(
                        px,
                        &t,
                        None,
                        [0.0, 1.6],
                        pivot,
                        None,
                        DISPLAY_WHITE_STOPS,
                        false,
                    )[1];
                    assert!(v >= last, "{lift} {contrast} at {i}: {v} under {last}");
                    last = v;
                }
            }
        }
    }

    /// What the tone shape makes of a scene and of a picture, as it was
    /// before a film's print had stops of its own to read.
    #[test]
    fn a_picture_with_no_film_is_as_it_was() {
        let m = crate::export::Space::Srgb.matrix();
        let mut got = Vec::new();
        for source in [Source::SCENE, Source::Display] {
            for (exposure, contrast) in [(0.0f32, 1.0f32), (1.0, 1.3)] {
                for region in [-3.6f32, -1.5, 0.2] {
                    let mut e = Edit::default();
                    e.light.exposure = exposure;
                    e.light.tone = Tone {
                        contrast,
                        shadows: 1.0,
                        midtones: -0.5,
                        highlights: 0.8,
                        whites: 1.2,
                        ..Tone::default()
                    };
                    let global = Baked::global(&e, source);
                    let guide = Some((region, [-1.9, 0.9]));
                    let px = grey_at(region);
                    got.push(
                        finish_pixel_with(px, &global, &[], 0.0, None, None, guide, None, None, &m)
                            [1],
                    );
                }
            }
        }
        let was = [
            0.20104644, 0.4687829, 0.92520446, 0.2578375, 0.64303315, 0.99999815, 0.17429209,
            0.3705187, 0.69065094, 0.19605568, 0.39908636, 0.99999994,
        ];
        for (i, (g, w)) in got.iter().zip(was).enumerate() {
            assert!((g - w).abs() < 1e-5, "case {i}: {g} was {w}; {got:?}");
        }
        assert_eq!(got.len(), was.len());
    }

    /// A flat region of a merge with `headroom` stops kept, at
    /// `reading` stops over mid grey as the finish reads it, under
    /// `highlights`: its encoded luminance, the frame's median reading
    /// `median` and its top `top`.
    fn region_of(headroom: f32, reading: f32, median: f32, top: f32, highlights: f32) -> f32 {
        let source = Source::Scene(Baseline::DEFAULT.with_headroom(headroom));
        let mut edit = Edit::default();
        edit.light.tone.highlights = highlights;
        let global = Baked::global(&edit, source);
        let exposure = source.baseline(&edit.light);
        let scene = |r: f32| r - exposure;
        let px = grey_at(scene(reading));
        let m = crate::export::Space::Srgb.matrix();
        let out = finish_pixel_with(
            px,
            &global,
            &[],
            0.0,
            None,
            None,
            Some((scene(reading), [scene(median), scene(top)])),
            None,
            None,
            &m,
        );
        LUMA[0] * out[0] + LUMA[1] * out[1] + LUMA[2] * out[2]
    }

    #[test]
    fn highlights_brings_a_merges_kept_range_under_white() {
        let white = DISPLAY_WHITE_STOPS;
        for headroom in [0.5, 1.5, 2.92, 4.0, 6.0] {
            for median in [-3.0, -0.5, 0.5, 2.0] {
                let top = white + headroom;
                // At -100 the merge's top lands where the clip of a frame
                // with no headroom does: the frame's top at display
                // white, its median where the merge's is.
                let merged = region_of(headroom, top, median, top, -2.0);
                let plain = region_of(0.0, white, median, white, -2.0);
                assert!(
                    (merged - plain).abs() < 1e-5,
                    "{headroom} stops, median {median}: {merged} against {plain}"
                );
                assert!(plain < 0.99, "under white: {plain}");
                // And what sits at the pull's knee or under it is
                // where it is on that frame: the two spans are one.
                let knee = white - HIGHLIGHTS_SPAN.0;
                for under in [0.0, 0.5, 2.0] {
                    let at = knee - under;
                    let (a, b) = (
                        region_of(headroom, at, median, top, -2.0),
                        region_of(0.0, at, median, white, -2.0),
                    );
                    assert!((a - b).abs() < 1e-5, "{headroom} at {at}: {a} against {b}");
                }
                // The travel brings the top down a little at every step,
                // none of it a jump.
                let mut last = region_of(headroom, top, median, top, 0.0);
                for k in 1..=40 {
                    let h = -2.0 * k as f32 / 40.0;
                    let now = region_of(headroom, top, median, top, h);
                    assert!(now <= last + 1e-6, "{headroom} at {h}: {now} over {last}");
                    assert!(last - now < 0.02, "{headroom} at {h}: {last} to {now}");
                    last = now;
                }
                // The positive travel is the ramp's alone.
                let range = [median, top];
                let span = highlights_span(range, 0.0, 1.0);
                let kept = Kept::of(range, 0.0, 1.0, headroom, white);
                assert!(kept.is_some());
                let up = Tone {
                    highlights: 1.0,
                    ..Tone::default()
                };
                for at in [median, white, top] {
                    assert_eq!(
                        shape_at(grey_at(at), &up, Some(at), span, kept, white),
                        shape_at(grey_at(at), &up, Some(at), span, None, white)
                    );
                }
            }
        }
    }

    #[test]
    fn a_frame_without_headroom_takes_no_pull() {
        assert_eq!(
            Kept::of(FRAME_TYPICAL, 0.8, 1.0, 0.0, DISPLAY_WHITE_STOPS),
            None
        );
        assert_eq!(Source::SCENE.headroom(), 0.0);
        assert_eq!(Source::Display.headroom(), 0.0);
        // A merge whose top the exposure has brought under white has
        // nothing to pull.
        assert_eq!(
            Kept::of([-2.0, 1.0], 0.8, 1.0, 3.0, DISPLAY_WHITE_STOPS),
            None
        );
        // Over it, at most the headroom at the picture's contrast.
        let k = Kept::of([-2.0, 3.0], 3.8, 1.2, 3.0, DISPLAY_WHITE_STOPS).unwrap();
        assert!((k.excess - 3.6).abs() < 1e-5, "{k:?}");
    }

    #[test]
    fn the_pull_never_turns_the_curve_back() {
        // Shape on the pixel's own luminance, the path that can fold,
        // at the corners of shadows, whites, and midtones and along the negative
        // travel, on merges from half a stop to six over white, with
        // their medians from deep under grey to over it, at three
        // contrasts.
        for headroom in [0.5, 2.0, 4.0, 6.0] {
            for median in [-4.0, -1.0, 1.0, 2.5] {
                for contrast in [0.6, 1.0, 1.4] {
                    let top = DISPLAY_WHITE_STOPS / contrast + headroom;
                    let range = [median, top];
                    let span = highlights_span(range, 0.0, contrast);
                    let kept = Kept::of(range, 0.0, contrast, headroom, DISPLAY_WHITE_STOPS);
                    for corner in 0..8u32 {
                        let sign = |bit: u32| if corner & (1 << bit) != 0 { 1.0 } else { -1.0 };
                        for h in [-2.0, -1.3, -0.6] {
                            let tone = Tone {
                                contrast,
                                highlights: h,
                                shadows: 2.0 * sign(0),
                                whites: 2.0 * sign(1),
                                midtones: 2.0 * sign(2),
                                ..Tone::default()
                            };
                            let mut last = -1.0;
                            for i in 0..=1800 {
                                let stops = -8.0 + i as f32 * 0.01;
                                let v = shape_at(
                                    grey_at(stops),
                                    &tone,
                                    None,
                                    span,
                                    kept,
                                    DISPLAY_WHITE_STOPS,
                                )[1];
                                assert!(
                                    v >= last,
                                    "{tone:?}, {headroom} kept, median {median}: turns back at {stops}"
                                );
                                last = v;
                            }
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn the_dropper_reads_a_merges_pull_as_the_render_does() {
        let headroom = 2.92;
        let (median, top) = (-3.0, DISPLAY_WHITE_STOPS + headroom);
        let source = Source::Scene(Baseline::DEFAULT.with_headroom(headroom));
        let mut edit = Edit::default();
        edit.light.tone.highlights = -2.0;
        let global = Baked::global(&edit, source);
        let exposure = source.baseline(&edit.light);
        let range = [median - exposure, top - exposure];
        let picked = |reading: f32, range: [f32; 2]| {
            pick(
                grey_at(reading - exposure),
                &global.light,
                &global.mixer,
                &global.color,
                &global.bw,
                &global.tint,
                &global.curves,
                source,
                edit.display_curve,
                None,
                range,
            )
            .luma
        };
        for reading in [0.0, DISPLAY_WHITE_STOPS - 1.0, DISPLAY_WHITE_STOPS, top] {
            let shown = region_of(headroom, reading, median, top, -2.0);
            let read = picked(reading, range);
            assert!(
                (read - shown).abs() < 1e-4,
                "{reading}: {read} against {shown}"
            );
        }
        // A typical frame's range would read the top unpulled.
        assert!(picked(top, FRAME_TYPICAL) > region_of(headroom, top, median, top, -2.0) + 0.01);
        assert_eq!(Guide::NONE.frame_range(), FRAME_TYPICAL);
    }

    #[test]
    fn the_planes_range_is_its_median_and_its_top() {
        let data: Vec<f32> = (0..1001).map(|i| i as f32 / 100.0 - 5.0).collect();
        let [median, top] = plane_range(&data);
        assert!((median - 0.0).abs() < 1e-4, "{median}");
        assert!((top - 4.9).abs() < 1e-4, "{top}");
        assert_eq!(plane_range(&[]), [0.0, 0.0]);
        assert_eq!(
            guide_plane(&flat(1.5, 300, 200))
                .range
                .map(|v| (v * 1e3).round()),
            [1500.0; 2]
        );
    }

    #[test]
    fn whites_puts_the_stop_it_names_at_display_white_and_leaves_its_pivot() {
        // Whites at plus one: a luminance a stop under display white
        // lands at display white, where the raw clips (§149). At minus
        // one: display white lands where a stop over it would land.
        // The pivot is the foot of the frame's span, held
        // to `WHITES_PIVOT`: over grey it is held at grey, which is
        // where the white point pivoted before; a typical frame's is
        // 0.9 stops under; a low-key frame's is held 2.5 under. At and
        // under the pivot nothing moves, in either direction.
        let white = MID_GREY * 2f32.powf(DISPLAY_WHITE_STOPS);
        for (span, pivot) in [
            ([0.5, 2.0], 0.0f32),
            (typical(), -0.9),
            ([-4.0, 3.5], WHITES_PIVOT.0),
        ] {
            assert!((whites_pivot(span) - pivot).abs() < 1e-5, "{span:?}");
            for whites in [1.0f32, -1.0] {
                let t = Tone {
                    whites,
                    ..Tone::default()
                };
                // The white point's own (down, the roll over white then
                // takes what it put at white by the roll's pull there).
                let at_white = grey_at(DISPLAY_WHITE_STOPS - whites);
                let from = white_point(at_white, whites, pivot, DISPLAY_WHITE_STOPS)[1];
                assert!((from / white - 1.0).abs() < 1e-4, "{whites}: {from}");
                let rolled = shape(at_white, &t, None, span)[1];
                let pull = greycard_edit::auto::whites_roll_pull(0.0, -whites);
                assert!(
                    (rolled / from - 2f32.powf(-pull)).abs() < 1e-4,
                    "{whites}: {rolled}"
                );
                for under in [0.0f32, -0.5, -2.0, -6.0] {
                    assert_eq!(
                        shape(grey_at(pivot + under), &t, None, span),
                        shape(grey_at(pivot + under), &Tone::default(), None, span)
                    );
                }
            }
            // Smooth through the pivot: the slope just over it, against
            // the zeroed curve's at the same place, is the slope just
            // under it against its, to a tenth of a percent, at the
            // slider's limit. (Against the zeroed curve because a stop
            // is a ratio, so the slope per stop grows across the gap on
            // its own.)
            let t = Tone {
                whites: -1.0,
                ..Tone::default()
            };
            let base = Tone::default();
            let at = |t: &Tone, stops: f32| shape(grey_at(pivot + stops), t, None, span)[1];
            let slope = |t: &Tone, a: f32, b: f32| (at(t, b) - at(t, a)) / (b - a);
            let below = slope(&t, -0.02, -0.005) / slope(&base, -0.02, -0.005);
            let above = slope(&t, 0.005, 0.02) / slope(&base, 0.005, 0.02);
            assert!(
                (above / below - 1.0).abs() < 1e-3,
                "{pivot}: {below} under, {above} over"
            );
            // And a stop over the pivot the exponent is in full: the
            // stops over it are the power's, 0.766 for one at grey.
            let reach = DISPLAY_WHITE_STOPS - pivot;
            let want = MID_GREY * 2f32.powf(pivot + reach / (reach + 1.0));
            assert!((at(&t, 1.0) / want - 1.0).abs() < 1e-3, "{}", at(&t, 1.0));
            // Hue held: a color's channel ratios survive.
            let c = shape([0.9, 0.5, 0.2], &t, None, span);
            assert!(
                (c[0] / c[1] - 1.8).abs() < 1e-4 && (c[1] / c[2] - 2.5).abs() < 1e-4,
                "{c:?}"
            );
        }
    }

    #[test]
    fn a_blended_whites_past_the_pole_is_still_a_curve() {
        // The slider is plus or minus two, and a local adjustment's
        // whites adds to the picture's (`finish_pixel_with`), so the
        // global look at plus one with two masks over it at plus one
        // hands `white_point` a three — past the pole its exponent has
        // at scene white. Unheld that was an infinity in the shoulder
        // and a black pixel; held to `WHITES_RANGE` it is a very steep
        // curve and nothing more.
        let m = crate::export::Space::Srgb.matrix();
        let whites = |w: f32| {
            Baked::of(&Look {
                light: Light {
                    tone: Tone {
                        whites: w,
                        ..Tone::default()
                    },
                    ..Light::default()
                },
                ..Look::default()
            })
        };
        let one = whites(1.0);
        let plain = Baked::of(&Look::default());
        // Three ways to a blended three, and each of them finite and
        // never turning back over fourteen stops of scene.
        for locals in [
            vec![(&one, 1.0), (&one, 1.0)],
            vec![(&one, 1.0), (&one, 0.5), (&one, 0.5)],
            vec![(&whites(3.0), 1.0)],
        ] {
            let global = if locals.len() == 1 { &plain } else { &one };
            let mut last = -1.0f32;
            for i in 0..=1400 {
                let stops = -8.0 + i as f32 * 0.01;
                let v = finish_pixel(grey_at(stops), global, &locals, &m)[1];
                assert!(v.is_finite(), "{stops} stops gave {v}");
                assert!((0.0..=1.0).contains(&v), "{stops} stops gave {v}");
                assert!(v + 1e-6 >= last, "turns back at {stops} stops");
                last = v;
            }
            // And it is the clamp's own answer, not something else:
            // the held value is what `WHITES_RANGE` says.
            let held = whites(WHITES_RANGE.1);
            let at_three = finish_pixel(grey_at(1.5), global, &locals, &m);
            let at_held = finish_pixel(grey_at(1.5), &plain, &[(&held, 1.0)], &m);
            for k in 0..3 {
                assert!((at_three[k] - at_held[k]).abs() < 1e-5, "{at_three:?}");
            }
        }
        // The far side has no pole but it does have a slope that
        // reaches zero; the floor holds it short of that, so a blended
        // minus eight is monotonic too.
        let down = whites(-4.0);
        let mut last = -1.0f32;
        for i in 0..=1400 {
            let stops = -8.0 + i as f32 * 0.01;
            let v = finish_pixel(grey_at(stops), &down, &[(&down, 1.0)], &m)[1];
            assert!(v.is_finite() && (0.0..=1.0).contains(&v), "{stops}: {v}");
            assert!(v + 1e-6 >= last, "turns back at {stops} stops");
            last = v;
        }
        // The eased exponent's slope: `1 + (p - 1) * (9u^2 - 8u^3)`
        // peaks at u = 0.75, where the bracket is 1.6875, so the curve
        // holds while p is over 1 - 1/1.6875. That is the number
        // `WHITES_RANGE`'s floor is chosen against.
        let p = DISPLAY_WHITE_STOPS / (DISPLAY_WHITE_STOPS - WHITES_RANGE.0);
        assert!(p > 1.0 - 1.0 / 1.6875, "the floor's exponent is {p}");
        assert!(WHITES_RANGE.1 < DISPLAY_WHITE_STOPS, "the pole is not held");
        // Both are at their steepest with the pivot at grey: a pivot
        // under grey moves the pole further out and lifts the floor's
        // exponent, so the pivot's hold keeps them so.
        assert!(WHITES_PIVOT.1 <= 0.0);
    }

    #[test]
    fn a_profile_curves_white_holds_the_whites_pole_off_too() {
        // Under a camera profile's curve the white the Whites aim at is
        // where that curve reaches one (`White::under`), which for a
        // curve that gets there early is near the slider's top, or
        // under it. The pivot here is grey, so the reach is the white:
        // at the earliest curve below, 2.11 stops once placed, a
        // blended plus two had an exponent of 2.11 / 0.11, about 20,
        // and a pixel ten stops over grey overflowed to an infinity
        // and, through the matrix into ProPhoto, a NaN (#640). Held
        // 0.47 short of the pole, it is 2.11 / 0.47 there, about 4.5,
        // and never over 2.47 / 0.47, about 5.3, whatever the white.
        // The shader holds the gap as a number of its own.
        assert!((WHITES_POLE_GAP - 0.47).abs() < 1e-6, "{WHITES_POLE_GAP}");
        let m = crate::export::Space::Srgb.matrix();
        let bright = Baked {
            source: Source::SCENE,
            ..Baked::of(&Look {
                light: Light {
                    exposure: 2.0,
                    tone: Tone {
                        whites: 1.0,
                        ..Tone::default()
                    },
                    ..Light::default()
                },
                ..Look::default()
            })
        };
        // Curves that reach one from 0.6 of their input to the end: a
        // white 1.74 to 2.47 stops over grey as the curve reads, 2.11
        // to 2.84 once placed for this source (`with_profile_tone`),
        // which reads the picture 0.37 stops lower and so puts the
        // white 0.37 stops higher.
        for at in [0.6f32, 0.7, 0.72, 0.75, 0.8, 0.85, 0.9, 1.0] {
            let points: &[[f32; 2]] = if at < 1.0 {
                &[[0.0, 0.0], [at, 1.0], [1.0, 1.0]]
            } else {
                &[[0.0, 0.0], [1.0, 1.0]]
            };
            let curve = Arc::new(
                greycard_core::tone_curve::ToneCurve::new(points).expect("a rising curve"),
            );
            let tone = ProfileTone::new(curve, None);
            let global = bright.clone().with_profile_tone(Some(tone));
            let mut last = -1.0f32;
            for i in 0..=1400 {
                let stops = -4.0 + i as f32 * 0.01;
                let v = finish_pixel(grey_at(stops), &global, &[(&bright, 1.0)], &m)[1];
                assert!(v.is_finite(), "white at {at}: {stops} stops gave {v}");
                assert!(
                    (0.0..=1.0).contains(&v),
                    "white at {at}: {stops} stops gave {v}"
                );
                assert!(
                    v + 1e-6 >= last,
                    "white at {at}: turns back at {stops} stops"
                );
                last = v;
            }
        }
    }

    /// A picture of one luminance everywhere, `stops` over mid grey.
    fn flat(stops: f32, w: usize, h: usize) -> WorkingImage {
        let v = MID_GREY * 2f32.powf(stops);
        WorkingImage::from_data(w, h, vec![v; w * h * 3]).expect("a flat field")
    }

    /// The finish of one pixel of `image` at (x, y) under `tone`,
    /// reading `guide` where it has one.
    fn at(image: &WorkingImage, guide: Option<&Guide>, tone: Tone, x: usize, y: usize) -> f32 {
        let global = Baked {
            light: Light {
                baseline: None,
                enabled: true,
                exposure: 0.0,
                tone,
            },
            mixer: Mixer::default(),
            color: Color::default(),
            bw: BlackWhite::OFF,
            tint: Tint::OFF,
            curves: identity(),
            source: Source::SCENE,
            display_curve: DisplayCurve::Channels,
            profile_tone: None,
            white: None,
            detail: [0.0; 5],
            output_share: 0.0,
            output_radius: None,
            output_threshold: None,
            output_sharpen: OutputSharpen::default(),
            vignette_shown: false,
            grain: 0.0,
        };
        let px = image.pixel(x, y);
        let own = guide_luminance(px);
        let g = guide.map(|g| (g.at(x as f32 + 0.5, y as f32 + 0.5, own), g.range));
        finish_pixel_with(
            px,
            &global,
            &[],
            0.0,
            None,
            None,
            g,
            None,
            None,
            &crate::export::Space::Srgb.matrix(),
        )[1]
    }

    #[test]
    fn the_guide_of_a_flat_field_is_its_own_luminance() {
        // Nothing to smooth and nothing to keep: every texel is the
        // field's place in the scene, in stops.
        for stops in [-4.0f32, -1.0, 0.0, 2.0] {
            let g = guide_plane(&flat(stops, 300, 200));
            assert!(
                g.data.iter().all(|v| (v - stops).abs() < 1e-4),
                "{stops}: {:?}",
                &g.data[..4]
            );
            // And the bilinear read of it is the same everywhere,
            // corners and edges included.
            for (x, y) in [(0.5, 0.5), (149.5, 99.5), (299.5, 199.5)] {
                assert!((g.at(x, y, stops) - stops).abs() < 1e-4);
                assert!((g.between(x, y) - stops).abs() < 1e-4);
            }
        }
    }

    /// The guide's cells read a pixel at a time are the plane's, to the
    /// bit, and made again where some pixels changed they are the
    /// cells of the changed picture, every other cell kept.
    #[test]
    fn the_guide_cells_are_the_planes_and_redo_only_what_changed() {
        let (w, h) = (2100, 900);
        let mut image = WorkingImage::new(w, h);
        for (i, px) in image.pixels_mut().enumerate() {
            let (x, y) = ((i % w) as f32, (i / w) as f32);
            *px = [
                0.02 + x / 2000.0,
                0.05 + y / 1500.0,
                0.1 + (x * y) % 7.0 / 50.0,
            ];
        }
        let read = |image: &WorkingImage| {
            let data = image.data.clone();
            move |x: usize, y: usize| {
                let p = 3 * (y * w + x);
                [data[p], data[p + 1], data[p + 2]]
            }
        };
        let plane = guide_plane(&image);
        let mut cells = GuideCells::of(w, h, &read(&image));
        assert_eq!(cells.scale, plane.scale);
        assert!(cells.filtered() == plane.data);
        assert_eq!(cells.range(), plane.range);

        // A bright block, as a fill would leave.
        let changed = |x: usize, y: usize| (1500..1700).contains(&x) && (100..160).contains(&y);
        for (i, px) in image.pixels_mut().enumerate() {
            if changed(i % w, i / w) {
                *px = [4.0, 4.0, 4.0];
            }
        }
        let before = cells.clone();
        cells.redo(
            &read(&image),
            &|xs: std::ops::Range<usize>, ys: std::ops::Range<usize>| {
                xs.clone().any(|x| ys.clone().any(|y| changed(x, y)))
            },
        );
        let fresh = GuideCells::of(w, h, &read(&image));
        assert!(cells.data == fresh.data);
        assert!(cells.spread == fresh.spread);
        assert_eq!(cells.range(), guide_plane(&image).range);
        let kept = (0..cells.height)
            .flat_map(|gy| (0..cells.width).map(move |gx| (gx, gy)))
            .filter(|&(gx, gy)| {
                let (xs, ys) = cells.span(gx, gy);
                !xs.clone().any(|x| ys.clone().any(|y| changed(x, y)))
            })
            .all(|(gx, gy)| {
                let i = gy * cells.width + gx;
                cells.data[i].to_bits() == before.data[i].to_bits()
            });
        assert!(kept);
        assert!(cells.data != before.data);
    }

    #[test]
    fn a_flat_field_takes_the_gain_the_slider_says_and_nothing_else() {
        // The whole point of a gain by region: over a field with no
        // region boundary the tone equalizer is the plain shift, the
        // same one §19 gave: the slider times its weight there, in stops.
        // A flat field is its own median and its own top, so the
        // highlights span hangs from it at its least and the field sits
        // at the top, the peak part eased: 0.42 * 0.7085 (§250),
        // wherever the field is.
        for (stops, tone, want) in [
            (
                2.5f32,
                Tone {
                    highlights: -1.0,
                    ..Tone::default()
                },
                -0.2976f32,
            ),
            (
                -2.0,
                Tone {
                    shadows: 1.0,
                    ..Tone::default()
                },
                0.6064,
            ),
            (
                -1.0,
                Tone {
                    highlights: 2.0,
                    whites: 1.0,
                    ..Tone::default()
                },
                // Highlights' 0.5951, then the white point on top: the
                // field's span hangs from it at its least, 1.6 stops, so
                // the pivot is held 2.5 under grey, and the field, at
                // -0.405 once highlights has lifted it, sits 2.095 over
                // it, scaled by 5.77 / 4.77.
                0.5951
                    + (0.5951 - 1.0 - WHITES_PIVOT.0)
                        / (DISPLAY_WHITE_STOPS - WHITES_PIVOT.0 - 1.0),
            ),
        ] {
            let image = flat(stops - BASELINE_EXPOSURE, 64, 48);
            let guide = guide_plane(&image);
            let shifted = at(&image, Some(&guide), tone, 32, 24);
            // In stops, read back through the finish: a flat field of
            // `stops + want` under no slider is what it should equal.
            let expect = at(
                &flat(stops + want - BASELINE_EXPOSURE, 64, 48),
                None,
                Tone::default(),
                32,
                24,
            );
            assert!(
                (shifted - expect).abs() < 2e-3,
                "{stops} stops, {tone:?}: {shifted}, wanted {expect}"
            );
        }
    }

    #[test]
    fn whites_at_minus_one_pulls_the_clip_by_three_quarters_of_a_stop_through_the_finish() {
        // Display white is 3.27 stops over mid grey, scene white with the
        // baseline (§145). Under whites at minus one it lands where 2.50
        // stops lands with no slider: the top 3.27 stops scaled to 4.27. §19's placement brought it down
        // 0.07 of a stop, which is the roadmap's "whites do basically
        // nothing". Through the whole finish, with the guide plane
        // present, since whites reads the pixel and not the plane.
        // Each field is placed where it meets the curve, the baseline
        // taken back out.
        let image = flat(DISPLAY_WHITE_STOPS - BASELINE_EXPOSURE, 128, 96);
        let guide = guide_plane(&image);
        let tone = Tone {
            whites: -1.0,
            ..Tone::default()
        };
        let pulled = at(&image, Some(&guide), tone, 64, 48);
        let old = at(
            &flat(DISPLAY_WHITE_STOPS - 0.066 - BASELINE_EXPOSURE, 128, 96),
            None,
            Tone::default(),
            64,
            48,
        );
        let new = at(
            &flat(
                DISPLAY_WHITE_STOPS * DISPLAY_WHITE_STOPS / (DISPLAY_WHITE_STOPS + 1.0)
                    - BASELINE_EXPOSURE,
                128,
                96,
            ),
            None,
            Tone::default(),
            64,
            48,
        );
        assert!((pulled - new).abs() < 3e-3, "{pulled} wanted {new}");
        // Near white the shoulder is flat, so three quarters of a stop
        // there is a few hundredths of display value.
        assert!(pulled < old - 0.03, "{pulled} against {old} under \u{a7}19");
    }

    #[test]
    fn a_detail_keeps_its_ratio_where_the_pixels_own_luminance_flattens_it() {
        // The whole point. A detail one and a half stops over its
        // surround, small against the guide's window: it reads one
        // region, both
        // sides get one gain, and the ratio across the edge survives.
        // Reading the pixel's own luminance instead, the bright side is
        // pulled and the dark side is not, so the edge flattens — which
        // is what "highlights recovery" used to do here and what the
        // roadmap complained of.
        // Big enough that the guide runs at its real scale (a texel to
        // two source pixels here), and the detail six pixels across,
        // which is what a detail is next to a window fifty pixels wide.
        let (w, h) = (1200usize, 800usize);
        let dark = MID_GREY * 2f32.powf(1.0);
        let bright = MID_GREY * 2f32.powf(2.5);
        let mut data = vec![dark; w * h * 3];
        for y in 400..406 {
            for x in 600..606 {
                for k in 0..3 {
                    data[(y * w + x) * 3 + k] = bright;
                }
            }
        }
        let image = WorkingImage::from_data(w, h, data).expect("the detail");
        let guide = guide_plane(&image);
        // Highlights alone: whites is a white point on the pixel's own
        // luminance by design, global, and would compress the detail
        // against its surround as any global curve does.
        let tone = Tone {
            highlights: -2.0,
            ..Tone::default()
        };
        // Linear, before the shoulder and the encoding, so a ratio is
        // a ratio: the finish's shape with and without the plane.
        let shaped = |g: Option<f32>, v: f32| shape([v; 3], &tone, g, typical())[1];
        let gin = guide.at(602.5, 402.5, 2.5);
        let gout = guide.at(602.5, 500.5, 1.0);
        let with = shaped(Some(gin), bright) / shaped(Some(gout), dark);
        let without = shaped(None, bright) / shaped(None, dark);
        let plain = bright / dark;
        assert!(
            (with / plain - 1.0).abs() < 0.05,
            "the detail's ratio {with} against {plain}"
        );
        // Read by its own luminance the detail is somewhere else on the
        // ramp from its surround: in a typical frame the surround, a
        // stop over grey, is near the peak and takes 0.41 of the slider,
        // and the detail, past the frame's top, 0.21 (§250), so at
        // minus two the ratio stretches by two fifths of a stop.
        assert!(
            without > plain * 1.2,
            "the pixel's own luminance should change it: {without} against {plain}"
        );
        // And the guide really did read one region: the detail moved it
        // by a twentieth of a stop where the picture is one and a half
        // stops brighter.
        assert!((gin - gout).abs() < 0.05, "{gin} against {gout}");
    }

    #[test]
    fn a_region_boundary_is_kept_and_each_side_is_pulled_on_its_own() {
        // The other half of it: a boundary the size of the picture is
        // not detail, so the guide follows it and the bright side comes
        // down while the dark side stays. Halos are the price, and are
        // measured on a real frame in the notes.
        let (w, h) = (600usize, 400usize);
        let dark = MID_GREY * 2f32.powf(-2.0);
        let bright = MID_GREY * 2f32.powf(2.5);
        let mut data = vec![dark; w * h * 3];
        for y in 0..h {
            for x in w / 2..w {
                for k in 0..3 {
                    data[(y * w + x) * 3 + k] = bright;
                }
            }
        }
        let image = WorkingImage::from_data(w, h, data).expect("the boundary");
        let guide = guide_plane(&image);
        // Far from the edge each side reads its own level, within a
        // tenth of a stop.
        let (lit_g, shade_g) = (guide.at(560.5, 200.5, 2.5), guide.at(40.5, 200.5, -2.0));
        assert!((lit_g - 2.5).abs() < 0.1, "{lit_g}");
        assert!((shade_g + 2.0).abs() < 0.1, "{shade_g}");
        let tone = Tone {
            highlights: -1.0,
            ..Tone::default()
        };
        let lit = shape([bright; 3], &tone, Some(lit_g), typical())[1] / bright;
        let shade = shape([dark; 3], &tone, Some(shade_g), typical())[1] / dark;
        // The lit side takes the slider times the weight 2.5 stops over
        // grey gives it in a typical frame, past the frame's top, the
        // peak eased by its depth: 0.42 * 0.5 (§250).
        assert!(
            (lit.log2() + 0.21).abs() < 0.05,
            "the lit side {}",
            lit.log2()
        );
        assert!(
            shade.log2().abs() < 0.01,
            "the shaded side {}",
            shade.log2()
        );
    }

    /// A dark jagged ridge under a bright smooth sky, in stops, as the
    /// finish takes it through `print` (itself, or a film's), and the
    /// gain a tone takes through `read` at sky pixels close to the
    /// ridge: the most it differs from the gain twenty pixels up, and
    /// the most lighter it leaves the sky than the sky read alone, in
    /// stops.
    fn glow(
        tone: &Tone,
        print: impl Fn(f32) -> f32,
        read: impl Fn(&Guide, f32, f32, f32) -> f32,
    ) -> [f32; 2] {
        // A cell is six pixels here, as on a 24 MP frame.
        let (w, h) = (6144usize, 660usize);
        let ridge = |x: usize| {
            let x = x as f32;
            420.0 + 60.0 * (x / 300.0).sin() + 25.0 * (x / 31.0).sin()
                - 18.0 * (x / 9.0).sin().abs()
        };
        let stops = |x: usize, y: usize| {
            if (y as f32) < ridge(x) {
                0.4 + 0.4 * y as f32 / h as f32
            } else {
                -4.5
            }
        };
        let picture = |of: &dyn Fn(f32) -> f32| {
            let data = (0..w * h)
                .flat_map(|i| [MID_GREY * 2f32.powf(of(stops(i % w, i / w))); 3])
                .collect();
            WorkingImage::from_data(w, h, data).expect("the ridge")
        };
        let guide = guide_plane(&picture(&|s| s)).over(&picture(&print));
        let span = highlights_span(guide.range, 0.0, 1.0);
        let gain = |g: f32| shape([MID_GREY; 3], tone, Some(g), span)[1].log2();
        let (mut band, mut lighter) = (0.0f32, f32::MIN);
        for x in (400..w - 400).step_by(37) {
            let at = |up: usize| {
                let y = ridge(x) as usize - up;
                let scene = stops(x, y);
                let g = read(&guide, x as f32 + 0.5, y as f32 + 0.5, print(scene));
                (gain(g), gain(scene))
            };
            let above = at(20).0;
            for up in [2, 3, 4, 6, 9] {
                let (near, alone) = at(up);
                band = band.max((near - above).abs());
                lighter = lighter.max(near - alone);
            }
        }
        [band, lighter]
    }

    /// The plane under a reduced print has the cells of that print laid
    /// up on the picture's own pixels: the whole picture's grid, where a
    /// block straddles two cells or the picture's edge cuts it too.
    #[test]
    fn a_reduced_print_s_cells_are_those_of_it_laid_up() {
        // Cells of three and of one pixel, by factors that split them.
        for (w, h) in [(2600usize, 47usize), (61, 83)] {
            let data = (0..w * h)
                .flat_map(|i| {
                    let v = 0.02 + 0.9 * ((i * 7919) % 1013) as f32 / 1013.0;
                    [v, 0.8 * v, 0.5 * v + 0.1]
                })
                .collect();
            let image = WorkingImage::from_data(w, h, data).expect("a picture");
            let guide = guide_plane(&image);
            for k in [1usize, 2, 3, 5] {
                let small = crate::reduce::reduce_to_cover(&image, k);
                let up = (0..w * h)
                    .flat_map(|i| small.pixel(i % w / k, i / w / k))
                    .collect();
                let up = WorkingImage::from_data(w, h, up).expect("laid up");
                let (got, want) = (guide.over_reduced(&small, k, (w, h)), guide.over(&up));
                assert_eq!((got.width, got.height), (want.width, want.height));
                assert_eq!((got.scale, &got.data), (want.scale, &want.data));
                for (got, want) in [(&got.cells, &want.cells), (&got.hold, &want.hold)] {
                    assert_eq!(got.len(), want.len());
                    let off = got.iter().zip(want).map(|(a, b)| (a - b).abs());
                    let worst = off.fold(0.0, f32::max);
                    assert!(worst < 1e-3, "{w}x{h} by {k}: {worst}");
                }
            }
        }
    }

    #[test]
    fn the_sky_along_a_dark_ridge_takes_the_skys_gain() {
        // On a tester's frame Highlights down left a band of lighter sky
        // along a ridge, a cell or two wide.
        for tone in [
            Tone {
                highlights: -2.0,
                ..Tone::default()
            },
            Tone {
                highlights: -1.0,
                shadows: 1.4,
                ..Tone::default()
            },
        ] {
            let [band, lighter] = glow(&tone, |s| s, |g, x, y, own| g.at(x, y, own));
            assert!(band < 0.2, "{tone:?}: a band of {band} stops");
            assert!(lighter < 0.05, "{tone:?}: the sky glows by {lighter} stops");
            // And over a film's print, whose blacks lift and whose
            // lights roll off, by the print's own cells.
            let film = |s: f32| 3.5 * (1.2 * s / 3.5).tanh();
            let [band, lighter] = glow(&tone, film, |g, x, y, own| g.at(x, y, own));
            assert!(band < 0.25, "{tone:?}: a band of {band} stops on a print");
            assert!(
                lighter < 0.05,
                "{tone:?}: the print glows by {lighter} stops"
            );
            // Between the cells alone it does: the picture asks for it.
            let [band, lighter] = glow(&tone, |s| s, |g, x, y, _| g.between(x, y));
            assert!(band > 0.4 && lighter > 0.2, "{tone:?}: {band}, {lighter}");
        }
    }

    #[test]
    fn twigs_against_a_sky_keep_their_contrast() {
        // Twigs two pixels wide over a third and a half of a bright sky,
        // finer than a cell: Highlights down and Shadows up should move
        // the thicket, not bring twig and gap together.
        let tone = Tone {
            highlights: -1.0,
            shadows: 1.4,
            ..Tone::default()
        };
        for cover in [0.3, 0.5] {
            let (w, h) = (6144usize, 600usize);
            let mut twig = vec![false; w * h];
            let mut state = 0x9e37_79b9_7f4a_7c15u64;
            let mut random = || {
                state ^= state << 13;
                state ^= state >> 7;
                state ^= state << 17;
                (state >> 40) as f32 / (1u64 << 24) as f32
            };
            let mut n = 0;
            // The right half, as thick at its edge as inside; the left
            // is sky.
            let from = w as f32 * 0.5 - 120.0;
            while (n as f32) < cover * (w / 2 * h) as f32 {
                let turn = std::f32::consts::TAU * random();
                let (mut x, mut y) = (from + (w as f32 - from) * random(), h as f32 * random());
                for _ in 0..120 {
                    (x, y) = (x + turn.cos(), y + turn.sin());
                    for (dx, dy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                        let (x, y) = (x as isize + dx, y as isize + dy);
                        let inside = (w as isize / 2..w as isize).contains(&x)
                            && (0..h as isize).contains(&y);
                        if inside {
                            let t = &mut twig[y as usize * w + x as usize];
                            n += usize::from(!*t);
                            *t = true;
                        }
                    }
                }
            }
            let level = |t: bool| if t { -4.0f32 } else { 0.8 };
            let data = twig
                .iter()
                .flat_map(|t| [MID_GREY * 2f32.powf(level(*t)); 3])
                .collect();
            let image = WorkingImage::from_data(w, h, data).expect("the thicket");
            let guide = guide_plane(&image);
            // A raw's own exposure, which sets where on the ramps it falls.
            let up = BASELINE_EXPOSURE;
            let span = highlights_span(guide.range, up, 1.0);
            // The stops twig and gap come closer by, `across` columns in
            // from the thicket's edge.
            let closer = |across: std::ops::Range<usize>, read: &dyn Fn(f32, f32, f32) -> f32| {
                let mut sums = [(0.0f32, 0.0f32); 2];
                for y in (120..h - 120).step_by(3) {
                    for x in across.clone().map(|x| x + w / 2) {
                        let t = twig[y * w + x];
                        let g = read(x as f32 + 0.5, y as f32 + 0.5, level(t));
                        let s = &mut sums[usize::from(t)];
                        s.0 += shape([MID_GREY; 3], &tone, Some(g + up), span)[1].log2();
                        s.1 += 1.0;
                    }
                }
                sums[1].0 / sums[1].1 - sums[0].0 / sums[0].1
            };
            // Read between the cells, as it was, which never knows a twig from its
            // gap, it is 0.17 and 0.19. A line held nowhere brings them
            // 0.84 and 1.0 closer; the bound is a third of that, and a
            // sixteenth of the contrast.
            let placed = closer(400..w / 2 - 200, &|x, y, own| guide.at(x, y, own));
            assert!(placed < 0.3, "{cover}: {placed} stops closer");
            let free = Guide {
                hold: vec![GUIDE_FIT_EPS; guide.hold.len()],
                ..guide.clone()
            };
            let free = closer(400..w / 2 - 200, &|x, y, own| free.at(x, y, own));
            assert!(free > 0.7, "{cover}: the picture asks for it, {free}");
            // The outer two cells, 12 pixels, are taken for a ridge's: the
            // sky beside them is even. They come 0.37 and 0.24 closer at a
            // third covered, 0.94 and 0.43 at a half, and no farther in.
            let outer = [0..6, 6..12, 12..18]
                .map(|across| closer(across, &|x, y, own| guide.at(x, y, own)));
            let most = if cover < 0.4 {
                [0.45, 0.3, 0.2]
            } else {
                [1.0, 0.5, 0.3]
            };
            assert!(
                outer.iter().zip(most).all(|(o, m)| *o < m),
                "{cover}: the outer twigs come {outer:?} closer, over {most:?}"
            );
        }
    }

    /// A merge's sky, three stops over display white, takes one gain
    /// down to the ridge too, brought under the display curve's
    /// shoulder, which would hide a band.
    #[test]
    fn a_merges_sky_takes_one_gain_down_to_the_ridge() {
        let (w, h, headroom) = (4096usize, 260usize, 3.0f32);
        let ridge = |x: usize| 160.0 + 12.0 * (x as f32 / 31.0).sin();
        // A frame's light, its levels the headroom down.
        let level = |sky: bool| if sky { 5.0 } else { -2.0 } - headroom;
        let data = (0..w * h)
            .flat_map(|i| [MID_GREY * 2f32.powf(level(((i / w) as f32) < ridge(i % w))); 3])
            .collect();
        let image = WorkingImage::from_data(w, h, data).expect("the ridge");
        let guide = guide_plane(&image);
        let mut edit = Edit::default();
        edit.light.exposure = -3.5;
        edit.light.tone.highlights = -2.0;
        edit.light.tone.shadows = 1.0;
        let source = Source::Scene(Baseline::DEFAULT.with_headroom(headroom));
        let global = Baked::global(&edit, source);
        let linear = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
        let sky = [MID_GREY * 2f32.powf(level(true)); 3];
        let shown = |g: f32| {
            let g = Some((g, guide.range));
            finish_pixel_with(sky, &global, &[], 0.0, None, None, g, None, None, &linear)[1]
        };
        let band = |read: &dyn Fn(f32, f32) -> f32| {
            let mut worst = 0.0f32;
            for x in (200..w - 200).step_by(17) {
                let y = ridge(x) as usize;
                let at = |up: usize| shown(read(x as f32 + 0.5, (y - up) as f32 + 0.5));
                for up in [1, 2, 3, 5, 8] {
                    worst = worst.max((at(up) / at(60)).log2().abs());
                }
            }
            worst
        };
        let own = guide_luminance(sky);
        let (placed, between) = (
            band(&|x, y| guide.at(x, y, own)),
            band(&|x, y| guide.between(x, y)),
        );
        assert!(placed < 0.04, "a band of {placed} stops");
        assert!(between > 0.1, "between the cells alone: {between}");
    }

    #[test]
    fn a_soft_edge_never_turns_back_under_the_shifts() {
        // The line's slope is held under one, so across an edge out of
        // focus the picture still rises, to a twentieth of a stop: a
        // guide that picked a side of it would draw a line down its
        // middle.
        let (w, h) = (3072usize, 240usize);
        for blur in [2.0f32, 8.0, 30.0] {
            let stops = |x: usize| {
                let t = 1.0 / (1.0 + (-(x as f32 - 1537.3) / blur).exp());
                (2f32.powf(-4.4) * (1.0 - t) + 2f32.powf(0.6) * t).log2()
            };
            let data: Vec<f32> = (0..w * h)
                .flat_map(|i| [MID_GREY * 2f32.powf(stops(i % w)); 3])
                .collect();
            let image = WorkingImage::from_data(w, h, data).expect("the edge");
            let guide = guide_plane(&image);
            let tone = Tone {
                highlights: -1.0,
                shadows: 1.4,
                ..Tone::default()
            };
            let mut last = f32::MIN;
            for x in 1200..1900 {
                let own = stops(x);
                let g = guide.at(x as f32 + 0.5, 120.5, own);
                let v = MID_GREY * 2f32.powf(own);
                let out = shape([v; 3], &tone, Some(g), typical())[1].log2();
                assert!(out > last - 0.05, "blur {blur} at {x}: {out} after {last}");
                last = last.max(out);
            }
        }
    }

    #[test]
    fn the_guide_plane_is_one_answer_wherever_it_is_made() {
        // The worker makes it with the base and the export reads that
        // same plane; a second run of it on the same picture has to be
        // the same bits, or the viewport and the file would differ by
        // whatever the thread pool did that time.
        let (w, h) = (500usize, 300usize);
        let data: Vec<f32> = (0..w * h * 3)
            .map(|k| {
                let (x, y) = ((k / 3) % w, (k / 3) / w);
                let v = ((x as f32 / 37.0).sin() + (y as f32 / 23.0).cos() + 2.2) * 0.4;
                v * (1.0 + (k % 3) as f32 * 0.1)
            })
            .collect();
        let image = WorkingImage::from_data(w, h, data).expect("a picture");
        let a = guide_plane(&image);
        let b = guide_plane(&image);
        assert_eq!(a, b);
        // Its texels sit where `Guide::between` says: the center of texel
        // (i, j) is source `scale * (i + 0.5)`, and the bilinear read
        // there is the texel itself.
        let s = a.scale as f32;
        for (i, j) in [(0usize, 0usize), (3, 5), (a.width - 1, a.height - 1)] {
            let read = a.between(s * (i as f32 + 0.5), s * (j as f32 + 0.5));
            assert!(
                (read - a.data[j * a.width + i]).abs() < 1e-6,
                "texel {i},{j}: {read}"
            );
        }
    }

    #[test]
    fn the_curves_act_on_the_encoded_picture_before_the_matrix() {
        let m = crate::export::Space::Srgb.matrix();
        let no_mix = Mixer::default();
        let light = Light::default();
        let curves = Curves {
            rgb: vec![[0.0, 0.0], [0.5, 0.7], [1.0, 1.0]],
            ..Default::default()
        };
        let lut = curves.bake();
        let plain = fp([MID_GREY; 3], &light, &no_mix, &identity(), &m);
        let lifted = fp([MID_GREY; 3], &light, &no_mix, &lut, &m);
        // Grey stays grey and rises; the matrix after is the identity
        // for a neutral, so the encoded value is the curve's own.
        assert!(lifted[1] > plain[1] + 0.1, "{plain:?} {lifted:?}");
        assert!((lifted[0] - lifted[1]).abs() < 1e-3 && (lifted[1] - lifted[2]).abs() < 1e-3);
        assert!((lifted[1] - greycard_edit::curve::evaluate(&curves.rgb, plain[1])).abs() < 3e-3);
        // A per-channel curve moves that channel only, seen in the
        // working space's own primaries (through the sRGB matrix a
        // Rec.2020 red pulled this far leaves the sRGB gamut).
        let red = Curves {
            red: vec![[0.0, 0.0], [0.5, 0.3], [1.0, 1.0]],
            ..Default::default()
        }
        .bake();
        let m2020 = crate::export::Space::Rec2020.matrix();
        let plain = fp([MID_GREY; 3], &light, &no_mix, &identity(), &m2020);
        let r = fp([MID_GREY; 3], &light, &no_mix, &red, &m2020);
        assert!(
            r[0] < plain[0] - 0.05 && (r[1] - plain[1]).abs() < 2e-3,
            "{plain:?} {r:?}"
        );
    }

    #[test]
    fn a_color_curve_casts_by_lightness_and_holds_it() {
        let m = crate::export::Space::Rec2020.matrix();
        let no_mix = Mixer::default();
        let light = Light::default();
        // Red up through the middle lightnesses, neutral at the ends.
        let warm = Curves {
            red_green: vec![[0.0, 0.5], [0.5, 0.8], [1.0, 0.5]],
            ..Default::default()
        }
        .bake();
        let plain = fp([MID_GREY; 3], &light, &no_mix, &identity(), &m);
        let cast = fp([MID_GREY; 3], &light, &no_mix, &warm, &m);
        assert!(
            cast[0] > plain[0] + 0.02 && cast[1] < plain[1] - 0.01,
            "{plain:?} {cast:?}"
        );
        // The lightness is the curve's x and is held: Oklab's L of the
        // shaded linear value equals the unshaded one's.
        let l_of = |c: [f32; 3]| {
            OKLAB.with(|ok| {
                let lms = apply3(&ok.to_lms, c).map(|v| v.abs().cbrt().copysign(v));
                apply3(&LMS_TO_LAB, lms)[0]
            })
        };
        let grey = [0.3, 0.3, 0.3];
        let shaded = shade(grey, &warm);
        assert!((l_of(shaded) - l_of(grey)).abs() < 1e-5);
        assert!(shaded[0] > grey[0] && shaded[1] < grey[1], "{shaded:?}");
        // Nowhere the curve is level: black and white keep their grey.
        for v in [0.0, 1.0] {
            let same = shade([v; 3], &warm);
            for k in 0..3 {
                assert!((same[k] - v).abs() < 1e-4, "{same:?}");
            }
        }
        // Blue against yellow, down: bluer.
        let cool = Curves {
            blue_yellow: vec![[0.0, 0.5], [0.5, 0.2], [1.0, 0.5]],
            ..Default::default()
        }
        .bake();
        let b = shade(grey, &cool);
        assert!(b[2] > grey[2] && b[0] < grey[0] && b[1] < grey[1], "{b:?}");
    }

    /// A color curve whose end at black is off neutral gives black a
    /// color, and the residue a rounding leaves in a pixel the point
    /// curves took to black takes that same color, not one the cube
    /// root has moved: the shift reads light under `SHADE_BLACK` as
    /// black, reads it faded in up to `SHADE_LIGHT`, and from there is
    /// what it was; under it the pixel keeps its own light. The
    /// viewport crate's tests hold the shader's two literals to these.
    #[test]
    fn the_color_shifts_are_still_at_black() {
        let blue_black = Curves {
            blue_yellow: vec![[0.0, 0.0], [0.5, 0.5], [1.0, 0.5]],
            ..Default::default()
        }
        .bake();
        let black = shade([0.0; 3], &blue_black);
        assert!(
            black[2] > 0.02,
            "black is given the curve's color: {black:?}"
        );
        // Residues of the sizes the parity test found (1e-9 to 2.7e-7,
        // in one channel or all three) and up to the black point take
        // black's color, their own light added and nothing else.
        for r in [1e-9, 2.3e-9, 1.5e-8, 2.7e-7, 1.2e-6, 1.9e-6] {
            for c in [[r, 0.0, 0.0], [0.0, r, r], [r; 3]] {
                let want = [0, 1, 2].map(|k| c[k] + black[k]);
                assert_eq!(shade(c, &blue_black), want, "{c:?}");
            }
        }
        // Without the fade the same residue moved the color: a
        // lightness of 6.5e-3 under a shift at black, by its cube.
        // Here 0.8 of a level; the parity test's edits, with a dark
        // channel through the output matrix and a look table after,
        // made such residues 2.7 to 6.8.
        let unfaded = |c: [f32; 3]| {
            OKLAB.with(|ok| {
                let lms = apply3(&ok.to_lms, c).map(|v| v.abs().cbrt().copysign(v));
                let mut lab = apply3(&LMS_TO_LAB, lms);
                let [da, db] = color_shift(&blue_black, lab[0]);
                lab[1] += da;
                lab[2] += db;
                let lms = apply3(&LAB_TO_LMS, lab).map(|v| v * v * v);
                apply3(&ok.from_lms, lms)
            })
        };
        let srgb = crate::export::Space::Srgb.matrix();
        let out = |c: [f32; 3]| apply3(&srgb, c).map(|v| encode(v.clamp(0.0, 1.0)));
        let levels = |a: [f32; 3], b: [f32; 3]| {
            let (a, b) = (out(a), out(b));
            (0..3)
                .map(|k| 255.0 * (a[k] - b[k]).abs())
                .fold(0.0f32, f32::max)
        };
        let moved = levels(unfaded([2.7e-7; 3]), black);
        let kept = levels(shade([2.7e-7; 3], &blue_black), black);
        assert!(
            moved > 0.5 && kept < 0.05,
            "a residue moved black {moved} levels unfaded, {kept} faded"
        );
        // From SHADE_LIGHT on, the fade is no change at all, and
        // between the two it rises without a step.
        for v in [SHADE_LIGHT, 1e-3, 0.01, 0.3, 1.0] {
            let c = [v, 0.5 * v, 0.25 * v];
            assert_eq!(shade(c, &blue_black), unfaded(c), "{c:?}");
        }
        let mut last = shade([SHADE_BLACK; 3], &blue_black);
        for i in 1..=200 {
            let v = SHADE_BLACK + (SHADE_LIGHT - SHADE_BLACK) * i as f32 / 200.0;
            let now = shade([v; 3], &blue_black);
            let step = levels(now, last);
            assert!(step < 0.1, "a step of {step} levels at {v:e}");
            last = now;
        }
        // And where the curve is level at black, the pixel's light is
        // untouched through the fade, to a rounding.
        let level = Curves {
            red_green: vec![[0.0, 0.5], [0.3, 0.5], [0.6, 0.8], [1.0, 0.5]],
            ..Default::default()
        }
        .bake();
        for v in [1e-6, 2.5e-6, 3.5e-6] {
            let c = [v, 0.5 * v, 0.25 * v];
            let after = shade(c, &level);
            for k in 0..3 {
                assert!((after[k] - c[k]).abs() < 1e-3 * v, "{c:?} {after:?}");
            }
        }
    }

    #[test]
    fn a_local_adjustment_blends_by_its_weight() {
        let m = crate::export::Space::Srgb.matrix();
        let global = Baked::of(&Look::default());
        let px = [0.1, 0.2, 0.05];
        // A local stop of exposure at full weight is a global stop.
        let plus = Baked::of(&Look {
            light: Light {
                exposure: 1.0,
                ..Light::default()
            },
            ..Look::default()
        });
        let local_full = finish_pixel(px, &global, &[(&plus, 1.0)], &m);
        let global_plus = finish_pixel(px, &plus, &[], &m);
        for k in 0..3 {
            assert!((local_full[k] - global_plus[k]).abs() < 1e-5);
        }
        // Nothing at no weight, and between at half.
        let none = finish_pixel(px, &global, &[(&plus, 0.0)], &m);
        assert_eq!(none, finish_pixel(px, &global, &[], &m));
        let half = finish_pixel(px, &global, &[(&plus, 0.5)], &m);
        assert!(
            half[1] > none[1] && half[1] < local_full[1],
            "{none:?} {half:?} {local_full:?}"
        );
        // Two locals add their stops.
        let both = finish_pixel(px, &global, &[(&plus, 0.5), (&plus, 0.5)], &m);
        for k in 0..3 {
            assert!(
                (both[k] - local_full[k]).abs() < 1e-5,
                "{both:?} {local_full:?}"
            );
        }
        // A local curve at full weight composes under the global
        // curve: with a level global curve it is that curve.
        let curved = Baked::of(&Look {
            curves: Curves {
                rgb: vec![[0.0, 0.0], [0.5, 0.7], [1.0, 1.0]],
                ..Default::default()
            },
            ..Look::default()
        });
        let via_local = finish_pixel(px, &global, &[(&curved, 1.0)], &m);
        let via_global = finish_pixel(px, &curved, &[], &m);
        for k in 0..3 {
            assert!((via_local[k] - via_global[k]).abs() < 1e-5);
        }
        // A local mixer and a local grading count too.
        let mixer = Mixer {
            saturation: [-1.0; 8],
            ..Mixer::default()
        };
        let grey = Baked::of(&Look {
            mixer,
            ..Look::default()
        });
        let g = finish_pixel(px, &global, &[(&grey, 1.0)], &m);
        assert!(
            (g[0] - g[1]).abs() < 2e-3 && (g[1] - g[2]).abs() < 2e-3,
            "{g:?}"
        );
        let warm = Baked::of(&Look {
            grading: greycard_edit::Grading {
                shadows: greycard_edit::grading::Wheel {
                    hue: 0.0,
                    saturation: 1.0,
                },
                ..Default::default()
            },
            ..Look::default()
        });
        let w = finish_pixel(px, &global, &[(&warm, 1.0)], &m);
        assert!(w[0] > finish_pixel(px, &global, &[], &m)[0] + 0.02, "{w:?}");
        // A local's color blends by weight too, halfway at 0.5.
        let saturated = Baked::of(&Look {
            color: Color {
                saturation: 1.0,
                ..Color::default()
            },
            ..Look::default()
        });
        let sat_none = finish_pixel(px, &global, &[(&saturated, 0.0)], &m);
        let sat_half = finish_pixel(px, &global, &[(&saturated, 0.5)], &m);
        let sat_full = finish_pixel(px, &global, &[(&saturated, 1.0)], &m);
        assert_eq!(sat_none, finish_pixel(px, &global, &[], &m));
        assert!(
            sat_half[1] > sat_none[1] && sat_half[1] < sat_full[1],
            "{sat_none:?} {sat_half:?} {sat_full:?}"
        );
    }

    #[test]
    fn a_pick_reads_the_stages_the_droppers_want() {
        let light = Light::default();
        let mixer = Mixer::default();
        let color = Color::default();
        let curves = identity();
        // Mid grey, no exposure: encoded as the curve sees it, and
        // the lightness of what the tone curve made of it.
        let grey = pick(
            [MID_GREY; 3],
            &light,
            &mixer,
            &color,
            &BlackWhite::OFF,
            &Tint::OFF,
            &curves,
            Source::SCENE,
            DisplayCurve::Channels,
            None,
            FRAME_TYPICAL,
        );
        // The baseline is in the pick as it is in the render.
        let expect = encode(tone(
            shape(
                [MID_GREY * 2f32.powf(BASELINE_EXPOSURE); 3],
                &light.tone,
                None,
                highlights_span(FRAME_TYPICAL, BASELINE_EXPOSURE, light.tone.contrast),
            )[0],
        ));
        for k in 0..3 {
            assert!((grey.encoded[k] - expect).abs() < 1e-5, "{grey:?}");
        }
        let l = oklab([decode(expect); 3])[0];
        assert!((grey.lightness - l).abs() < 1e-4, "{grey:?} {l}");
        assert!((grey.luma - expect).abs() < 1e-5, "{grey:?}");
        // A red's hue sits in the red band, whatever the exposure
        // and the curve do after it.
        let red = pick(
            [0.5, 0.05, 0.05],
            &light,
            &mixer,
            &color,
            &BlackWhite::OFF,
            &Tint::OFF,
            &curves,
            Source::SCENE,
            DisplayCurve::Channels,
            None,
            FRAME_TYPICAL,
        );
        let (band, w) = nearest_band(red.hue);
        assert!(band == 0 && w > 0.5, "{red:?} {band} {w}");
        let brighter = Light {
            exposure: 1.0,
            ..Light::default()
        };
        let red2 = pick(
            [0.5, 0.05, 0.05],
            &brighter,
            &mixer,
            &color,
            &BlackWhite::OFF,
            &Tint::OFF,
            &curves,
            Source::SCENE,
            DisplayCurve::Channels,
            None,
            FRAME_TYPICAL,
        );
        assert!((red2.hue - red.hue).abs() < 1e-3, "{red:?} {red2:?}");
        assert!(red2.encoded[0] > red.encoded[0], "{red:?} {red2:?}");
        // A picture already rendered for a display takes no baseline
        // and no curve, so the encoded value is the input's.
        let raw = pick(
            [0.1, 0.2, 0.3],
            &light,
            &mixer,
            &color,
            &BlackWhite::OFF,
            &Tint::OFF,
            &curves,
            Source::Display,
            DisplayCurve::Channels,
            None,
            FRAME_TYPICAL,
        );
        for (k, v) in [0.1f32, 0.2, 0.3].iter().enumerate() {
            assert!((raw.encoded[k] - encode(*v)).abs() < 1e-5, "{raw:?}");
        }
    }

    #[test]
    fn a_switched_off_section_does_not_move_a_pick() {
        let light = Light::default();
        let curves = identity();
        let px = [0.5, 0.18, 0.06];
        let plain = pick(
            px,
            &light,
            &Mixer::default(),
            &Color::default(),
            &BlackWhite::OFF,
            &Tint::OFF,
            &curves,
            Source::SCENE,
            DisplayCurve::Channels,
            None,
            FRAME_TYPICAL,
        );
        // Every section's sliders wound right up, every switch off:
        // the dropper reads what it read with none of them set.
        let off_mixer = Mixer {
            enabled: false,
            hue: [30.0; BANDS],
            saturation: [1.0; BANDS],
            luminance: [1.0; BANDS],
        };
        let off_color = Color {
            enabled: false,
            saturation: 1.0,
            vibrance: 1.0,
        };
        let off_bw = BlackWhite::with_filter(greycard_edit::bw::Filter::Red, false);
        let held = pick(
            px,
            &light,
            &off_mixer,
            &off_color,
            &off_bw,
            &Tint::OFF,
            &curves,
            Source::SCENE,
            DisplayCurve::Channels,
            None,
            FRAME_TYPICAL,
        );
        let bare = pick(
            px,
            &light,
            &Mixer {
                enabled: false,
                ..Mixer::default()
            },
            &Color {
                enabled: false,
                ..Color::default()
            },
            &BlackWhite::OFF,
            &Tint::OFF,
            &curves,
            Source::SCENE,
            DisplayCurve::Channels,
            None,
            FRAME_TYPICAL,
        );
        assert_eq!(held, bare);
        // And that is the all-default answer to the last f32 place
        // the Oklab round trip leaves; `plain` takes the trip, since
        // an on-but-flat mixer still runs the pass.
        for k in 0..3 {
            assert!(
                (held.encoded[k] - plain.encoded[k]).abs() < 1e-5,
                "{held:?}"
            );
        }
        assert!((held.hue - plain.hue).abs() < 1e-3);
        assert!((held.lightness - plain.lightness).abs() < 1e-5);
        // And with the switches on they do move it, so the test is
        // not passing on a pick that ignores them.
        let on_mixer = Mixer {
            enabled: true,
            ..off_mixer
        };
        let moved = pick(
            px,
            &light,
            &on_mixer,
            &Color::default(),
            &BlackWhite::OFF,
            &Tint::OFF,
            &curves,
            Source::SCENE,
            DisplayCurve::Channels,
            None,
            FRAME_TYPICAL,
        );
        assert!(moved.encoded[0] != plain.encoded[0], "{moved:?} {plain:?}");
        let mono = pick(
            px,
            &light,
            &Mixer::default(),
            &Color::default(),
            &BlackWhite::with_filter(greycard_edit::bw::Filter::Red, true),
            &Tint::OFF,
            &curves,
            Source::SCENE,
            DisplayCurve::Channels,
            None,
            FRAME_TYPICAL,
        );
        assert!((mono.encoded[0] - mono.encoded[2]).abs() < 1e-4, "{mono:?}");
    }

    #[test]
    fn the_mixer_turns_hue_scales_chroma_and_leaves_grey_alone() {
        let identity = Mixer::default();
        let no_color = Color::default();
        let grey = [MID_GREY; 3];
        let g = mix(grey, &identity, &no_color);
        for k in 0..3 {
            assert!((g[k] - MID_GREY).abs() < 1e-4, "{g:?}");
        }
        // A Rec.2020 red, desaturated in the red band, moves toward grey
        // at the same lightness; the identity mixer returns it.
        let red = [0.5, 0.05, 0.05];
        let back = mix(red, &identity, &no_color);
        for k in 0..3 {
            assert!((back[k] - red[k]).abs() < 1e-4, "{back:?}");
        }
        let mut grey_reds = Mixer::default();
        grey_reds.saturation[0] = -1.0;
        grey_reds.saturation[7] = -1.0;
        let d = mix(red, &grey_reds, &no_color);
        assert!(
            (d[0] - d[1]).abs() < 1e-3 && (d[1] - d[2]).abs() < 1e-3,
            "{d:?}"
        );
        // The blue band leaves a red alone.
        let mut blues = Mixer::default();
        blues.saturation[5] = -1.0;
        blues.hue[5] = 30.0;
        let same = mix(red, &blues, &no_color);
        for k in 0..3 {
            assert!((same[k] - red[k]).abs() < 1e-4, "{same:?}");
        }
        // A hue turn moves a red toward orange: green rises.
        let mut warmer = Mixer::default();
        warmer.hue[0] = 30.0;
        warmer.hue[7] = 30.0;
        let w = mix(red, &warmer, &no_color);
        assert!(w[1] > red[1] * 1.5 && w[2] < red[2], "{w:?}");
        // Luminance up a stop: twice the light, channel ratios held.
        let brighter = Mixer {
            luminance: [1.0; 8],
            ..Default::default()
        };
        let b = mix(red, &brighter, &no_color);
        for k in 0..3 {
            assert!((b[k] - 2.0 * red[k]).abs() < 2e-3, "{b:?}");
        }
    }

    #[test]
    fn near_grey_noise_takes_no_gain_from_a_band() {
        // A dark rock's pixel: near grey, its hue in yellow by noise.
        let speck = [0.052, 0.050, 0.044];
        let lab = oklab(speck);
        let chroma = (lab[1] * lab[1] + lab[2] * lab[2]).sqrt();
        let hue = lab[2].atan2(lab[1]).to_degrees();
        assert!(chroma > 0.005 && chroma < 0.03, "{chroma}");
        assert!(hue > 60.0 && hue < 140.0, "{hue}");
        // A stop on orange, yellow and green, so any hue between
        // their centers gets the whole of it.
        let mut yellows = Mixer::default();
        yellows.luminance[1] = 1.0;
        yellows.luminance[2] = 1.0;
        yellows.luminance[3] = 1.0;
        let no_color = Color::default();
        // Read from a grey surround: left alone.
        let held = mix_with(
            speck,
            &yellows,
            &no_color,
            &BlackWhite::OFF,
            &Tint::OFF,
            Some([0.0, 0.0].into()),
        );
        for k in 0..3 {
            assert!((held[k] - speck[k]).abs() < 1e-5, "{held:?}");
        }
        // Read from itself: some of the gain, the ramp's share.
        let own = mix(speck, &yellows, &no_color);
        let luma = |c: [f32; 3]| LUMA[0] * c[0] + LUMA[1] * c[1] + LUMA[2] * c[2];
        let ratio = luma(own) / luma(speck);
        assert!(ratio > 1.05 && ratio < 1.9, "{ratio}");
        // A yellow with chroma to spare, read from itself or from a
        // like surround: the whole stop.
        let yellow = [0.5, 0.45, 0.1];
        let ylab = oklab(yellow);
        let full = mix(yellow, &yellows, &no_color);
        let ratio = luma(full) / luma(yellow);
        assert!((ratio - 2.0).abs() < 5e-3, "{ratio}");
        let same = mix_with(
            yellow,
            &yellows,
            &no_color,
            &BlackWhite::OFF,
            &Tint::OFF,
            Some([ylab[1], ylab[2]].into()),
        );
        assert_eq!(same, full);
        // And a grey pixel in a yellow surround takes the band's gain,
        // as the pixel between two yellow leaves should.
        let grey = [MID_GREY; 3];
        let lifted = mix_with(
            grey,
            &yellows,
            &no_color,
            &BlackWhite::OFF,
            &Tint::OFF,
            Some([ylab[1], ylab[2]].into()),
        );
        let ratio = luma(lifted) / luma(grey);
        assert!((ratio - 2.0).abs() < 5e-3, "{ratio}");
    }

    #[test]
    fn black_and_white_leaves_a_neutral_alone_and_takes_the_color_out() {
        use greycard_edit::bw::Filter;
        let no_mixer = Mixer::default();
        let no_color = Color::default();
        let chroma = |c: [f32; 3]| {
            let lab = oklab(c);
            (lab[1] * lab[1] + lab[2] * lab[2]).sqrt()
        };
        let mono =
            |c: [f32; 3], bw: &BlackWhite| mix_with(c, &no_mixer, &no_color, bw, &Tint::OFF, None);
        // Whatever the weights, a neutral grey comes out as it went
        // in: its confidence is nothing, so no band reaches it.
        let grey = [MID_GREY; 3];
        for f in Filter::ALL {
            let bw = BlackWhite::with_filter(f, true);
            let out = mono(grey, &bw);
            for k in 0..3 {
                assert!((out[k] - grey[k]).abs() < 1e-5, "{}: {out:?}", f.name());
            }
        }
        let custom = BlackWhite {
            enabled: true,
            weights: [1.0, -1.0, 0.7, -0.3, 0.5, -0.9, 0.2, 0.4],
            strength: 1.0,
        };
        let out = mono(grey, &custom);
        for k in 0..3 {
            assert!((out[k] - grey[k]).abs() < 1e-5, "{out:?}");
        }
        // And every picture out of it is neutral: no chroma left,
        // for any hue and any weights.
        for px in [[0.5, 0.05, 0.05], [0.1, 0.4, 0.15], [0.08, 0.2, 0.6]] {
            assert!(chroma(px) > 0.05, "a test color with chroma to lose");
            for bw in [&custom, &BlackWhite::with_filter(Filter::Red, true)] {
                assert!(chroma(mono(px, bw)) < 1e-6, "{:?}", mono(px, bw));
            }
        }
        // A saturated red patch is lighter under a red filter than
        // under a blue one, as it is through the glass.
        let red = [0.5, 0.05, 0.05];
        let light = |c: [f32; 3]| oklab(c)[0];
        let under_red = light(mono(red, &BlackWhite::with_filter(Filter::Red, true)));
        let under_blue = light(mono(red, &BlackWhite::with_filter(Filter::Blue, true)));
        let plain = light(mono(red, &BlackWhite::with_filter(Filter::None, true)));
        assert!(
            under_red > plain && plain > under_blue,
            "{under_red} {plain} {under_blue}"
        );
        // A stop of it either way, as the weights say: red's weight
        // is +0.8 under the red filter, -0.7 under the blue.
        // And by exactly the stops the weights say at its hue and
        // chroma, which is `bw.rs`'s arithmetic, reached through the
        // whole Oklab round trip.
        let hue = {
            let l = oklab(red);
            l[2].atan2(l[1]).to_degrees()
        };
        for (f, ratio) in [
            (Filter::Red, under_red / plain),
            (Filter::Blue, under_blue / plain),
        ] {
            let bw = BlackWhite::with_filter(f, true);
            let want = 2f32.powf(bw.stops(hue, chroma(red), oklab(red)[0]) / 3.0);
            assert!((ratio - want).abs() < 2e-3, "{}: {ratio} {want}", f.name());
        }
        // A blue sky darkens under the red filter and lifts under the
        // blue one, the other way about.
        let sky = [0.08, 0.2, 0.6];
        assert!(
            light(mono(sky, &BlackWhite::with_filter(Filter::Red, true)))
                < light(mono(sky, &BlackWhite::with_filter(Filter::None, true)))
        );
        assert!(
            light(mono(sky, &BlackWhite::with_filter(Filter::Blue, true)))
                > light(mono(sky, &BlackWhite::with_filter(Filter::None, true)))
        );
        // The section off is the picture untouched.
        let off = BlackWhite {
            enabled: false,
            ..custom
        };
        assert_eq!(mono(red, &off), mono(red, &BlackWhite::OFF));
        assert!(chroma(mono(red, &off)) > 0.05);
    }

    #[test]
    fn the_strength_scales_the_conversions_gain_and_the_mixer_stands_down() {
        use greycard_edit::bw::Filter;
        let light = |c: [f32; 3]| oklab(c)[0];
        let mono = |c: [f32; 3], bw: &BlackWhite| {
            mix_with(
                c,
                &Mixer::default(),
                &Color::default(),
                bw,
                &Tint::OFF,
                None,
            )
        };
        // A sky under Red: the gain is in stops and the strength
        // multiplies them, so twice the strength squares the ratio
        // the lightness is moved by.
        let sky = [0.10, 0.16, 0.42];
        let flat = light(mono(sky, &BlackWhite::with_filter(Filter::None, true)));
        let red = BlackWhite::with_filter(Filter::Red, true);
        let once = light(mono(sky, &red)) / flat;
        let twice = light(mono(
            sky,
            &BlackWhite {
                strength: 2.0,
                ..red
            },
        )) / flat;
        assert!(once < 0.9, "the sky goes down under a red filter: {once}");
        assert!((twice - once * once).abs() < 1e-4, "{once} {twice}");
        // And nothing of it at a strength of zero.
        let none = mono(
            sky,
            &BlackWhite {
                strength: 0.0,
                ..red
            },
        );
        for k in 0..3 {
            let flat = mono(sky, &BlackWhite::with_filter(Filter::None, true));
            assert!((none[k] - flat[k]).abs() < 1e-6, "{none:?} {flat:?}");
        }
        // The picture's color mixer does not act under the
        // conversion (`Edit::acting_mixer`): its luminance would be a
        // second set of band gains over the conversion's own.
        let m = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
        let mut edit = Edit {
            bw: BlackWhite::with_filter(Filter::None, true),
            ..Edit::default()
        };
        let bare = finish_pixel(sky, &Baked::global(&edit, Source::SCENE), &[], &m);
        edit.mixer.luminance = [0.8; BANDS];
        edit.mixer.saturation = [-0.5; BANDS];
        let wound_up = finish_pixel(sky, &Baked::global(&edit, Source::SCENE), &[], &m);
        assert_eq!(bare, wound_up, "the mixer is stood down");
        // With the conversion off it acts as it always did, and the
        // settings were never touched.
        edit.bw.enabled = false;
        let color = finish_pixel(sky, &Baked::global(&edit, Source::SCENE), &[], &m);
        edit.mixer.enabled = false;
        assert_ne!(
            color,
            finish_pixel(sky, &Baked::global(&edit, Source::SCENE), &[], &m)
        );
        assert_eq!(edit.mixer.luminance[0], 0.8);
    }

    #[test]
    fn nothing_after_the_mono_pass_can_bring_the_color_back() {
        // The mixer's saturation and the global vibrance and
        // saturation act before the conversion, so a picture with
        // both wound right up still comes out neutral, and the
        // conversion reads the band from the mean, not the pixel.
        let bw = BlackWhite::with_filter(greycard_edit::bw::Filter::Orange, true);
        let mixer = Mixer {
            saturation: [1.0; BANDS],
            ..Mixer::default()
        };
        let color = Color {
            enabled: true,
            saturation: 1.0,
            vibrance: 1.0,
        };
        let px = [0.4, 0.12, 0.06];
        let out = mix_with(px, &mixer, &color, &bw, &Tint::OFF, None);
        let lab = oklab(out);
        assert!((lab[1] * lab[1] + lab[2] * lab[2]).sqrt() < 1e-6, "{lab:?}");
        // Through the whole finish, with a curve and a grading over
        // it, the picture is neutral until the color curves tone it.
        let global = Baked {
            light: Light::default(),
            mixer,
            color,
            bw,
            tint: Tint::OFF,
            curves: identity(),
            source: Source::SCENE,
            display_curve: DisplayCurve::Channels,
            profile_tone: None,
            white: None,
            detail: [0.0; 5],
            output_share: 0.0,
            output_radius: None,
            output_threshold: None,
            output_sharpen: OutputSharpen::default(),
            vignette_shown: false,
            grain: 0.0,
        };
        let m = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
        let out = finish_pixel(px, &global, &[], &m);
        assert!(
            (out[0] - out[1]).abs() < 1e-4 && (out[1] - out[2]).abs() < 1e-4,
            "{out:?}"
        );
    }

    #[test]
    fn the_tint_pulls_a_patch_toward_a_hue_and_at_nothing_does_nothing() {
        let no_mixer = Mixer::default();
        let no_color = Color::default();
        let tinted =
            |c: [f32; 3], t: &Tint| mix_with(c, &no_mixer, &no_color, &BlackWhite::OFF, t, None);
        let chroma = |c: [f32; 3]| {
            let l = oklab(c);
            (l[1] * l[1] + l[2] * l[2]).sqrt()
        };
        let hue = |c: [f32; 3]| {
            let l = oklab(c);
            l[2].atan2(l[1]).to_degrees().rem_euclid(360.0)
        };
        // A zero amount does nothing at all, bit for bit: the tint
        // is not applied, and at the finish the Oklab pass a tint
        // alone would ask for is not entered, so the picture is the
        // picture.
        let grey = [MID_GREY; 3];
        let idle = Tint::new(210.0, 0.0);
        let m = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
        let plain = Baked {
            light: Light::default(),
            mixer: no_mixer,
            color: no_color,
            bw: BlackWhite::OFF,
            tint: Tint::OFF,
            curves: identity(),
            source: Source::SCENE,
            display_curve: DisplayCurve::Channels,
            profile_tone: None,
            white: None,
            detail: [0.0; 5],
            output_share: 0.0,
            output_radius: None,
            output_threshold: None,
            output_sharpen: OutputSharpen::default(),
            vignette_shown: false,
            grain: 0.0,
        };
        let bare = Baked {
            tint: idle,
            ..plain.clone()
        };
        for px in [grey, [0.5, 0.05, 0.05], [0.08, 0.2, 0.6]] {
            assert_eq!(tinted(px, &idle), tinted(px, &Tint::OFF));
            assert_eq!(
                finish_pixel(px, &bare, &[], &m),
                finish_pixel(px, &plain, &[], &m)
            );
        }
        // Mid grey at a full amount lands on the hue, with the chroma
        // `tint.rs` promises: the picture's own grey, colored.
        let full = Tint::new(210.0, 1.0);
        let out = tinted(grey, &full);
        assert!((hue(out) - 210.0).abs() < 0.5, "{:?}", oklab(out));
        let want = Tint::floor(oklab(grey)[0]);
        assert!((chroma(out) - want).abs() < 2e-3, "{} {want}", chroma(out));
        assert!(chroma(out) > 0.09, "clearly colored: {}", chroma(out));
        // The lightness is left where it was.
        assert!((oklab(out)[0] - oklab(grey)[0]).abs() < 1e-3);
        // A saturated red at half the amount lands halfway, in a and
        // b, between itself and its own chroma on the tint's hue: a
        // blend toward the hue, not a turn round to it.
        let red = [0.5, 0.05, 0.05];
        let half = Tint::new(210.0, 0.5);
        let blended = oklab(tinted(red, &half));
        let was = oklab(red);
        let (s, c) = 210f32.to_radians().sin_cos();
        let target = [chroma(red) * c, chroma(red) * s];
        for k in 0..2 {
            let want = (was[k + 1] + target[k]) / 2.0;
            assert!((blended[k + 1] - want).abs() < 2e-3, "{blended:?} {want}");
        }
        assert!(chroma(tinted(red, &half)) < chroma(red) / 2.0);
    }

    #[test]
    fn a_tint_colors_a_mono_picture_and_a_mask_blends_it_in() {
        let bw = BlackWhite::with_filter(greycard_edit::bw::Filter::Red, true);
        let chroma = |c: [f32; 3]| {
            let l = oklab(c);
            (l[1] * l[1] + l[2] * l[2]).sqrt()
        };
        let px = [0.4, 0.12, 0.06];
        let tint = Tint::new(40.0, 1.0);
        // The tint runs after the conversion, so a mono picture takes
        // it: that is what hand-coloring a black and white is. The
        // conversion still holds against everything that scales
        // chroma (`nothing_after_the_mono_pass_can_bring_the_color_back`).
        let mono = mix_with(px, &Mixer::default(), &Color::default(), &bw, &tint, None);
        assert!(chroma(mono) > 0.05, "{:?}", oklab(mono));
        let plain = mix_with(
            px,
            &Mixer::default(),
            &Color::default(),
            &bw,
            &Tint::OFF,
            None,
        );
        assert!(chroma(plain) < 1e-6, "{:?}", oklab(plain));
        // The hue is the tint's, not the picture's: the conversion
        // left no hue to argue with.
        let lab = oklab(mono);
        assert!(
            (lab[2].atan2(lab[1]).to_degrees() - 40.0).abs() < 0.5,
            "{lab:?}"
        );
        // And through the finish a mask blends the tint by its weight,
        // as a vector: half the mask is half the amount.
        let m = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
        let global = Baked {
            light: Light::default(),
            mixer: Mixer::default(),
            color: Color::default(),
            bw: BlackWhite::OFF,
            tint: Tint::OFF,
            curves: identity(),
            source: Source::SCENE,
            display_curve: DisplayCurve::Channels,
            profile_tone: None,
            white: None,
            detail: [0.0; 5],
            output_share: 0.0,
            output_radius: None,
            output_threshold: None,
            output_sharpen: OutputSharpen::default(),
            vignette_shown: false,
            grain: 0.0,
        };
        let local = Baked {
            tint,
            ..global.clone()
        };
        let grey = [MID_GREY; 3];
        let spread = |c: [f32; 3]| {
            c.iter().copied().fold(f32::MIN, f32::max) - c.iter().copied().fold(f32::MAX, f32::min)
        };
        let off = finish_pixel(grey, &global, &[], &m);
        let whole = finish_pixel(grey, &global, &[(&local, 1.0)], &m);
        let part = finish_pixel(grey, &global, &[(&local, 0.5)], &m);
        assert!(spread(off) < 1e-6, "{off:?}");
        assert!(
            spread(part) > 1e-3 && spread(part) < spread(whole),
            "{part:?} {whole:?}"
        );
        // Two masks at half a hue each are one at the hue between them.
        let east = Baked {
            tint: Tint::new(0.0, 0.5),
            ..global.clone()
        };
        let north = Baked {
            tint: Tint::new(90.0, 0.5),
            ..global.clone()
        };
        let both = finish_pixel(grey, &global, &[(&east, 1.0), (&north, 1.0)], &m);
        let middle = Baked {
            tint: Tint::from_vector([0.5, 0.5]),
            ..global.clone()
        };
        let one = finish_pixel(grey, &global, &[(&middle, 1.0)], &m);
        for k in 0..3 {
            assert!((both[k] - one[k]).abs() < 1e-6, "{both:?} {one:?}");
        }
    }

    /// A mask's own white balance at 3200 K over a develop at 5500 K,
    /// through the test profile, as `Local::of` makes it.
    fn warm_white() -> Matrix3 {
        crate::testing::white_shift()
            .local(&greycard_edit::LocalWhite::Absolute {
                temperature: 3200.0,
                tint: 0.0,
            })
            .expect("3200 K resolves")
    }

    #[test]
    fn a_masks_white_balance_is_its_matrix_on_the_developed_picture_by_its_weight() {
        let m = crate::export::Space::Srgb.matrix();
        let global = plain_look();
        let white = warm_white();
        let local = Baked {
            white: Some(white),
            ..Baked::of(&greycard_edit::Look::default())
        };
        let close = |a: [f32; 3], b: [f32; 3], what: &str| {
            for k in 0..3 {
                assert!((a[k] - b[k]).abs() < 2e-6, "{what}: {a:?} {b:?}");
            }
        };
        for px in [
            [0.18; 3],
            [0.4, 0.2, 0.05],
            [0.02, 0.05, 0.3],
            [0.9, 0.85, 0.8],
        ] {
            // At full weight: the picture developed at the mask's white,
            // finished under the global look.
            let whole = finish_pixel(px, &global, &[(&local, 1.0)], &m);
            close(
                whole,
                finish_pixel(apply3(&white, px), &global, &[], &m),
                "full",
            );
            // Half and half again are one at full, and a half is the
            // matrix halfway to the identity.
            let halves = finish_pixel(px, &global, &[(&local, 0.5), (&local, 0.5)], &m);
            close(halves, whole, "two halves");
            let half: Matrix3 = std::array::from_fn(|r| {
                std::array::from_fn(|c| {
                    let id = if r == c { 1.0 } else { 0.0 };
                    id + 0.5 * (white[r][c] - id)
                })
            });
            let part = finish_pixel(px, &global, &[(&local, 0.5)], &m);
            close(
                part,
                finish_pixel(apply3(&half, px), &global, &[], &m),
                "half",
            );
        }
        // A local without one asks for no matrix at all, so the pixel
        // is not touched, not even by an identity's rounding.
        let none = Baked::of(&greycard_edit::Look::default());
        assert_eq!(white_at(&[(&none, 1.0)]), None);
        assert_eq!(white_at(&[]), None);
        assert_eq!(
            white_at(&[(&none, 1.0), (&local, 0.0)]),
            Some([[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]])
        );
        // Warmer light named under the mask: a grey comes out bluer.
        let grey = finish_pixel([0.18; 3], &global, &[(&local, 1.0)], &m);
        assert!(grey[2] > grey[0] + 0.02, "{grey:?}");
    }

    #[test]
    fn the_mixers_reference_moves_with_a_masks_white() {
        // A flat patch: its mean is its own a and b, so the mean taken
        // with the pixel is the white-balanced pixel's own a and b.
        let white = warm_white();
        for px in [[0.4, 0.2, 0.05], [0.18; 3], [0.05, 0.1, 0.3]] {
            let lab = oklab(px);
            let (out, reference) = rebalanced(px, Some([lab[1], lab[2]].into()), &white);
            let want = oklab(apply3(&white, px));
            let [a, b] = reference.unwrap().mean;
            assert!(
                (a - want[1]).abs() < 1e-5 && (b - want[2]).abs() < 1e-5,
                "{px:?}: {a} {b} against {want:?}"
            );
            assert_eq!(out, apply3(&white, px));
        }
        assert_eq!(rebalanced([0.2; 3], None, &white).1, None);
    }

    #[test]
    fn a_range_mask_reads_the_picture_before_its_own_white() {
        use greycard_edit::mask::{Component, Shape};
        // A grey at a lightness of 0.6, and a hard window from 0.55 to
        // 0.65 about it: the mask is on there. Its own white, a matrix
        // that darkens the picture a stop, would take the grey out of
        // its window if the mask read the picture after it.
        let grey = from_lch(0.6, 0.0, 0.0);
        let (w, h) = (8usize, 4usize);
        let mut image = WorkingImage::new(w, h);
        for px in image.data.as_chunks_mut::<3>().0 {
            *px = grey;
        }
        let darker: Matrix3 = [[0.5, 0.0, 0.0], [0.0, 0.5, 0.0], [0.0, 0.0, 0.5]];
        assert!(sample(apply3(&darker, grey), None, 0.0).lightness < 0.55);
        let local = Local {
            baked: Baked {
                white: Some(darker),
                ..Baked::of(&greycard_edit::Look::default())
            },
            mask: Mask {
                components: vec![Component {
                    shape: Shape::Luminance {
                        low: 0.55,
                        high: 0.65,
                        low_feather: 0.0,
                        high_feather: 0.0,
                    },
                    ..Default::default()
                }],
                invert: false,
                ..Default::default()
            },
            aspect: 1.0,
            enabled: true,
            rasters: vec![None],
            refined: None,
            depth: None,
            opacity: 1.0,
        };
        let m = crate::export::Space::Srgb.matrix();
        let global = plain_look();
        let out = finish_with(
            &image,
            None,
            &global,
            std::slice::from_ref(&local),
            |x, y| ((x as f32 + 0.5) / w as f32, (y as f32 + 0.5) / w as f32),
            |_, _| (0.0, None),
            None,
            None,
            None,
            &m,
            |v| v,
        );
        // On, fully: the grey through the matrix.
        let want = finish_pixel(apply3(&darker, grey), &global, &[], &m);
        for px in out.as_chunks::<3>().0 {
            for k in 0..3 {
                assert!((px[k] - want[k]).abs() < 1e-6, "{px:?} {want:?}");
            }
        }
        assert!(want[0] < finish_pixel(grey, &global, &[], &m)[0]);
    }

    #[test]
    fn local_ab_is_a_five_by_five_mean_with_clamped_edges() {
        let a = [0.5, 0.2, 0.1];
        let b = [0.1, 0.3, 0.5];
        let (la, lb) = (oklab(a), oklab(b));
        // Flat: every pixel's own a and b, the edges included.
        let flat = WorkingImage {
            width: 7,
            height: 6,
            data: a.repeat(42),
        };
        for ab in local_ab(&flat) {
            assert!((ab[0] - la[1]).abs() < 1e-6 && (ab[1] - la[2]).abs() < 1e-6);
        }
        // A checkerboard: 13 of one and 12 of the other about an
        // interior pixel.
        let mut data = Vec::new();
        for y in 0..9 {
            for x in 0..9 {
                data.extend_from_slice(if (x + y) % 2 == 0 { &a } else { &b });
            }
        }
        let board = WorkingImage {
            width: 9,
            height: 9,
            data,
        };
        let ab = local_ab(&board)[4 * 9 + 4];
        let want = [
            (13.0 * la[1] + 12.0 * lb[1]) / 25.0,
            (13.0 * la[2] + 12.0 * lb[2]) / 25.0,
        ];
        assert!((ab[0] - want[0]).abs() < 1e-6 && (ab[1] - want[1]).abs() < 1e-6);
        // A corner sees itself clamped: 3x3 distinct pixels, the
        // rest repeats of the edge, and the count still comes out.
        let corner = local_ab(&board)[0];
        // Rows -2..=2 clamp to 0,0,0,1,2; columns the same; the
        // pixel (0,0) is `a`, so the tally follows the parity.
        let mut tally = [0.0f32; 2];
        for sy in [0usize, 0, 0, 1, 2] {
            for sx in [0usize, 0, 0, 1, 2] {
                let l = if (sx + sy) % 2 == 0 { la } else { lb };
                tally[0] += l[1] / 25.0;
                tally[1] += l[2] / 25.0;
            }
        }
        assert!((corner[0] - tally[0]).abs() < 1e-6 && (corner[1] - tally[1]).abs() < 1e-6);
    }

    /// A pixel that is no number, or an infinity, leaves no square: the
    /// means about its neighbors are of the taps that are numbers, at
    /// full size and reduced, and the black and white's wide mean too.
    #[test]
    fn a_pixel_that_is_no_number_leaves_no_square_in_the_means() {
        let a = [0.5, 0.2, 0.1];
        let b = [0.1, 0.3, 0.5];
        let (la, lb) = (oklab(a), oklab(b));
        let (w, h) = (11usize, 9usize);
        let mut data = Vec::new();
        for y in 0..h {
            for x in 0..w {
                data.extend_from_slice(if (x + y) % 2 == 0 { &a } else { &b });
            }
        }
        let mut image = WorkingImage {
            width: w,
            height: h,
            data,
        };
        // A NaN at (5, 4), a `b` pixel, and an infinity at (1, 1).
        image.data[(4 * w + 5) * 3..(4 * w + 5) * 3 + 3].fill(f32::NAN);
        image.data[(w + 1) * 3] = f32::INFINITY;
        let local = local_ab(&image);
        for (i, ab) in local.iter().enumerate() {
            assert!(ab[0].is_finite() && ab[1].is_finite(), "{i}: {ab:?}");
        }
        // Beside the NaN: the 5x5 about (6, 4) is 13 of `a` and 12 of
        // `b`, the NaN one of the `b`s.
        let ab = local[4 * w + 6];
        let want = [
            (13.0 * la[1] + 11.0 * lb[1]) / 24.0,
            (13.0 * la[2] + 11.0 * lb[2]) / 24.0,
        ];
        assert!(
            (ab[0] - want[0]).abs() < 1e-6 && (ab[1] - want[1]).abs() < 1e-6,
            "{ab:?} {want:?}"
        );
        for reach in [0.5, 0.7] {
            for ab in local_ab_at(&image, reach) {
                assert!(ab[0].is_finite() && ab[1].is_finite(), "{reach}: {ab:?}");
            }
        }
        let wide = wide_lab_at(&image, &local, 1.0);
        for (i, lab) in wide.iter().enumerate() {
            let own = i == 4 * w + 5 || i == w + 1;
            assert!(own || lab.iter().all(|v| v.is_finite()), "{i}: {lab:?}");
        }
        // A pixel past any light, finite, is left out as a NaN is.
        let mut huge = image.clone();
        let mut nan = image.clone();
        huge.data[(7 * w + 8) * 3] = 1e35;
        nan.data[(7 * w + 8) * 3] = f32::NAN;
        assert_eq!(local_ab(&huge), local_ab(&nan));
        // A box of nothing but NaN is a mean of nothing, zero.
        let blank = WorkingImage {
            width: 3,
            height: 3,
            data: vec![f32::NAN; 27],
        };
        assert!(local_ab(&blank).iter().all(|ab| *ab == [0.0, 0.0]));
    }

    #[test]
    fn the_color_mean_spans_the_same_scene_at_half_size() {
        // A stripe of color six pixels wide on grey, and the same
        // picture binned 2x2: three pixels wide. A window that takes
        // the stripe's chroma and not four fifths of it.
        let (w, h) = (32usize, 8usize);
        let ok = greycard_core::color::Oklab::for_working_space();
        let from_lms = greycard_core::color::invert3(ok.to_lms).unwrap();
        let of_lab = |lab: [f32; 3]| {
            let lms = greycard_core::color::apply3(&greycard_core::color::LAB_TO_LMS, lab)
                .map(|v| v * v * v);
            greycard_core::color::apply3(&from_lms, lms)
        };
        let (grey, teal) = (of_lab([0.6, 0.0, 0.0]), of_lab([0.6, -0.07, -0.07]));
        let chroma = 0.07 * 2f32.sqrt();
        let mut data = Vec::new();
        for _ in 0..h {
            for x in 0..w {
                data.extend(if (12..18).contains(&x) { teal } else { grey });
            }
        }
        let full = WorkingImage {
            width: w,
            height: h,
            data,
        };
        let mut binned = Vec::new();
        for y in 0..h / 2 {
            for x in 0..w / 2 {
                let mut c = [0.0f32; 3];
                for (dy, dx) in [(0, 0), (0, 1), (1, 0), (1, 1)] {
                    let px = full.pixel(2 * x + dx, 2 * y + dy);
                    (0..3).for_each(|k| c[k] += px[k] / 4.0);
                }
                binned.extend(c);
            }
        }
        let half = WorkingImage {
            width: w / 2,
            height: h / 2,
            data: binned,
        };
        let window = greycard_edit::mask::Shape::Color {
            hue: 225.0,
            width: 30.0,
            hue_feather: 0.0,
            chroma: 0.9 * chroma,
            chroma_feather: 0.0,
        };
        let weight = |image: &WorkingImage, ab: &[[f32; 2]], x: usize| {
            let i = (image.height / 2) * image.width + x;
            window.of_sample(sample(image.pixel(x, image.height / 2), Some(ab[i]), 0.0))
        };
        let at_full = local_ab(&full);
        let fixed = local_ab_at(&half, 0.5);
        let own = local_ab_at(&half, 1.0);
        // Each half pixel against the two full ones it bins.
        for x in 0..w / 2 {
            let want = weight(&full, &at_full, 2 * x).max(weight(&full, &at_full, 2 * x + 1));
            assert_eq!(weight(&half, &fixed, x), want, "column {x}");
        }
        // The stripe's middle is in at full size and at the fixed
        // scale; a 5x5 of the half-size pixels reads grey into it.
        assert_eq!(weight(&half, &fixed, 7), 1.0);
        assert_eq!(weight(&half, &own, 7), 0.0);
    }

    /// How far a color window with hard edges at half size is from
    /// the full-size one binned 2x2, with the mean at the half-size
    /// pixels and at the fixed scale: `GREYCARD_MASK_FRAME` names the
    /// raw. Run it in release, ignored tests included, with the output
    /// shown.
    #[test]
    #[ignore]
    fn a_real_frames_color_window_at_half_size() {
        let Some(path) = std::env::var_os("GREYCARD_MASK_FRAME") else {
            panic!("set GREYCARD_MASK_FRAME to a raw");
        };
        let frame = greycard_core::decode::decode_path(&path).expect("decode");
        let settings = greycard_core::develop::DevelopSettings::default();
        let full = greycard_core::develop::develop(&frame, &settings)
            .expect("develop")
            .image;
        let (w, h) = (full.width / 2 * 2, full.height / 2 * 2);
        let half = crate::export::fit_exact(&full, (w / 2) as u32, (h / 2) as u32).unwrap();
        let window = greycard_edit::mask::Shape::Color {
            hue: 195.0,
            width: 30.0,
            hue_feather: 0.0,
            chroma: 0.03,
            chroma_feather: 0.0,
        };
        let weights = |image: &WorkingImage, ab: &[[f32; 2]]| -> Vec<f32> {
            (0..image.width * image.height)
                .into_par_iter()
                .map(|i| {
                    let (x, y) = (i % image.width, i / image.width);
                    window.of_sample(sample(image.pixel(x, y), Some(ab[i]), 0.0))
                })
                .collect()
        };
        let at_full = weights(&full, &local_ab(&full));
        let (hw, hh) = (half.width, half.height);
        let binned: Vec<f32> = (0..hw * hh)
            .map(|i| {
                let (x, y) = (2 * (i % hw), 2 * (i / hw));
                let at = |x: usize, y: usize| at_full[y * full.width + x];
                (at(x, y) + at(x + 1, y) + at(x, y + 1) + at(x + 1, y + 1)) / 4.0
            })
            .collect();
        let covered = binned.iter().sum::<f32>() / binned.len() as f32;
        eprintln!(
            "{} x {}, the window covers {:.1}%",
            full.width,
            full.height,
            100.0 * covered
        );
        for (name, reach) in [("its own pixels", 1.0), ("the fixed scale", 0.5)] {
            let got = weights(&half, &local_ab_at(&half, reach));
            let d: Vec<f32> = got
                .iter()
                .zip(&binned)
                .map(|(a, b)| (a - b).abs())
                .collect();
            let n = d.len() as f32;
            eprintln!(
                "{name}: max {:.3}, mean {:.4}, over 0.5 {:.2}%, coverage {:.1}%",
                d.iter().fold(0.0f32, |m, v| m.max(*v)),
                d.iter().sum::<f32>() / n,
                100.0 * d.iter().filter(|v| **v > 0.5).count() as f32 / n,
                100.0 * got.iter().sum::<f32>() / n,
            );
        }
    }

    #[test]
    fn color_scales_chroma_and_leaves_grey_alone() {
        let no_mix = Mixer::default();
        let grey = [MID_GREY; 3];
        let up = Color {
            saturation: 1.0,
            ..Color::default()
        };
        let g = mix(grey, &no_mix, &up);
        for k in 0..3 {
            assert!((g[k] - MID_GREY).abs() < 1e-4, "{g:?}");
        }
        // Saturation +1 doubles a color's Oklab chroma, -1 sends it
        // to zero.
        let red = [0.5, 0.05, 0.05];
        let chroma = |c: [f32; 3]| {
            let lab = oklab(c);
            (lab[1] * lab[1] + lab[2] * lab[2]).sqrt()
        };
        let base = chroma(red);
        let doubled = chroma(mix(red, &no_mix, &up));
        assert!((doubled / base - 2.0).abs() < 1e-3, "{doubled} {base}");
        let down = Color {
            saturation: -1.0,
            ..Color::default()
        };
        assert!(chroma(mix(red, &no_mix, &down)) < 1e-4);
        // Vibrance lifts a pale color's chroma by a larger ratio than
        // a vivid one's.
        let vib = Color {
            vibrance: 1.0,
            ..Color::default()
        };
        let pale = [0.25, 0.18, 0.15];
        let vivid = [0.5, 0.02, 0.02];
        let pale_ratio = chroma(mix(pale, &no_mix, &vib)) / chroma(pale);
        let vivid_ratio = chroma(mix(vivid, &no_mix, &vib)) / chroma(vivid);
        assert!(
            pale_ratio > vivid_ratio,
            "{pale_ratio} should exceed {vivid_ratio}"
        );
    }

    #[test]
    fn a_switched_off_shape_weighs_nothing_and_paints_nothing() {
        use greycard_edit::brush::{Op, Stroke};
        use greycard_edit::mask::{Component, Mode, Shape};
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
            baked: Baked::of(&greycard_edit::Look::default()),
            rasters: rasterize(&mask, 0.667, |_| None),
            mask,
            aspect: 1.0,
            enabled: true,
            refined: None,
            depth: None,
            opacity: 1.0,
        };
        let both = local(Mask {
            components: vec![
                disc([0.3, 0.5], Mode::Add),
                disc([0.4, 0.5], Mode::Subtract),
            ],
            invert: false,
            ..Default::default()
        });
        let mut off = both.clone();
        off.mask.components[1].enabled = false;
        let add_alone = local(Mask {
            components: vec![disc([0.3, 0.5], Mode::Add)],
            invert: false,
            ..Default::default()
        });
        assert_eq!(both.weight(0.45, 0.5), 0.0);
        for k in 0..32 {
            let u = k as f32 / 31.0;
            assert_eq!(off.weight(u, 0.5), add_alone.weight(u, 0.5));
        }
        // A brush switched off is not even painted, so the export
        // does not pay for a raster nothing reads.
        let mut stroke = Stroke::new(Op::Add, 0.05, 0.5, 1.0);
        stroke.points.push([0.5, 0.5]);
        let brushed = Mask {
            components: vec![Component {
                shape: Shape::Brush {
                    strokes: vec![stroke],
                },
                enabled: false,
                ..Default::default()
            }],
            invert: false,
            ..Default::default()
        };
        assert!(rasterize(&brushed, 0.667, |_| None)[0].is_none());
        // Every shape off is an empty mask, which the callers turn
        // the local off for rather than blend a mask of zeroes.
        assert!(brushed.is_empty());
    }

    /// A sidecar whose brush runs to a point far off the picture is
    /// rastered as an export has it, in bounded work, and paints the
    /// line as far as the picture goes. On a thread, so that one that
    /// never ends fails the test rather than hanging the suite.
    #[test]
    fn a_sidecar_with_a_far_brush_point_is_rastered_in_time() {
        let json = r#"{"current":{"version":10,"adjustments":[{"id":1,"mask":{"components":[
            {"shape":{"kind":"brush","strokes":[{"points":[[0.0,0.3],[1e9,0.3]],
            "radius":0.05,"feather":0.5,"flow":1.0}]}}]}}]}}"#;
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let edit = greycard_edit::Sidecar::from_json(json, &greycard_edit::Edit::default())
                .unwrap()
                .current()
                .clone();
            let a = &edit.adjustments[0];
            let local = Local::of(a, 0.667, rasterize(&a.mask, 0.667, |_| None), None);
            tx.send([local.weight(0.9, 0.3), local.weight(0.9, 0.5)])
        });
        let weights = rx.recv_timeout(std::time::Duration::from_secs(60));
        assert_eq!(weights, Ok([1.0, 0.0]));
    }

    /// A working-space color from Oklab lightness, hue and chroma.
    fn from_lch(l: f32, hue: f32, chroma: f32) -> [f32; 3] {
        let ok = Oklab::for_working_space();
        let from_lms = greycard_core::color::invert3(ok.to_lms).unwrap();
        let (s, c) = hue.to_radians().sin_cos();
        let lms = apply3(&LAB_TO_LMS, [l, chroma * c, chroma * s]).map(|v| v * v * v);
        apply3(&from_lms, lms)
    }

    #[test]
    fn the_sample_is_the_picture_before_the_look_at_the_global_exposure() {
        // Oklab L of mid grey is about 0.57; the sample adds the
        // stops it is given and nothing else.
        let grey = sample([0.18; 3], None, 0.0);
        assert!((grey.lightness - 0.5647).abs() < 2e-3, "{grey:?}");
        assert!(grey.a.abs() < 1e-4 && grey.b.abs() < 1e-4);
        let up = sample([0.18; 3], None, 1.0);
        assert!((up.lightness - 2f32.cbrt() * grey.lightness).abs() < 2e-3);
        // The sensor's white is 1, and past it the scale goes on: a
        // highlight is not clipped into the ones under it.
        assert!((sample([1.0; 3], None, 0.0).lightness - 1.0).abs() < 2e-3);
        assert!((sample([4.0; 3], None, 0.0).lightness - 4f32.cbrt()).abs() < 5e-3);
        // The hue is the pixel's, whatever the exposure; its chroma
        // takes the cube root of the gain, as Oklab's a and b do, and
        // a mean handed in is used in place of the pixel's own.
        let skin = from_lch(0.6, 55.0, 0.08);
        let s0 = sample(skin, None, 0.0);
        let s1 = sample(skin, None, 1.5);
        assert!((s0.hue() - 55.0).abs() < 0.1 && (s1.hue() - 55.0).abs() < 0.1);
        assert!((s0.chroma() - 0.08).abs() < 1e-3, "{}", s0.chroma());
        assert!((s1.chroma() / s0.chroma() - 2f32.powf(0.5)).abs() < 1e-3);
        let meant = sample(skin, Some([0.0, 0.1]), 0.0);
        assert!((meant.hue() - 90.0).abs() < 1e-3);
    }

    #[test]
    fn a_range_mask_acts_where_the_picture_is_and_holds_under_its_own_edit() {
        use greycard_edit::mask::{Component, Shape};
        // Flat halves five pixels wide, so the mean about the middle of
        // each is that half's own: a dark grey, a bright one, skin and
        // a blue.
        let colors = [
            [0.02; 3],
            [0.7; 3],
            from_lch(0.5, 55.0, 0.08),
            from_lch(0.4, 250.0, 0.1),
        ];
        let (w, h) = (20usize, 5usize);
        let mut image = WorkingImage::new(w, h);
        for (i, px) in image.data.as_chunks_mut::<3>().0.iter_mut().enumerate() {
            *px = colors[(i % w) / 5];
        }
        let middle = |k: usize| 2 * w + k * 5 + 2;
        let m = crate::export::Space::Srgb.matrix();
        let global = plain_look();
        let local = |shape: Shape, stops: f32| {
            let mut look = greycard_edit::Look::default();
            look.light.exposure = stops;
            Local {
                baked: Baked::of(&look),
                mask: Mask {
                    components: vec![Component {
                        shape,
                        ..Default::default()
                    }],
                    invert: false,
                    ..Default::default()
                },
                aspect: 1.0,
                enabled: true,
                rasters: vec![None],
                refined: None,
                depth: None,
                opacity: 1.0,
            }
        };
        let render = |global: &Baked, locals: &[Local]| -> Vec<u8> {
            finish_with(
                &image,
                None,
                global,
                locals,
                |x, y| ((x as f32 + 0.5) / w as f32, (y as f32 + 0.5) / w as f32),
                |_, _| (0.0, None),
                None,
                None,
                None,
                &m,
                |v| (v * 255.0).round() as u8,
            )
        };
        let px = |out: &[u8], k: usize| out[middle(k) * 3..middle(k) * 3 + 3].to_vec();
        let bare = render(&global, &[]);
        // The bright grey, pushed a stop, and nothing else.
        let lum = local(Shape::LUMINANCE, 1.0);
        let out = render(&global, std::slice::from_ref(&lum));
        let want = |k: usize, stops: f32| {
            let mut look = greycard_edit::Look::default();
            look.light.exposure = stops;
            finish_pixel(colors[k], &global, &[(&Baked::of(&look), 1.0)], &m)
                .map(|v| (v * 255.0).round() as u8)
                .to_vec()
        };
        assert_eq!(px(&out, 1), want(1, 1.0));
        for k in [0, 2, 3] {
            assert_eq!(px(&out, k), px(&bare, k), "color {k}");
        }
        // The mask's own exposure does not move it: pushed three stops
        // more, it is on the same pixels.
        let out3 = render(&global, &[local(Shape::LUMINANCE, 3.0)]);
        assert_eq!(px(&out3, 1), want(1, 3.0));
        assert_eq!(px(&out3, 2), px(&bare, 2));
        // The global exposure does: three stops down, the bright grey
        // is under the window and the local is nowhere.
        let mut dark = global.clone();
        dark.light.exposure = -3.0;
        assert_eq!(
            render(&dark, std::slice::from_ref(&lum)),
            render(&dark, &[])
        );
        // The skin preset takes the skin and leaves the blue and the
        // greys; a window at the blue the other way round.
        let skin = render(&global, &[local(Shape::skin(), 1.0)]);
        assert_eq!(px(&skin, 2), want(2, 1.0));
        for k in [0, 1, 3] {
            assert_eq!(px(&skin, k), px(&bare, k), "color {k}");
        }
        let blue = render(&global, &[local(Shape::color_at(250.0), 1.0)]);
        assert_eq!(px(&blue, 3), want(3, 1.0));
        assert_eq!(px(&blue, 2), px(&bare, 2));
        // Handed a picture of its own to sample (an export's, before
        // its output sharpen), the masks read that one and the finish
        // the other: here the sample has the dark and the bright
        // greys swapped, so the push lands on the dark one.
        let mut swapped = image.clone();
        for (i, px) in swapped.data.as_chunks_mut::<3>().0.iter_mut().enumerate() {
            *px = colors[[1, 0, 2, 3][(i % w) / 5]];
        }
        let out = finish_with(
            &image,
            Some(&swapped),
            &global,
            std::slice::from_ref(&lum),
            |x, y| ((x as f32 + 0.5) / w as f32, (y as f32 + 0.5) / w as f32),
            |_, _| (0.0, None),
            None,
            None,
            None,
            &m,
            |v| (v * 255.0).round() as u8,
        );
        assert_eq!(px(&out, 0), want(0, 1.0));
        assert_eq!(px(&out, 1), px(&bare, 1));
    }

    // Issue 132: Whites down as the white point and its roll over white.

    /// The frames the whites' invariants run on, in stops over grey at
    /// the picture's exposure: a typical one, one whose top is two
    /// stops over white, a low-key one, and merges (a top four over with
    /// two kept, three over with four kept) at three exposures. Each as
    /// its range, exposure, and headroom.
    fn whites_frames() -> Vec<([f32; 2], f32, f32)> {
        let w = DISPLAY_WHITE_STOPS;
        let mut frames = vec![
            (FRAME_TYPICAL, BASELINE_EXPOSURE, 0.0),
            ([w - 1.0, w + 2.0], 0.0, 0.0),
            ([-3.5, -0.5], 0.0, 0.0),
        ];
        for (range, headroom) in [([w - 3.0, w + 4.0], 2.0), ([w - 1.0, w + 3.0], 4.0)] {
            for exposure in [-1.0f32, 0.0, 0.6] {
                frames.push((range, exposure, headroom));
            }
        }
        frames
    }

    /// The shifts' corners the invariants run at: Highlights, Midtones,
    /// and Shadows each at -2, 0, and +2.
    fn shift_corners() -> Vec<(f32, f32, f32)> {
        let v = [-2.0f32, 0.0, 2.0];
        v.iter()
            .flat_map(|&h| v.iter().flat_map(move |&m| v.map(|s| (h, m, s))))
            .collect()
    }

    /// The shape on a frame of [`whites_frames`], rolled or the white
    /// point alone: a pixel `px` before the exposure, its region `g` (or
    /// none).
    fn shape_on_with(
        frame: ([f32; 2], f32, f32),
        t: &Tone,
        px: [f32; 3],
        g: Option<f32>,
        roll: bool,
    ) -> [f32; 3] {
        let (range, exposure, headroom) = frame;
        let span = highlights_span(range, exposure, t.contrast);
        let kept = Kept::of(range, exposure, t.contrast, headroom, DISPLAY_WHITE_STOPS);
        let px = px.map(|v| v * 2f32.powf(exposure));
        let g = g.map(|g| t.contrast * (g + exposure));
        shape_rolled(px, t, g, span, kept, DISPLAY_WHITE_STOPS, roll)
    }

    fn shape_on(frame: ([f32; 2], f32, f32), t: &Tone, px: [f32; 3], g: Option<f32>) -> [f32; 3] {
        shape_on_with(frame, t, px, g, true)
    }

    /// The colors the whites' tests carry: grey, a warm, and the
    /// saturated yellow, red, neon green, and sky blue of the review.
    const WHITES_COLORS: [[f32; 3]; 6] = [
        [1.0, 1.0, 1.0],
        [1.0, 0.7, 0.4],
        [1.0, 0.85, 0.05],
        [1.0, 0.08, 0.05],
        [0.15, 1.0, 0.1],
        [0.25, 0.6, 1.0],
    ];

    fn colored(color: [f32; 3], stops: f32) -> [f32; 3] {
        let y = LUMA[0] * color[0] + LUMA[1] * color[1] + LUMA[2] * color[2];
        color.map(|v| v / y * MID_GREY * 2f32.powf(stops))
    }

    #[test]
    fn a_brighter_flat_region_never_renders_darker() {
        // A flat region (its pixels its reading, as a smooth sky's are)
        // swept up through the frame, plane on and off, at every corner
        // of the shifts with the whites from past the slider's floor to
        // its top: the curve across regions never turns back.
        for frame in whites_frames() {
            for (h, m, s) in shift_corners() {
                for whites in [0.0f32, -0.5, -1.0, -2.0, -3.5, 1.0, 2.0] {
                    let t = Tone {
                        highlights: h,
                        midtones: m,
                        shadows: s,
                        whites,
                        ..Tone::default()
                    };
                    for plane in [true, false] {
                        let mut last = f32::MIN;
                        for i in 0..=700 {
                            let x = -6.0 + i as f32 * 0.02;
                            let o = shape_on(frame, &t, grey_at(x), plane.then_some(x))[1]
                                .max(1e-12)
                                .log2();
                            assert!(
                                o >= last - 1e-4,
                                "{frame:?} {t:?} plane {plane} region {x}: {o} under {last}"
                            );
                            last = o;
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn no_plane_is_the_planed_path_on_a_flat_region() {
        // A base before its plane exists, and the dropper's pick, read a
        // pixel's own luminance: on a flat region that is the plane's
        // reading, so the two agree there, on plain frames and merges.
        for frame in whites_frames() {
            for (h, m, s) in shift_corners() {
                for whites in [0.0f32, -0.5, -1.0, -2.0, -3.5, 1.0] {
                    let t = Tone {
                        highlights: h,
                        midtones: m,
                        shadows: s,
                        whites,
                        ..Tone::default()
                    };
                    for i in 0..=120 {
                        let x = -6.0 + i as f32 * 0.1;
                        let a = shape_on(frame, &t, grey_at(x), Some(x))[1]
                            .max(1e-12)
                            .log2();
                        let b = shape_on(frame, &t, grey_at(x), None)[1].max(1e-12).log2();
                        assert!(
                            (a - b).abs() < 1e-4,
                            "{frame:?} {t:?} at {x}: planed {a}, unplaned {b}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn no_pixel_folds_within_a_region_under_the_whites() {
        // One region, its reading held: a brighter pixel never comes
        // out darker, saturated or not, wherever the roll compresses.
        for frame in whites_frames() {
            for (h, m, s) in shift_corners() {
                for k in 1..=7 {
                    let t = Tone {
                        highlights: h,
                        midtones: m,
                        shadows: s,
                        whites: -(k as f32) * 0.5,
                        ..Tone::default()
                    };
                    for color in [WHITES_COLORS[0], WHITES_COLORS[3]] {
                        for gi in 0..=6 {
                            let g = -2.0 + gi as f32;
                            let mut last = [f32::MIN; 3];
                            for i in 0..=400 {
                                let x = g - 3.0 + i as f32 * 0.02;
                                let o = shape_on(frame, &t, colored(color, x), Some(g));
                                for c in 0..3 {
                                    let o = o[c].max(1e-12).log2();
                                    assert!(
                                        o >= last[c] - 1e-5,
                                        "{frame:?} {t:?} {color:?} region {g} pixel {x}: {o} under {}",
                                        last[c]
                                    );
                                    last[c] = o;
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn every_slider_and_the_exposure_move_the_shape_continuously() {
        // Highlights, Midtones, Shadows, Whites, and the exposure, each
        // swept over four stops at corners of the others: at the
        // steepest step a sweep takes, a hundred finer steps take a
        // hundredth of it each, near enough, so the shape turns there
        // and never jumps; Whites through zero, where the roll comes in.
        for frame in whites_frames() {
            for (a, b, whites) in [
                (-2.0f32, -2.0f32, -1.0f32),
                (2.0, -2.0, -2.0),
                (0.0, 0.0, -0.5),
                (0.0, 0.0, 0.0),
            ] {
                for axis in 0..5 {
                    let at_v = |v: f32| {
                        let mut t = Tone {
                            highlights: a,
                            midtones: b,
                            shadows: -a,
                            whites,
                            ..Tone::default()
                        };
                        let mut f = frame;
                        match axis {
                            0 => t.highlights = v,
                            1 => t.midtones = v,
                            2 => t.shadows = v,
                            3 => t.whites = v,
                            _ => f.1 = frame.1 + v,
                        }
                        (f, t)
                    };
                    for gi in 0..=9 {
                        let g = -3.0 + gi as f32;
                        for x in [g - 0.5, g, g + 0.5] {
                            let at = |v: f32| {
                                let (f, t) = at_v(v);
                                shape_on(f, &t, grey_at(x), Some(g))[1].max(1e-12).log2()
                            };
                            let (mut worst, mut at_w) = (0.0f32, 0.0f32);
                            let mut last = at(-2.0);
                            for i in 1..=400 {
                                let v = -2.0 + i as f32 * 0.01;
                                let o = at(v);
                                if (o - last).abs() > worst {
                                    (worst, at_w) = ((o - last).abs(), v);
                                }
                                last = o;
                            }
                            let mut last = at(at_w - 0.01);
                            let mut fine = 0.0f32;
                            for i in 1..=100 {
                                let o = at(at_w - 0.01 + i as f32 * 1e-4);
                                fine = fine.max((o - last).abs());
                                last = o;
                            }
                            assert!(
                                fine <= worst / 20.0 + 1e-4,
                                "{frame:?} axis {axis} at {at_w}, region {g} pixel {x}: \
                                 {worst} a step, {fine} a hundredth of one"
                            );
                        }
                    }
                }
            }
        }
    }

    /// The slope of the shape where the roll starts, in the pixel and in
    /// Whites: either side of the knee's band and of each corner, and
    /// either side of Whites zero, the one-sided slopes agree, so there
    /// is no kink; printed for the record.
    #[test]
    fn the_roll_has_no_kink_in_the_pixel_or_in_whites() {
        let span = typical();
        let at = |stops: f32, whites: f32| {
            let t = Tone {
                whites,
                ..Tone::default()
            };
            shape(grey_at(stops), &t, None, span)[1].max(1e-12).log2()
        };
        let h = 2e-3f32;
        let mut most = 1.0f32;
        for whites in [-0.25f32, -0.5, -1.0, -2.0] {
            let down = -whites;
            let reach = greycard_edit::auto::whites_roll_reach(down);
            let knee = greycard_edit::auto::whites_roll_knee(down);
            let w = greycard_edit::auto::WHITES_ROLL_SOFT;
            // The white point's input that lands a channel at `t` from
            // white, found by halving.
            let input = |t: f32| {
                let (mut lo, mut hi) = (-4.0f32, 12.0f32);
                for _ in 0..60 {
                    let mid = 0.5 * (lo + hi);
                    let y = white_point(
                        grey_at(mid),
                        whites,
                        whites_pivot(span),
                        DISPLAY_WHITE_STOPS,
                    )[1];
                    if (y / MID_GREY).log2() - DISPLAY_WHITE_STOPS > t {
                        hi = mid;
                    } else {
                        lo = mid;
                    }
                }
                lo
            };
            for edge in [knee - w, knee + w, reach - w, reach + w] {
                let x = input(edge);
                let below = (at(x, whites) - at(x - h, whites)) / h;
                let above = (at(x + h, whites) - at(x, whites)) / h;
                let ratio = above / below;
                eprintln!(
                    "whites {whites}, the roll's edge {edge:+.3}: slopes {below:.4} {above:.4}, ratio {ratio:.4}"
                );
                most = most.max(ratio.max(1.0 / ratio));
            }
        }
        assert!(most < 1.03, "a kink: {most}");
        // Whites through zero, at lights from under the knee to over the
        // reach.
        for stops in [
            DISPLAY_WHITE_STOPS - 0.5,
            DISPLAY_WHITE_STOPS,
            DISPLAY_WHITE_STOPS + 1.0,
        ] {
            let hw = 1e-3f32;
            let below = (at(stops, 0.0) - at(stops, -hw)) / hw;
            let above = (at(stops, hw) - at(stops, 0.0)) / hw;
            eprintln!("Whites through zero at {stops}: slopes {below:.4} {above:.4}");
            assert!(
                (below - above).abs() < 0.02 * below.abs().max(0.1),
                "{stops}: {below} {above}"
            );
        }
    }

    #[test]
    fn whites_zero_and_up_is_the_white_point_alone_to_the_bit() {
        // No roll at zero and up: every pixel, under white to far over
        // it, saturated or not, on every frame and corner, is the white
        // point's alone, to the bit.
        for frame in whites_frames() {
            for (h, m, s) in shift_corners() {
                for whites in [0.0f32, 0.25, 1.0, 2.0, 3.0] {
                    let t = Tone {
                        highlights: h,
                        midtones: m,
                        shadows: s,
                        whites,
                        ..Tone::default()
                    };
                    for color in WHITES_COLORS {
                        for i in 0..=60 {
                            let x = -4.0 + i as f32 * 0.2;
                            for g in [None, Some(x - 1.0), Some(x + 1.0)] {
                                let a = shape_on(frame, &t, colored(color, x), g);
                                let b = shape_on_with(frame, &t, colored(color, x), g, false);
                                assert!(
                                    (0..3).all(|k| a[k].to_bits() == b[k].to_bits()),
                                    "{frame:?} {t:?} {color:?} {x} {g:?}: {a:?} {b:?}"
                                );
                            }
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn what_lands_under_the_rolls_band_is_the_white_points_to_the_bit() {
        // Whites down: a pixel whose brightest channel the white point
        // lands more than the softness under the knee is its alone, to
        // the bit; over it, the roll takes something and never adds.
        let w = greycard_edit::auto::WHITES_ROLL_SOFT;
        let (mut under, mut over) = (0, 0);
        for frame in whites_frames() {
            for (h, m, sh) in shift_corners() {
                for whites in [-0.1f32, -0.5, -1.0, -2.0, -3.5, -5.0] {
                    let down = -whites.max(WHITES_RANGE.0);
                    let knee = greycard_edit::auto::whites_roll_knee(down);
                    let t = Tone {
                        highlights: h,
                        midtones: m,
                        shadows: sh,
                        whites,
                        ..Tone::default()
                    };
                    for color in WHITES_COLORS {
                        for i in 0..=60 {
                            let x = -4.0 + i as f32 * 0.2;
                            for g in [None, Some(x - 1.0), Some(x + 1.0)] {
                                let a = shape_on(frame, &t, colored(color, x), g);
                                let b = shape_on_with(frame, &t, colored(color, x), g, false);
                                let n = b[0].max(b[1]).max(b[2]);
                                let at = (n.max(1e-12) / MID_GREY).log2() - DISPLAY_WHITE_STOPS;
                                if at < knee - w - 1e-4 {
                                    under += 1;
                                    assert!(
                                        (0..3).all(|k| a[k].to_bits() == b[k].to_bits()),
                                        "{frame:?} {t:?} {color:?} {x} {g:?} at {at}: {a:?} {b:?}"
                                    );
                                } else {
                                    over += 1;
                                    assert!((0..3).all(|k| a[k] <= b[k]), "{a:?} {b:?}");
                                }
                            }
                        }
                    }
                }
            }
        }
        assert!(under > 1000 && over > 1000, "{under} {over}");
    }

    #[test]
    fn the_roll_holds_the_hue_and_never_brightens_a_color() {
        // One gain on all three channels: a saturated color keeps the
        // white point's channel ratios to a part in a hundred thousand;
        // and more whites down never brightens a channel.
        let span = typical();
        for color in WHITES_COLORS {
            for i in 0..=100 {
                let x = -1.0 + i as f32 * 0.07;
                let mut last = [f32::MAX; 3];
                for k in 0..=70 {
                    let whites = -(k as f32) * 0.05;
                    let t = Tone {
                        whites,
                        ..Tone::default()
                    };
                    let a = shape_rolled(
                        colored(color, x),
                        &t,
                        None,
                        span,
                        None,
                        DISPLAY_WHITE_STOPS,
                        true,
                    );
                    let b = shape_rolled(
                        colored(color, x),
                        &t,
                        None,
                        span,
                        None,
                        DISPLAY_WHITE_STOPS,
                        false,
                    );
                    for c in 0..3 {
                        let (ra, rb) = (
                            a[c] / a[0].max(a[1]).max(a[2]),
                            b[c] / b[0].max(b[1]).max(b[2]),
                        );
                        assert!(
                            (ra - rb).abs() < 1e-5,
                            "{color:?} {x} {whites}: {a:?} {b:?}"
                        );
                        assert!(a[c] <= last[c] * (1.0 + 1e-5), "{color:?} {x} {whites}");
                    }
                    last = a;
                }
            }
        }
    }

    #[test]
    fn a_sample_not_finite_finishes_as_it_is_let_in() {
        // A NaN finishes as zero and an infinity, or a channel past a
        // half float's largest, as that largest, on both curves: what
        // the shader reads of them from its texture. An infinity
        // finished black on the CPU before (inf less inf in the shifts'
        // gain), where the GPU, given the half float's largest, drew it
        // white.
        let to_out = crate::export::Space::Srgb.matrix();
        let limit = greycard_core::image::SAMPLE_LIMIT;
        for curve in greycard_edit::DisplayCurve::ALL {
            let edit = Edit {
                display_curve: curve,
                ..Default::default()
            };
            let b = Baked::global(&edit, Source::SCENE);
            let f = |px: [f32; 3]| finish_pixel(px, &b, &[], &to_out);
            for (odd, admitted) in [
                ([f32::NAN, 0.12, 0.3], [0.0, 0.12, 0.3]),
                ([f32::INFINITY, 0.12, 0.3], [limit, 0.12, 0.3]),
                ([f32::NEG_INFINITY, 0.12, 0.3], [-limit, 0.12, 0.3]),
                ([1e9, 1e9, 1e9], [limit; 3]),
            ] {
                let (o, a) = (f(odd), f(admitted));
                assert!(o.iter().all(|v| v.is_finite()), "{curve:?} {odd:?}: {o:?}");
                assert_eq!(o, a, "{curve:?} {odd:?}");
            }
            let white = f([f32::INFINITY; 3]);
            assert!(
                white.iter().all(|v| *v > 1.0 - 1e-4),
                "{curve:?}: {white:?}"
            );
        }
    }

    #[test]
    fn more_whites_down_never_brightens_a_channel_of_any_color_before_the_gamut() {
        // A grid of the working space's colors, saturated ones past
        // sRGB among them, from three stops under grey to six over,
        // its region a stop either side or none: as the whites goes a
        // step further down, no channel of the display-referred picture
        // rises, on either curve. After it, the gamut op (its rail at
        // sRGB's top runs for every output) and AgX's rail can raise a
        // channel as a far-out color darkens, as much under Exposure
        // down as under Whites down: that is the output's, not the
        // whites'. The slack is float rounding, a hundredth of a level
        // of 65,535 (AgX's hue blend per channel).
        const UP: f32 = 2e-7;
        let n = 5;
        for curve in greycard_edit::DisplayCurve::ALL {
            let steps: Vec<Baked> = (0..=14)
                .map(|k| {
                    let mut edit = Edit {
                        display_curve: curve,
                        ..Default::default()
                    };
                    edit.light.tone.whites = -(k as f32) * 0.25;
                    Baked::global(&edit, Source::SCENE)
                })
                .collect();
            for i in 0..(n + 1) * (n + 1) * (n + 1) {
                let color = [i % (n + 1), i / (n + 1) % (n + 1), i / (n + 1) / (n + 1)]
                    .map(|v| v as f32 / n as f32);
                if color.iter().all(|v| *v == 0.0) {
                    continue;
                }
                for s in 0..=18 {
                    let x = -3.0 + s as f32 * 0.5;
                    let px = colored(color, x - 0.8);
                    for g in [None, Some(x - 1.0), Some(x + 1.0)] {
                        let guide = g.map(|g| (g - 0.8, FRAME_TYPICAL));
                        let mut last = [f32::MAX; 3];
                        for b in &steps {
                            let d = finish_pixel_display(px, b, &[], 0.0, None, guide, None, None);
                            for k in 0..3 {
                                assert!(
                                    d[k] <= last[k] + UP,
                                    "{curve:?} {color:?} at {x}, region {g:?}, whites {}: \
                                     {d:?} after {last:?}",
                                    b.light.tone.whites
                                );
                            }
                            last = d;
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn more_whites_down_never_brightens_a_pixel_through_the_finish() {
        // The whole finish, display curve and all, both curves, plane on
        // and off: a grey and a warm pixel from four stops under grey to
        // six over, its region two stops either side, never encodes
        // brighter as the whites goes a step further down, on plain
        // frames and merges, at every corner of the shifts.
        let to_out = crate::export::Space::Srgb.matrix();
        for (headroom, range) in [
            (0.0f32, [-1.7f32, 1.1f32]),
            (0.0, [1.0, 4.5]),
            (2.0, [-1.0, 6.5]),
            (4.0, [1.0, 5.5]),
        ] {
            let source = Source::Scene(Baseline::DEFAULT.with_headroom(headroom));
            for curve in greycard_edit::DisplayCurve::ALL {
                for (h, m, s) in shift_corners() {
                    let baked: Vec<Baked> = (0..=14)
                        .map(|k| {
                            let mut edit = greycard_edit::Edit {
                                display_curve: curve,
                                ..Default::default()
                            };
                            edit.light.tone = Tone {
                                highlights: h,
                                midtones: m,
                                shadows: s,
                                whites: -(k as f32) * 0.25,
                                ..Tone::default()
                            };
                            Baked::global(&edit, source)
                        })
                        .collect();
                    for i in 0..=20 {
                        let x = -4.0 + i as f32 * 0.5;
                        for tint in [[1.0f32, 1.0, 1.0], [1.0, 0.7, 0.4]] {
                            let px = grey_at(x - 0.8);
                            let px = [px[0] * tint[0], px[1] * tint[1], px[2] * tint[2]];
                            for g in [None, Some(x - 2.0), Some(x), Some(x + 2.0)] {
                                let guide = g.map(|g| (g - 0.8, range));
                                let mut last = [f32::MAX; 3];
                                for b in &baked {
                                    let o = finish_pixel_with(
                                        px,
                                        b,
                                        &[],
                                        0.0,
                                        None,
                                        None,
                                        guide,
                                        None,
                                        None,
                                        &to_out,
                                    );
                                    for k in 0..3 {
                                        assert!(
                                            o[k] <= last[k] + 1e-5,
                                            "{range:?} {headroom} {curve:?} ({h}, {m}, {s}) \
                                             whites {}: pixel {x} region {g:?}: {} after {}",
                                            b.light.tone.whites,
                                            o[k],
                                            last[k]
                                        );
                                    }
                                    last = o;
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn more_whites_down_never_brightens_under_blacks_contrast_exposure_or_a_mask() {
        // The same through the finish with Blacks crushing and lifting,
        // Contrast either way, the exposure either way, and the whites
        // carried by a mask over a picture at zero and at plus one: a
        // pixel never encodes brighter as the whites goes further down,
        // but by UP: a channel of a color the
        // gamut op brings in (its edge held to the chord by the spring)
        // may rise by a hundredth of a level of 255 as the color
        // darkens (an orange light, 5.8e-5 measured).
        const UP: f32 = 1e-4;
        let to_out = crate::export::Space::Srgb.matrix();
        for (headroom, range) in [(0.0f32, [-1.7f32, 1.1f32]), (2.0, [-1.0, 6.5])] {
            let source = Source::Scene(Baseline::DEFAULT.with_headroom(headroom));
            for curve in greycard_edit::DisplayCurve::ALL {
                for (blacks, contrast, exposure) in [
                    (-0.2f32, 1.0f32, 0.0f32),
                    (0.2, 1.0, 0.0),
                    (0.0, 0.7, 0.0),
                    (0.0, 1.4, 0.0),
                    (0.0, 1.0, -1.5),
                    (0.0, 1.0, 1.5),
                ] {
                    for by_mask in [None, Some(0.0f32), Some(1.0)] {
                        let baked: Vec<(Baked, Option<Baked>)> = (0..=12)
                            .map(|k| {
                                let whites = -(k as f32) * 0.25;
                                let mut edit = greycard_edit::Edit {
                                    display_curve: curve,
                                    ..Default::default()
                                };
                                edit.light.exposure = exposure;
                                edit.light.tone = Tone {
                                    blacks,
                                    contrast,
                                    whites: by_mask.unwrap_or(whites),
                                    highlights: -1.0,
                                    ..Tone::default()
                                };
                                let mask = by_mask.map(|_| {
                                    let mut look = greycard_edit::Look::default();
                                    look.light.tone.whites = whites;
                                    Baked::of(&look)
                                });
                                (Baked::global(&edit, source), mask)
                            })
                            .collect();
                        for i in 0..=24 {
                            let x = -4.0 + i as f32 * 0.5;
                            for tint in [[1.0f32, 1.0, 1.0], [1.0, 0.3, 0.1]] {
                                let px = grey_at(x - 0.8);
                                let px = [px[0] * tint[0], px[1] * tint[1], px[2] * tint[2]];
                                for g in [None, Some(x - 1.0), Some(x + 1.0)] {
                                    let guide = g.map(|g| (g - 0.8, range));
                                    let mut last = [f32::MAX; 3];
                                    for (b, mask) in &baked {
                                        let locals: Vec<(&Baked, f32)> =
                                            mask.iter().map(|m| (m, 1.0)).collect();
                                        let o = finish_pixel_with(
                                            px, b, &locals, 0.0, None, None, guide, None, None,
                                            &to_out,
                                        );
                                        for k in 0..3 {
                                            assert!(
                                                o[k] <= last[k] + UP,
                                                "{range:?} {curve:?} {blacks} {contrast} {exposure} \
                                                 mask {by_mask:?}: pixel {x} region {g:?}: {} after {}",
                                                o[k],
                                                last[k]
                                            );
                                        }
                                        last = o;
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn a_masks_whites_down_rolls_as_the_pictures_does() {
        // A mask at full weight carrying Whites -1 over a picture at zero
        // renders what the picture at -1 does, over white and under it.
        let to_out = crate::export::Space::Srgb.matrix();
        let mut edit = Edit::default();
        let plain = Baked::global(&edit, Source::SCENE);
        edit.light.tone.whites = -1.0;
        let down = Baked::global(&edit, Source::SCENE);
        let mut look = greycard_edit::Look::default();
        look.light.tone.whites = -1.0;
        let mask = Baked::of(&look);
        for color in WHITES_COLORS {
            for i in 0..=40 {
                let x = -2.0 + i as f32 * 0.2;
                let px = colored(color, x);
                let a = finish_pixel_with(
                    px,
                    &plain,
                    &[(&mask, 1.0)],
                    0.0,
                    None,
                    None,
                    None,
                    None,
                    None,
                    &to_out,
                );
                let b =
                    finish_pixel_with(px, &down, &[], 0.0, None, None, None, None, None, &to_out);
                for k in 0..3 {
                    assert!((a[k] - b[k]).abs() < 1e-5, "{color:?} {x}: {a:?} {b:?}");
                }
            }
        }
    }

    /// Lights over white through the shape: they come under display
    /// white in order up to the reach, which is Auto's model of it
    /// (`auto::whites_lands`) to a thousandth of a stop; the white point
    /// alone brings only the stops Whites names.
    #[test]
    fn lights_come_under_white_in_order_to_the_reach() {
        let span = typical();
        let f = whites_pivot(span);
        let white = DISPLAY_WHITE_STOPS;
        for (whites, least) in [(-0.5f32, 0.9f32), (-1.0, 2.0), (-2.0, 4.85)] {
            let t = Tone {
                whites,
                ..Tone::default()
            };
            let lands = |x: f32, roll: bool| {
                (shape_rolled(grey_at(x), &t, None, span, None, white, roll)[1] / MID_GREY).log2()
                    - white
            };
            let mut last = f32::MIN;
            let mut reach = 0.0f32;
            for i in 0..=600 {
                let over = i as f32 * 0.01;
                let o = lands(white + over, true);
                assert!(o > last, "{whites} {over}: {o} after {last}");
                last = o;
                if o <= 0.0 {
                    reach = over;
                }
                // Auto reads stops before the baseline.
                let model = greycard_edit::auto::whites_lands(
                    white + over - BASELINE_EXPOSURE,
                    whites,
                    f - BASELINE_EXPOSURE,
                );
                assert!(
                    (o - model).abs() < 1e-3,
                    "{whites} {over}: {o} against {model}"
                );
            }
            let alone = (0..=600)
                .map(|i| i as f32 * 0.01)
                .filter(|&over| lands(white + over, false) <= 0.0)
                .fold(0.0f32, f32::max);
            eprintln!(
                "whites {whites}: under white to {reach} over it, the white point alone to {alone}"
            );
            assert!(reach >= least, "{whites}: {reach}");
            assert!((alone + whites).abs() < 0.02, "{whites}: {alone}");
            // A saturated light is rolled by its brightest channel: what
            // the white point leaves of it within the reach comes under
            // white, its channels in order.
            let reach_after = greycard_edit::auto::whites_roll_reach(-whites);
            for color in WHITES_COLORS {
                for i in 0..=80 {
                    let x = white - 2.0 + i as f32 * 0.1;
                    let px = colored(color, x);
                    let pointed = shape_rolled(px, &t, None, span, None, white, false);
                    let n = pointed[0].max(pointed[1]).max(pointed[2]);
                    let at = (n / MID_GREY).log2() - white;
                    let o = shape_rolled(px, &t, None, span, None, white, true);
                    let m = (o[0].max(o[1]).max(o[2]) / MID_GREY).log2() - white;
                    if at <= reach_after - greycard_edit::auto::WHITES_ROLL_SOFT {
                        assert!(m <= 1e-5, "{whites} {color:?} {x}: {at} lands at {m}");
                    }
                }
            }
        }
    }

    /// Texture through the finish: a textured patch the white point lands
    /// under the roll's band keeps the white point's spread exactly; one
    /// over white past what the white point alone brings under it, which
    /// that clips flat, gains spread up to the roll's reach: a little,
    /// at the roll's slope and the display curve's shoulder.
    #[test]
    fn a_textured_patch_keeps_its_spread_under_white_and_gains_it_over() {
        let span = typical();
        let white = White::of(Source::SCENE, &Light::default());
        let spread = |x: f32, whites: f32, roll: bool| {
            let t = Tone {
                whites,
                ..Tone::default()
            };
            let v: Vec<f32> = (-5..=5)
                .map(|d| {
                    let px = grey_at(x + d as f32 * 0.02);
                    let shaped = shape_rolled(px, &t, Some(x), span, None, white.stops, roll);
                    encode(
                        Source::SCENE.curve_at(shaped, DisplayCurve::Channels, &white)[1]
                            .clamp(0.0, 1.0),
                    )
                })
                .collect();
            let m = v.iter().sum::<f32>() / v.len() as f32;
            (v.iter().map(|a| (a - m) * (a - m)).sum::<f32>() / v.len() as f32).sqrt()
        };
        for whites in [-1.0f32, -2.0] {
            for under in [-3.0f32, -2.0, -1.5] {
                let x = white.stops + under;
                assert_eq!(
                    spread(x, whites, true),
                    spread(x, whites, false),
                    "{whites} {under}"
                );
            }
            let t = Tone {
                whites,
                ..Tone::default()
            };
            let lands = |over: f32| {
                let px = grey_at(white.stops + over);
                (shape_at(px, &t, None, span, None, white.stops)[1] / MID_GREY).log2() - white.stops
            };
            let reach = (0..=600)
                .map(|i| i as f32 * 0.01)
                .filter(|&over| lands(over) <= 0.0)
                .fold(0.0f32, f32::max);
            let mut gained = 0;
            for over in [1.25f32, 1.5, 2.0, 3.0, 4.0] {
                if over <= -whites + 0.15 || over >= reach - 0.15 {
                    continue;
                }
                let x = white.stops + over;
                let (rolled, alone) = (spread(x, whites, true), spread(x, whites, false));
                eprintln!(
                    "whites {whites}, a patch {over} over white: spread {rolled} against {alone}"
                );
                assert_eq!(
                    alone, 0.0,
                    "{whites} {over}: the white point alone clips it"
                );
                assert!(rolled > 1e-4, "{whites} {over}: {rolled}");
                gained += 1;
            }
            assert!(gained >= 1, "{whites}: reach {reach}");
        }
    }

    /// A merge's region as the whites and the exposure move it, the
    /// exposure across where its top comes under white: no step.
    #[test]
    fn a_merge_never_steps_as_the_whites_and_the_exposure_cross_its_white() {
        let white = DISPLAY_WHITE_STOPS;
        let range = [white - 3.0, white + 4.0];
        let headroom = 2.0;
        let tone = |whites: f32| Tone {
            highlights: -2.0,
            whites,
            ..Tone::default()
        };
        let out = |exposure: f32, whites: f32| {
            let span = highlights_span(range, exposure, 1.0);
            let kept = Kept::of(range, exposure, 1.0, headroom, white);
            let g = 3.77 + exposure;
            shape_at(grey_at(g), &tone(whites), Some(g), span, kept, white)[1]
                .max(1e-9)
                .log2()
        };
        for exposure in [-1.0f32, -0.3, 0.0, 0.6] {
            let mut last = out(exposure, 0.0);
            for i in 1..=5000 {
                let w = -(i as f32) * 1e-3;
                let o = out(exposure, w);
                assert!(
                    o - last < 1e-5 && last - o < 0.01,
                    "{exposure} {w}: {last} to {o}"
                );
                last = o;
            }
        }
        for whites in [0.0f32, -0.5, -1.0, -1.86, -2.0, -3.0] {
            let mut last = out(-3.0, whites);
            for i in 1..=6000 {
                let e = -3.0 + i as f32 * 1e-3;
                let o = out(e, whites);
                assert!(
                    o - last > -0.01 && o - last < 0.01,
                    "{whites} {e}: {last} to {o}"
                );
                last = o;
            }
        }
    }

    /// The droppers read a pixel by its own luminance, as a render with
    /// no plane does: on a flat region, where the plane reads the same,
    /// what they read is what the render shows, with the whites down
    /// after Highlights, Midtones, and Shadows and either alone.
    #[test]
    fn the_dropper_reads_what_the_render_shows_on_a_flat_region() {
        let m = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
        for (h, mid, sh, wh) in [
            (-2.0f32, 0.0f32, 0.0f32, -2.0f32),
            (-1.0, 0.0, 0.0, -1.0),
            (0.0, 2.0, 0.0, -2.0),
            (0.0, 0.0, 1.0, -0.5),
            (0.0, 0.0, 0.0, -1.0),
            (-2.0, 0.0, 0.0, 0.0),
        ] {
            let mut edit = Edit::default();
            edit.light.tone = Tone {
                highlights: h,
                midtones: mid,
                shadows: sh,
                whites: wh,
                ..Tone::default()
            };
            let global = Baked::global(&edit, Source::SCENE);
            for i in 0..=48 {
                let stops = -5.0 + i as f32 * 0.25;
                let px = [MID_GREY * 2f32.powf(stops); 3];
                let picked = pick(
                    px,
                    &global.light,
                    &global.mixer,
                    &global.color,
                    &global.bw,
                    &global.tint,
                    &global.curves,
                    Source::SCENE,
                    DisplayCurve::Channels,
                    None,
                    FRAME_TYPICAL,
                );
                let planed = finish_pixel_with(
                    px,
                    &global,
                    &[],
                    0.0,
                    None,
                    None,
                    Some((stops, FRAME_TYPICAL)),
                    None,
                    None,
                    &m,
                );
                for k in 0..3 {
                    assert!(
                        (picked.encoded[k] - planed[k]).abs() < 1e-4,
                        "({h}, {mid}, {sh}, {wh}) at {stops}: {picked:?} {planed:?}"
                    );
                }
            }
        }
    }
}

/// What the shipped presets do to a picture, measured on the render
/// rather than read off the sliders.
///
/// A preset is a set of numbers whose effect is not the sum of their
/// signs: a desaturation before the tone curve fights a contrast
/// after it, and a grading wheel puts chroma into neutrals that had
/// none. Both went wrong once — a preset we shipped before these
/// raised mean saturation and took half a frame to pure black — so
/// what is asserted here is what came out the other end.
#[cfg(test)]
mod shipped_presets {
    use super::*;
    use greycard_edit::preset::{Preset, SHIPPED};

    /// Sixteen hues covering the cube's corners and edges, plus a
    /// neutral, each at full brightness in encoded sRGB. Scaled to a
    /// luminance below, they are the colors the frame is made of.
    const HUES: [[f32; 3]; 16] = [
        [1.0, 1.0, 1.0],
        [1.0, 0.0, 0.0],
        [1.0, 0.5, 0.0],
        [1.0, 1.0, 0.0],
        [0.5, 1.0, 0.0],
        [0.0, 1.0, 0.0],
        [0.0, 1.0, 0.5],
        [0.0, 1.0, 1.0],
        [0.0, 0.5, 1.0],
        [0.0, 0.0, 1.0],
        [0.5, 0.0, 1.0],
        [1.0, 0.0, 1.0],
        [1.0, 0.0, 0.5],
        [0.9, 0.7, 0.6],
        [0.6, 0.7, 0.9],
        [0.8, 0.8, 0.75],
    ];

    /// A synthetic frame with a photograph's tone distribution.
    ///
    /// How far out toward [`HUES`] a pixel sits. Weighted low, as a
    /// photograph is: most of a frame is not near the gamut's edge,
    /// and a grading wheel's tint shows on the pale part of it, not
    /// on the saturated part.
    const CHROMAS: [f32; 4] = [0.0, 0.15, 0.4, 0.9];

    /// A synthetic frame with a photograph's distribution.
    ///
    /// Sixty-four levels spread evenly over nine stops, from seven
    /// below mid grey to two above — even on a log axis, which is
    /// roughly what a real histogram looks like — at each of [`HUES`]
    /// and each of [`CHROMAS`], the chroma mixed in about the pixel's
    /// own luminance so the tone ladder stays exact.
    ///
    /// Both halves of the spread earn their place. A uniform grid of
    /// the encoded cube, which this was at first, has only a ninth of
    /// its pixels in the deep shadows and let a black point that
    /// crushed half of a real frame through unnoticed; and without
    /// the pale colors, a grading wheel strong enough to raise the
    /// mean saturation of a real frame by a third did not move this
    /// one at all.
    fn a_frame() -> WorkingImage {
        let (tones, wide) = (64usize, HUES.len() * CHROMAS.len());
        let mut image = WorkingImage::new(wide, tones);
        let mut px = image.data.as_chunks_mut::<3>().0.iter_mut();
        for t in 0..tones {
            let stops = -7.0 + 9.0 * t as f32 / (tones - 1) as f32;
            let want = MID_GREY * 2f32.powf(stops);
            for hue in HUES {
                let linear = hue.map(decode);
                let y = LUMA[0] * linear[0] + LUMA[1] * linear[1] + LUMA[2] * linear[2];
                for c in CHROMAS {
                    // Toward grey about the color's own luminance, so
                    // the gain below is the same whatever the chroma.
                    let toned = linear.map(|v| (y + c * (v - y)) * want / y.max(1e-6));
                    *px.next().unwrap() = toned;
                }
            }
        }
        image
    }

    fn render(edit: &Edit) -> Vec<u8> {
        finish_with(
            &a_frame(),
            None,
            &Baked::global(edit, Source::SCENE),
            &[],
            |_, _| (0.0, 0.0),
            |_, _| (0.0, None),
            None,
            None,
            None,
            &crate::export::Space::Srgb.matrix(),
            |v| (v * 255.0).round() as u8,
        )
    }

    /// Mean saturation as a viewer reads it: `(max - min) / max` per
    /// pixel, which a change of brightness alone does not move.
    fn mean_saturation(out: &[u8]) -> f32 {
        let px = out.as_chunks::<3>().0;
        let sum: f32 = px
            .iter()
            .map(|p| {
                let hi = *p.iter().max().unwrap() as f32;
                let lo = *p.iter().min().unwrap() as f32;
                if hi <= 0.0 { 0.0 } else { (hi - lo) / hi }
            })
            .sum();
        sum / px.len() as f32
    }

    /// The fraction of pixels with nothing left in any channel.
    fn black_fraction(out: &[u8]) -> f32 {
        let px = out.as_chunks::<3>().0;
        px.iter().filter(|p| p.iter().all(|&v| v == 0)).count() as f32 / px.len() as f32
    }

    /// The shipped presets whose look is hard blacks, and the most of
    /// this frame each may take to black: what it took when we took it
    /// in, and about a hundredth over.
    const DEEP: [(&str, f32); 10] = [
        ("reportage-push", 0.26),
        ("silver-noir", 0.22),
        ("low-key-studio", 0.22),
        ("editorial-contrast", 0.205),
        ("slide-pushed", 0.19),
        ("slide-vivid", 0.185),
        ("direct-flash-look", 0.155),
        ("bleach-bypass", 0.14),
        ("slide-warm", 0.125),
        ("cross-processed-negative", 0.115),
    ];

    /// Those in black and white outside its group.
    const MONO: [&str; 4] = ["silver-noir", "duotone-amber", "duotone-teal", "solarized"];

    #[test]
    fn the_shipped_presets_do_what_their_names_say() {
        let bare = render(&Edit::default());
        let mut mono = 0;
        assert_eq!(
            black_fraction(&bare),
            0.0,
            "the frame itself is not crushed"
        );

        for s in SHIPPED {
            let preset = Preset::from_json(s.text).expect("it reads");
            let out = render(&preset.applied(&Edit::default()));
            // A black point is a per-picture decision, so none of them
            // may crush the picture. The deep ones, whose look is hard
            // blacks, take the last stops of this frame's nine, each
            // to its own limit.
            let black = black_fraction(&out);
            let deep = DEEP.iter().find(|(stem, _)| *stem == s.stem);
            let most = deep.map_or(0.10, |(_, most)| *most);
            assert!(preset.edit.light.tone.blacks > -0.0301, "{}", s.stem);
            assert!(
                black < most,
                "{} took {:.1}% to black",
                s.stem,
                black * 100.0
            );
            // Black and white, where it is a look of it, and with no
            // toning over it, what is left is the rounding of a
            // neutral to eight bits.
            assert_eq!(
                preset.edit.bw.enabled,
                s.group == "Black and White" || MONO.contains(&s.stem),
                "{}",
                s.stem
            );
            let g = &preset.edit.grading;
            let toned = [g.shadows, g.midtones, g.highlights]
                .iter()
                .any(|w| w.saturation > 0.0);
            if preset.edit.bw.enabled && !toned {
                mono += 1;
                let left = mean_saturation(&out);
                assert!(left < 0.05, "{}: {left:.3}", s.stem);
            }
        }
        assert!(mono > 0);
    }

    /// A preset whose masks no model has made, laid on a picture and
    /// written: the masked adjustments change nothing, wherever the
    /// shape that is missing sits. The polarizers' glints, the
    /// highlights less the sky and the water, are the case that was
    /// wrong: with neither made they were the sky's highlights too.
    #[test]
    fn a_preset_whose_masks_are_not_made_draws_as_without_them() {
        let image = a_frame();
        let write = |edit: &Edit, learned: &Learned| {
            let settings = crate::export::Settings::default();
            let source = (image.width as u32, image.height as u32);
            let out = crate::export::render(
                &image,
                edit,
                &greycard_edit::NoStores,
                source,
                &settings,
                learned,
                f32::INFINITY,
                None,
                Source::SCENE,
                None,
                None,
            );
            match out.pixels {
                crate::export::Pixels::Eight(d) => d,
                _ => unreachable!("eight bit"),
            }
        };
        let mut masked = 0;
        for s in SHIPPED {
            let edit = Preset::from_json(s.text).unwrap().applied(&Edit::default());
            if edit.adjustments.is_empty() {
                continue;
            }
            masked += 1;
            let mut bare = edit.clone();
            bare.adjustments.clear();
            let bare = write(&bare, &Learned::new());
            assert!(write(&edit, &Learned::new()) == bare, "{}", s.stem);
            // Made, and found to hold no sky and no water: those masks
            // are empty and change nothing, and the glints, less
            // nothing, are every highlight.
            if s.stem.contains("polarizer") {
                let mut found = Learned::new();
                let none = Arc::new(Raster::new(image.height as f32 / image.width as f32));
                for a in &edit.adjustments {
                    for i in 0..a.mask.components.len() {
                        found.insert((a.id, i), none.clone());
                    }
                }
                let got = write(&edit, &found);
                assert!(got != bare, "{}: no glints", s.stem);
                let mut glints = edit.clone();
                glints.adjustments.retain(|a| a.name == "Polarizer glints");
                assert_eq!(glints.adjustments.len(), 1);
                assert!(got == write(&glints, &found), "{}", s.stem);
            }
        }
        assert_eq!(masked, 4);
    }
}

#[cfg(test)]
mod depth_tests {
    use super::*;
    use greycard_edit::mask::{Component, Shape};

    /// A map 4 texels wide, near on the left and far on the right, the
    /// last column the sky at exactly the top of the scale.
    fn map() -> Arc<Raster16> {
        let row = [0u16, 20000, 45000, 65535];
        Arc::new(Raster16::from_data(0.5, 4, [row, row].concat()))
    }

    fn local(shape: Shape) -> Local {
        let mut a = greycard_edit::Adjustment::default();
        a.mask.components = vec![Component {
            shape,
            ..Default::default()
        }];
        Local::of(&a, 1.0, vec![None], None)
    }

    /// The CPU reference of the op: a Depth shape's weight is its
    /// window over the frame's map at the point, read between texels;
    /// the map's ends are whole in a window to them; without the map
    /// the shape is nothing.
    #[test]
    fn a_depth_shape_weighs_its_window_over_the_map() {
        let near = local(Shape::Depth {
            near: 0.0,
            far: 0.35,
            near_feather: 0.0,
            far_feather: 0.0,
        });
        assert_eq!(near.weight(0.125, 0.125), 0.0, "no map, nothing");
        let near = near.with_depth(Some(&map()));
        assert_eq!(near.weight(0.125, 0.125), 1.0);
        assert_eq!(near.weight(0.375, 0.125), 1.0);
        assert_eq!(near.weight(0.625, 0.125), 0.0);
        let sky = local(Shape::Depth {
            near: 0.9,
            far: 1.0,
            near_feather: 0.0,
            far_feather: 0.0,
        })
        .with_depth(Some(&map()));
        assert_eq!(sky.weight(0.875, 0.125), 1.0);
        // Past the last texel's center, clamped: still the sky.
        assert_eq!(sky.weight(0.999, 0.249), 1.0);
        assert_eq!(sky.weight(0.625, 0.125), 0.0);
        // Halfway between two texels: their mean, through the window.
        let band = local(Shape::Depth {
            near: 0.55,
            far: 0.6,
            near_feather: 0.2,
            far_feather: 0.0,
        })
        .with_depth(Some(&map()));
        let mid = (20000.0 + 45000.0) / 2.0 / 65535.0;
        let want = window(mid, 0.55, 0.6, 0.2, 0.0);
        assert!(want > 0.1 && want < 0.9, "{want}");
        assert!((band.weight(0.5, 0.125) - want).abs() < 1e-5);
    }

    /// A sidecar an earlier build of the Depth mask wrote, at write
    /// floor 11 before Grain's Roughness took that level, opens here and
    /// its Depth shape draws over the map as one made now does.
    #[test]
    fn a_depth_mask_from_a_file_written_at_11_draws() {
        let text = r#"{"floors": {"read": 10, "write": 11}, "current": {"version": 10, "id": "b", "adjustments": [{"id": 1, "name": "Far", "mask": {"components": [{"shape": {"kind": "depth", "near": 0.6, "far": 1.0, "near_feather": 0.0, "far_feather": 0.0}}]}}]}}"#;
        let sidecar =
            greycard_edit::Sidecar::from_json(text, &greycard_edit::Edit::default()).unwrap();
        assert!(!sidecar.read_only());
        let a = &sidecar.current().adjustments[0];
        let far = Local::of(a, 1.0, vec![None], None).with_depth(Some(&map()));
        assert_eq!(far.weight(0.125, 0.125), 0.0, "near");
        assert_eq!(far.weight(0.625, 0.125), 1.0);
        assert_eq!(far.weight(0.875, 0.125), 1.0, "the sky");
    }

    /// Only a mask with a Depth shape switched on holds the map.
    #[test]
    fn only_a_depth_mask_holds_the_map() {
        let map = map();
        let other = local(Shape::LUMINANCE).with_depth(Some(&map));
        assert!(other.depth.is_none());
        let mut off = local(Shape::DEPTH);
        off.mask.components[0].enabled = false;
        assert!(off.with_depth(Some(&map)).depth.is_none());
        assert!(local(Shape::DEPTH).with_depth(Some(&map)).depth.is_some());
    }

    fn window(x: f32, low: f32, high: f32, lf: f32, hf: f32) -> f32 {
        greycard_edit::mask::open_window(x, low, high, lf, hf)
    }
}

#[cfg(test)]
mod bw_tests;
