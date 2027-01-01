//! Presets: a named part of an edit kept in a file of its own, to be
//! laid over any picture's edit.
//!
//! A preset says which [`Section`]s it carries and holds a whole
//! [`Edit`] with those sections set, the rest at their defaults; laid
//! over an edit, the carried sections replace the picture's and the
//! rest is left alone. The file is JSON, `.gcp` beside the sidecar's
//! `.gcd`, under the user's configuration directory; the edit inside
//! is migrated as a sidecar's is, so a preset outlives a schema.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::grading::Range;
use crate::migration::refused;
use crate::{Edit, Error, Result, VERSION, migrate};

mod shipped;
pub use shipped::{SHIPPED, SUPERSEDED, Shipped};

/// The parts of an edit a preset, a sync or a paste can carry. Not the
/// retouch, which is one picture's own, nor the geometry but for its
/// crop ([`Section::Crop`]), which goes from frame to frame and never
/// into a preset's file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Section {
    Light,
    /// The display curve, per channel or AgX: one switch for the whole
    /// rendering, shown under Light in the panel.
    DisplayCurve,
    /// The film simulation, in the display curve's place.
    Film,
    WhiteBalance,
    /// The film negative's conversion into a positive, after the
    /// lens and before the tone tools.
    Negative,
    Noise,
    /// The Detail section: Texture, Clarity, Structure, and Dehaze.
    Detail,
    Sharpen,
    /// The unsharp mask on the finished picture.
    OutputSharpen,
    Curves,
    Mixer,
    Color,
    #[serde(rename = "black-and-white")]
    BlackWhite,
    Grading,
    Tint,
    /// The look table the picture finishes through.
    Look,
    Lens,
    Vignette,
    Grain,
    /// The effects, each a section of its own: a lens's glow, a film's
    /// halation, and a mist filter's diffusion.
    Bloom,
    Halation,
    Diffusion,
    /// The lens blur, but its Focus, which is the frame's own.
    LensBlur,
    /// The demosaic and the learned highlight fill: the raw's own
    /// reconstruction, both in camera space before the look.
    Demosaic,
    /// The camera profile the develop starts from.
    Camera,
    /// The crop: its rectangle, the aspect it keeps and which way up,
    /// and the straighten angle it was drawn level by. Not the quarter
    /// turns, the mirror, or the keystone, which say how one frame
    /// stands and was shot. A sync or a paste carries it, fitted to
    /// each frame (`Geometry::crop_laid`); a preset never does.
    Crop,
    Adjustments,
}

impl Section {
    /// In the panel's order.
    pub const ALL: &[Section] = &[
        Section::Look,
        Section::Negative,
        Section::WhiteBalance,
        Section::Light,
        Section::DisplayCurve,
        Section::Film,
        Section::Color,
        Section::Curves,
        Section::Mixer,
        Section::BlackWhite,
        Section::Grading,
        Section::Tint,
        Section::Noise,
        Section::Lens,
        Section::Detail,
        Section::Sharpen,
        Section::OutputSharpen,
        Section::Vignette,
        Section::Grain,
        Section::Bloom,
        Section::Halation,
        Section::Diffusion,
        Section::LensBlur,
        Section::Demosaic,
        Section::Camera,
        Section::Crop,
        Section::Adjustments,
    ];

    /// The serialized name.
    pub fn name(self) -> &'static str {
        match self {
            Section::Light => "light",
            Section::DisplayCurve => "display-curve",
            Section::Film => "film",
            Section::WhiteBalance => "white-balance",
            Section::Negative => "negative",
            Section::Noise => "noise",
            Section::Detail => "detail",
            Section::OutputSharpen => "output-sharpen",
            Section::Sharpen => "sharpen",
            Section::Curves => "curves",
            Section::Mixer => "mixer",
            Section::Color => "color",
            Section::BlackWhite => "black-and-white",
            Section::Grading => "grading",
            Section::Tint => "tint",
            Section::Look => "look",
            Section::Lens => "lens",
            Section::Vignette => "vignette",
            Section::Grain => "grain",
            Section::Bloom => "bloom",
            Section::Halation => "halation",
            Section::Diffusion => "diffusion",
            Section::LensBlur => "lens-blur",
            Section::Demosaic => "demosaic",
            Section::Camera => "camera",
            Section::Crop => "crop",
            Section::Adjustments => "adjustments",
        }
    }

    /// The panel's word for it.
    pub fn title(self) -> &'static str {
        match self {
            Section::Light => "Light",
            Section::DisplayCurve => "Display curve",
            Section::Film => "Film",
            Section::WhiteBalance => "White balance",
            Section::Negative => "Negative",
            Section::Noise => "Noise",
            Section::Detail => "Detail",
            Section::OutputSharpen => "Output sharpen",
            Section::Sharpen => "Sharpen",
            Section::Curves => "Curves",
            Section::Mixer => "Color mixer",
            Section::Color => "Color",
            Section::BlackWhite => "Black and white",
            Section::Grading => "Color grading",
            Section::Tint => "Color tint",
            Section::Look => "Look",
            Section::Lens => "Lens",
            Section::Vignette => "Vignette",
            Section::Grain => "Grain",
            Section::Bloom => "Bloom",
            Section::Halation => "Halation",
            Section::Diffusion => "Diffusion",
            Section::LensBlur => "Lens blur",
            Section::Demosaic => "Demosaic",
            Section::Camera => "Camera profile",
            Section::Crop => "Crop",
            Section::Adjustments => "Masks",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.iter().copied().find(|s| s.name() == name)
    }

    /// Whether a preset saved without a say carries it: the look and
    /// the finish, not what is one picture's own (its white, its lens,
    /// its demosaic, its crop) nor its masks. The Negative section is
    /// one picture's own too: the film base is one roll's, not a look
    /// to carry from picture to picture.
    pub fn by_default(self) -> bool {
        !matches!(
            self,
            Section::WhiteBalance
                | Section::Negative
                | Section::Lens
                | Section::Demosaic
                | Section::Camera
                | Section::Crop
                | Section::Adjustments
        )
    }

    /// Whether a preset's file may carry it at all: all but the crop,
    /// which is laid frame to frame, fitted to each frame's shape, and
    /// which a build before it would refuse the whole file over.
    pub fn in_presets(self) -> bool {
        self != Section::Crop
    }

    /// Whether a sync across a selection carries it unless told not
    /// to: all but the masks and the crop. A sync is between frames of
    /// one shoot, so the white, the lens, the demosaic and the camera
    /// profile that a preset leaves alone are what a sync is for; the
    /// masks are drawn on one picture's subject and land on nothing in
    /// the next, and a crop is one frame's far more often than a look
    /// is. The rest of the geometry and the retouch are not sections
    /// at all. A named camera profile is ticked but the editor lays it
    /// only on frames of the body it was made for (`panel::sync`).
    pub fn syncs_by_default(self) -> bool {
        !matches!(self, Section::Adjustments | Section::Crop)
    }

    /// Lay this section of `from` over `onto`.
    pub fn copy(self, from: &Edit, onto: &mut Edit) {
        match self {
            // Not the display curve's switch, which is a section of its
            // own: a sidecar leaves it out at its default, so a preset
            // of Light made before the switch and one made from a
            // picture per channel read alike, and carrying it with
            // Light would turn AgX off on every picture such a preset is
            // laid on.
            Section::Light => onto.light = from.light,
            Section::DisplayCurve => onto.display_curve = from.display_curve,
            // Whole: the stocks with the base recorded for them, so a
            // frame laid on prints as the one it came from.
            Section::Film => onto.film = from.film.clone(),
            Section::WhiteBalance => onto.white_balance = from.white_balance.clone(),
            // The whole conversion: base, base source, film type,
            // exposure, balance, and the black and white points.
            // Copying a base from a Portra roll onto an HP5 roll is
            // the user's choice at sync time, and the sync sheet
            // shows the section name so it can be unticked.
            Section::Negative => onto.negative = from.negative.clone(),
            // The profiled denoiser only: `learned` and
            // `learned_strength` are the file's own, defaulted from
            // its ISO (`Noise::blend_for_iso`), not a look to carry
            // from picture to picture, so a preset never touches them.
            Section::Noise => {
                onto.noise.enabled = from.noise.enabled;
                onto.noise.profiled = from.noise.profiled;
                onto.noise.strength = from.noise.strength;
            }
            Section::Detail => onto.detail = from.detail,
            Section::OutputSharpen => onto.output_sharpen = from.output_sharpen,
            Section::Sharpen => onto.sharpen = from.sharpen,
            Section::Curves => onto.curves = from.curves.clone(),
            Section::Mixer => onto.mixer = from.mixer,
            Section::Color => onto.color = from.color,
            Section::BlackWhite => onto.bw = from.bw,
            Section::Grading => onto.grading = from.grading,
            Section::Tint => onto.tint = from.tint,
            Section::Look => onto.look_lut = from.look_lut.clone(),
            // With the lens's squeeze, which the geometry holds since
            // that is where it acts.
            Section::Lens => {
                onto.lens = from.lens.clone();
                onto.geometry.desqueeze = from.geometry.desqueeze;
            }
            Section::Vignette => onto.vignette = from.vignette,
            Section::Grain => onto.grain = from.grain,
            Section::Bloom => onto.effects.bloom = from.effects.bloom,
            Section::Halation => onto.effects.halation = from.effects.halation,
            Section::Diffusion => onto.effects.diffusion = from.effects.diffusion,
            // The Focus goes back to Auto on the frame laid on: where
            // one picture's subject stands is not the next one's.
            Section::LensBlur => onto.lens_blur = from.lens_blur.carried(),
            Section::Demosaic => {
                onto.demosaic = from.demosaic;
                onto.hot_pixels = from.hot_pixels;
                onto.highlight_fill = from.highlight_fill.clone();
            }
            // A DCP lands with its look table (`Camera::take`).
            Section::Camera => onto.camera.take(&from.camera),
            // As it stands: a sync or a paste fits it to each frame
            // first (`Preset::crop_onto`).
            Section::Crop => {
                onto.geometry.crop = from.geometry.crop;
                onto.geometry.aspect = from.geometry.aspect;
                onto.geometry.portrait = from.geometry.portrait;
                onto.geometry.past_edge = from.geometry.past_edge;
                onto.geometry.fill_edge = from.geometry.fill_edge;
                onto.geometry.angle = from.geometry.angle;
            }
            Section::Adjustments => {
                // The preset's masks in place of the picture's, with
                // ids of their own.
                onto.adjustments = from
                    .adjustments
                    .iter()
                    .enumerate()
                    .map(|(i, a)| {
                        let mut copy = crate::Adjustment {
                            id: i as u64 + 1,
                            ..a.clone()
                        };
                        if let Some(brush) = &mut copy.quick_brush {
                            brush.fresh = false;
                        }
                        copy
                    })
                    .collect();
            }
        }
    }

    /// Whether this section reads the same in both edits.
    pub fn same(self, a: &Edit, b: &Edit) -> bool {
        match self {
            // Not the zero an older edit keeps, which no slider shows: a
            // preset whose sliders match reads as applied.
            Section::Light => {
                let (mut a, mut b) = (a.light, b.light);
                (a.baseline, b.baseline) = (None, None);
                a == b
            }
            Section::DisplayCurve => a.display_curve == b.display_curve,
            Section::Film => a.film == b.film,
            Section::WhiteBalance => a.white_balance == b.white_balance,
            Section::Negative => a.negative == b.negative,
            // As `copy`: the learned tier and its blend are not part
            // of what a preset carries or compares.
            Section::Noise => {
                a.noise.enabled == b.noise.enabled
                    && a.noise.profiled == b.noise.profiled
                    && a.noise.strength == b.noise.strength
            }
            Section::Detail => a.detail == b.detail,
            Section::OutputSharpen => a.output_sharpen == b.output_sharpen,
            Section::Sharpen => a.sharpen == b.sharpen,
            Section::Curves => a.curves == b.curves,
            Section::Mixer => a.mixer == b.mixer,
            Section::Color => a.color == b.color,
            Section::BlackWhite => a.bw == b.bw,
            Section::Grading => a.grading == b.grading,
            Section::Tint => a.tint == b.tint,
            Section::Look => a.look_lut == b.look_lut,
            Section::Lens => a.lens == b.lens && a.geometry.desqueeze == b.geometry.desqueeze,
            Section::Vignette => a.vignette == b.vignette,
            Section::Grain => a.grain == b.grain,
            Section::Bloom => a.effects.bloom == b.effects.bloom,
            Section::Halation => a.effects.halation == b.effects.halation,
            Section::Diffusion => a.effects.diffusion == b.effects.diffusion,
            // As `copy` lays it, the Focus each frame's own.
            Section::LensBlur => a.lens_blur.carried() == b.lens_blur.carried(),
            Section::Demosaic => {
                a.demosaic == b.demosaic
                    && a.hot_pixels == b.hot_pixels
                    && a.highlight_fill == b.highlight_fill
            }
            // As `copy` would lay it (`Camera::take`).
            Section::Camera => b.camera.has(&a.camera),
            Section::Crop => a.geometry.same_crop(&b.geometry),
            Section::Adjustments => a.adjustments == b.adjustments,
        }
    }
}

/// A part of a section: one slider, or the few settings that make one
/// control in the panel, to carry alone, the rest of its section left
/// as the picture has it. A section with one control has none and goes
/// whole. The section's own switch is not a part, nor is the rule that
/// links the grading's wheels: each goes only with the whole section,
/// so a part laid over a picture whose section is off is there, and
/// shows, once the section is on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Part {
    /// The film base and how it was got, alone: what Use this base
    /// for the roll carries.
    NegativeBase,
    NegativeKind,
    NegativeExposure,
    NegativeBalance,
    NegativePoints,
    LightExposure,
    LightContrast,
    LightHighlights,
    LightMidtones,
    LightShadows,
    LightWhites,
    LightBlacks,
    ColorVibrance,
    ColorSaturation,
    CurvesParametric,
    CurvesRgb,
    CurvesRed,
    CurvesGreen,
    CurvesBlue,
    CurvesRedGreen,
    CurvesBlueYellow,
    /// One hue band of the mixer, its hue, saturation and luminance
    /// together, in `mixer::Band::ALL`'s order.
    MixerRed,
    MixerOrange,
    MixerYellow,
    MixerGreen,
    MixerAqua,
    MixerBlue,
    MixerPurple,
    MixerMagenta,
    /// The eight bands' weights into the grey.
    BlackWhiteWeights,
    BlackWhiteStrength,
    GradingShadows,
    GradingMidtones,
    GradingHighlights,
    GradingBalance,
    /// The profile's switch, the lens it is of, and its distortion.
    LensProfile,
    /// The profile's vignetting.
    LensVignetting,
    /// The profile's lateral chromatic aberration, its switch.
    LensChromaticAberration,
    /// The lateral chromatic aberration set by hand: the red's and the
    /// blue's amounts, the two sliders under the profile's switches.
    LensManualChromaticAberration,
    /// The distortion set by hand.
    LensDistortion,
    LensScale,
    /// An anamorphic lens's squeeze undone (`Geometry::desqueeze`).
    LensDesqueeze,
    /// The defringe, its switch and its windows.
    LensDefringe,
    DetailTexture,
    DetailClarity,
    DetailStructure,
    DetailDehaze,
    /// The amount, and where it acts, which gives the amount its look.
    VignetteAmount,
    VignetteMidpoint,
    VignetteFeather,
    VignetteRoundness,
    VignetteCenter,
    GrainAmount,
    GrainSize,
    GrainRoughness,
    GrainKind,
}

/// The mixer's parts, band by band.
const MIXER_PARTS: [Part; crate::mixer::BANDS] = [
    Part::MixerRed,
    Part::MixerOrange,
    Part::MixerYellow,
    Part::MixerGreen,
    Part::MixerAqua,
    Part::MixerBlue,
    Part::MixerPurple,
    Part::MixerMagenta,
];

impl Part {
    /// Every part, in the panel's order: by section as
    /// [`Section::ALL`] has them, then down the section.
    pub const ALL: &[Part] = &[
        Part::NegativeBase,
        Part::NegativeKind,
        Part::NegativeExposure,
        Part::NegativeBalance,
        Part::NegativePoints,
        Part::LightExposure,
        Part::LightContrast,
        Part::LightHighlights,
        Part::LightMidtones,
        Part::LightShadows,
        Part::LightWhites,
        Part::LightBlacks,
        Part::ColorVibrance,
        Part::ColorSaturation,
        Part::CurvesParametric,
        Part::CurvesRgb,
        Part::CurvesRed,
        Part::CurvesGreen,
        Part::CurvesBlue,
        Part::CurvesRedGreen,
        Part::CurvesBlueYellow,
        Part::MixerRed,
        Part::MixerOrange,
        Part::MixerYellow,
        Part::MixerGreen,
        Part::MixerAqua,
        Part::MixerBlue,
        Part::MixerPurple,
        Part::MixerMagenta,
        Part::BlackWhiteWeights,
        Part::BlackWhiteStrength,
        Part::GradingShadows,
        Part::GradingMidtones,
        Part::GradingHighlights,
        Part::GradingBalance,
        Part::LensProfile,
        Part::LensVignetting,
        Part::LensChromaticAberration,
        Part::LensManualChromaticAberration,
        Part::LensDistortion,
        Part::LensScale,
        Part::LensDesqueeze,
        Part::LensDefringe,
        Part::DetailTexture,
        Part::DetailClarity,
        Part::DetailStructure,
        Part::DetailDehaze,
        Part::VignetteAmount,
        Part::VignetteMidpoint,
        Part::VignetteFeather,
        Part::VignetteRoundness,
        Part::VignetteCenter,
        Part::GrainAmount,
        Part::GrainSize,
        Part::GrainRoughness,
        Part::GrainKind,
    ];

    /// The section it is a part of.
    pub fn section(self) -> Section {
        use Part::*;
        match self {
            NegativeBase | NegativeKind | NegativeExposure | NegativeBalance | NegativePoints => {
                Section::Negative
            }
            LightExposure | LightContrast | LightHighlights | LightMidtones | LightShadows
            | LightWhites | LightBlacks => Section::Light,
            ColorVibrance | ColorSaturation => Section::Color,
            CurvesParametric | CurvesRgb | CurvesRed | CurvesGreen | CurvesBlue
            | CurvesRedGreen | CurvesBlueYellow => Section::Curves,
            MixerRed | MixerOrange | MixerYellow | MixerGreen | MixerAqua | MixerBlue
            | MixerPurple | MixerMagenta => Section::Mixer,
            BlackWhiteWeights | BlackWhiteStrength => Section::BlackWhite,
            GradingShadows | GradingMidtones | GradingHighlights | GradingBalance => {
                Section::Grading
            }
            LensProfile
            | LensVignetting
            | LensChromaticAberration
            | LensManualChromaticAberration
            | LensDistortion
            | LensScale
            | LensDesqueeze
            | LensDefringe => Section::Lens,
            DetailTexture | DetailClarity | DetailStructure | DetailDehaze => Section::Detail,
            VignetteAmount | VignetteMidpoint | VignetteFeather | VignetteRoundness
            | VignetteCenter => Section::Vignette,
            GrainAmount | GrainSize | GrainRoughness | GrainKind => Section::Grain,
        }
    }

    /// The serialized name: the section's, a dot, the part's.
    pub fn name(self) -> &'static str {
        use Part::*;
        match self {
            NegativeBase => "negative.base",
            NegativeKind => "negative.kind",
            NegativeExposure => "negative.exposure",
            NegativeBalance => "negative.balance",
            NegativePoints => "negative.points",
            LightExposure => "light.exposure",
            LightContrast => "light.contrast",
            LightHighlights => "light.highlights",
            LightMidtones => "light.midtones",
            LightShadows => "light.shadows",
            LightWhites => "light.whites",
            LightBlacks => "light.blacks",
            ColorVibrance => "color.vibrance",
            ColorSaturation => "color.saturation",
            CurvesParametric => "curves.parametric",
            CurvesRgb => "curves.rgb",
            CurvesRed => "curves.red",
            CurvesGreen => "curves.green",
            CurvesBlue => "curves.blue",
            CurvesRedGreen => "curves.red-green",
            CurvesBlueYellow => "curves.blue-yellow",
            MixerRed => "mixer.red",
            MixerOrange => "mixer.orange",
            MixerYellow => "mixer.yellow",
            MixerGreen => "mixer.green",
            MixerAqua => "mixer.aqua",
            MixerBlue => "mixer.blue",
            MixerPurple => "mixer.purple",
            MixerMagenta => "mixer.magenta",
            BlackWhiteWeights => "black-and-white.weights",
            BlackWhiteStrength => "black-and-white.strength",
            GradingShadows => "grading.shadows",
            GradingMidtones => "grading.midtones",
            GradingHighlights => "grading.highlights",
            GradingBalance => "grading.balance",
            LensProfile => "lens.profile",
            LensVignetting => "lens.vignetting",
            LensChromaticAberration => "lens.profile-chromatic-aberration",
            LensManualChromaticAberration => "lens.manual-chromatic-aberration",
            LensDistortion => "lens.distortion",
            LensScale => "lens.scale",
            LensDesqueeze => "lens.desqueeze",
            LensDefringe => "lens.defringe",
            DetailTexture => "detail.texture",
            DetailClarity => "detail.clarity",
            DetailStructure => "detail.structure",
            DetailDehaze => "detail.dehaze",
            VignetteAmount => "vignette.amount",
            VignetteMidpoint => "vignette.midpoint",
            VignetteFeather => "vignette.feather",
            VignetteRoundness => "vignette.roundness",
            VignetteCenter => "vignette.center",
            GrainAmount => "grain.amount",
            GrainSize => "grain.size",
            GrainRoughness => "grain.roughness",
            GrainKind => "grain.kind",
        }
    }

    /// The panel's word for it, under its section's.
    pub fn title(self) -> &'static str {
        use Part::*;
        match self {
            NegativeBase => "Film base",
            NegativeKind => "Film type",
            NegativeExposure => "Exposure",
            NegativeBalance => "Balance",
            NegativePoints => "Black and white points",
            LightExposure => "Exposure",
            LightContrast => "Contrast",
            LightHighlights => "Highlights",
            LightMidtones => "Midtones",
            LightShadows => "Shadows",
            LightWhites => "Whites",
            LightBlacks => "Blacks",
            ColorVibrance => "Vibrance",
            ColorSaturation => "Saturation",
            CurvesParametric => "Parametric",
            CurvesRgb => "RGB",
            CurvesRed => "Red",
            CurvesGreen => "Green",
            CurvesBlue => "Blue",
            CurvesRedGreen => "R/G",
            CurvesBlueYellow => "B/Y",
            MixerRed => "Red",
            MixerOrange => "Orange",
            MixerYellow => "Yellow",
            MixerGreen => "Green",
            MixerAqua => "Aqua",
            MixerBlue => "Blue",
            MixerPurple => "Purple",
            MixerMagenta => "Magenta",
            BlackWhiteWeights => "Weights",
            BlackWhiteStrength => "Strength",
            GradingShadows => "Shadows",
            GradingMidtones => "Midtones",
            GradingHighlights => "Highlights",
            GradingBalance => "Balance",
            LensProfile => "Profile",
            LensVignetting => "Vignetting",
            LensChromaticAberration => "Chromatic aberration",
            LensManualChromaticAberration => "Manual aberration",
            LensDistortion => "Manual distortion",
            LensScale => "Scale",
            LensDesqueeze => "Desqueeze",
            LensDefringe => "Defringe",
            DetailTexture => "Texture",
            DetailClarity => "Clarity",
            DetailStructure => crate::STRUCTURE,
            DetailDehaze => "Dehaze",
            VignetteAmount => "Amount",
            VignetteMidpoint => "Midpoint",
            VignetteFeather => "Feather",
            VignetteRoundness => "Roundness",
            VignetteCenter => "Center",
            GrainAmount => "Amount",
            GrainSize => "Size",
            GrainRoughness => "Roughness",
            GrainKind => "Type",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.iter().copied().find(|p| p.name() == name)
    }

    /// The parts a name in a preset's file stands for: its own, or for
    /// a name an older build wrote, what that name carried then.
    /// `lens.chromatic-aberration` was the profile's switch and the
    /// amounts set by hand together, before the two were parts of their
    /// own, and a preset saved then still carries both.
    pub fn from_file_name(name: &str) -> Vec<Self> {
        match name {
            "lens.chromatic-aberration" => vec![
                Part::LensChromaticAberration,
                Part::LensManualChromaticAberration,
            ],
            _ => Self::from_name(name).into_iter().collect(),
        }
    }

    /// Lay this part of `from` over `onto`, the rest of the section
    /// and its switch left as `onto` has them.
    pub fn copy(self, from: &Edit, onto: &mut Edit) {
        use Part::*;
        let (f, o) = (from, onto);
        if let Some(b) = MIXER_PARTS.iter().position(|&p| p == self) {
            o.mixer.hue[b] = f.mixer.hue[b];
            o.mixer.saturation[b] = f.mixer.saturation[b];
            o.mixer.luminance[b] = f.mixer.luminance[b];
            return;
        }
        match self {
            NegativeBase => {
                o.negative.base = f.negative.base;
                o.negative.base_source = f.negative.base_source;
            }
            NegativeKind => o.negative.film_type = f.negative.film_type,
            NegativeExposure => o.negative.exposure = f.negative.exposure,
            NegativeBalance => o.negative.balance = f.negative.balance,
            NegativePoints => {
                o.negative.black = f.negative.black;
                o.negative.white = f.negative.white;
                o.negative.auto_black_white = f.negative.auto_black_white;
                o.negative.black_white_linked = f.negative.black_white_linked;
            }
            // The zero the exposure was set against goes with it: none
            // from a preset, the source frame's from a paste or a sync
            // (`Preset::between_frames`).
            LightExposure => {
                o.light.exposure = f.light.exposure;
                o.light.baseline = f.light.baseline;
            }
            LightContrast => o.light.tone.contrast = f.light.tone.contrast,
            LightHighlights => o.light.tone.highlights = f.light.tone.highlights,
            LightMidtones => o.light.tone.midtones = f.light.tone.midtones,
            LightShadows => o.light.tone.shadows = f.light.tone.shadows,
            LightWhites => o.light.tone.whites = f.light.tone.whites,
            LightBlacks => o.light.tone.blacks = f.light.tone.blacks,
            ColorVibrance => o.color.vibrance = f.color.vibrance,
            ColorSaturation => o.color.saturation = f.color.saturation,
            CurvesParametric => o.curves.parametric = f.curves.parametric,
            CurvesRgb => o.curves.rgb = f.curves.rgb.clone(),
            CurvesRed => o.curves.red = f.curves.red.clone(),
            CurvesGreen => o.curves.green = f.curves.green.clone(),
            CurvesBlue => o.curves.blue = f.curves.blue.clone(),
            CurvesRedGreen => o.curves.red_green = f.curves.red_green.clone(),
            CurvesBlueYellow => o.curves.blue_yellow = f.curves.blue_yellow.clone(),
            BlackWhiteWeights => o.bw.weights = f.bw.weights,
            BlackWhiteStrength => o.bw.strength = f.bw.strength,
            // A wheel without the harmony it may stand in, which goes
            // with the whole section; one laid against the target's
            // ends that (`Grading::lay_wheel`).
            GradingShadows => o.grading.lay_wheel(Range::Shadows, &f.grading),
            GradingMidtones => o.grading.lay_wheel(Range::Midtones, &f.grading),
            GradingHighlights => o.grading.lay_wheel(Range::Highlights, &f.grading),
            GradingBalance => o.grading.balance = f.grading.balance,
            LensProfile => {
                o.lens.profile = f.lens.profile;
                o.lens.chosen = f.lens.chosen.clone();
                o.lens.distortion = f.lens.distortion;
            }
            LensVignetting => o.lens.vignetting = f.lens.vignetting,
            LensChromaticAberration => {
                o.lens.chromatic_aberration = f.lens.chromatic_aberration;
                // A source with its switch off and no mode asks for no
                // automatic correction: it starts none that was off.
                let kept = o.lens.ca_mode.filter(|_| !f.lens.chromatic_aberration);
                o.lens.ca_mode = f.lens.ca_mode.or(kept);
            }
            LensManualChromaticAberration => {
                o.lens.ca_red = f.lens.ca_red;
                o.lens.ca_blue = f.lens.ca_blue;
                o.lens.ca_mode = f.lens.ca_mode.or(o.lens.ca_mode);
            }
            LensDistortion => o.lens.manual = f.lens.manual,
            LensScale => {
                o.lens.auto_scale = f.lens.auto_scale;
                o.lens.scale = f.lens.scale;
            }
            LensDesqueeze => o.geometry.desqueeze = f.geometry.desqueeze,
            LensDefringe => {
                o.lens.defringe = f.lens.defringe;
                o.lens.defringe_radius = f.lens.defringe_radius;
                o.lens.defringe_threshold = f.lens.defringe_threshold;
                o.lens.defringe_purple_center = f.lens.defringe_purple_center;
                o.lens.defringe_purple_width = f.lens.defringe_purple_width;
                o.lens.defringe_purple_amount = f.lens.defringe_purple_amount;
                o.lens.defringe_green_center = f.lens.defringe_green_center;
                o.lens.defringe_green_width = f.lens.defringe_green_width;
                o.lens.defringe_green_amount = f.lens.defringe_green_amount;
            }
            DetailTexture => o.detail.texture = f.detail.texture,
            DetailClarity => o.detail.clarity = f.detail.clarity,
            DetailStructure => o.detail.structure = f.detail.structure,
            DetailDehaze => o.detail.dehaze = f.detail.dehaze,
            // Where it acts goes with it, as the exposure's zero goes with
            // the exposure: the same amount on the display and in the
            // scene is not the same vignette.
            VignetteAmount => {
                o.vignette.amount = f.vignette.amount;
                o.vignette.place = f.vignette.place;
            }
            VignetteMidpoint => o.vignette.midpoint = f.vignette.midpoint,
            VignetteFeather => o.vignette.feather = f.vignette.feather,
            VignetteRoundness => o.vignette.roundness = f.vignette.roundness,
            VignetteCenter => o.vignette.center = f.vignette.center,
            GrainAmount => o.grain.amount = f.grain.amount,
            GrainSize => o.grain.size = f.grain.size,
            GrainRoughness => o.grain.roughness = f.grain.roughness,
            GrainKind => o.grain.kind = f.grain.kind,
            MixerRed | MixerOrange | MixerYellow | MixerGreen | MixerAqua | MixerBlue
            | MixerPurple | MixerMagenta => unreachable!("a band, laid above"),
        }
    }

    /// Whether this part reads the same in both edits: `b` with the
    /// part of `a` laid over it is `b`.
    pub fn same(self, a: &Edit, b: &Edit) -> bool {
        let mut laid = b.clone();
        self.copy(a, &mut laid);
        // The light's zero is not a setting a preset is said to have.
        laid.light.baseline = b.light.baseline;
        laid == *b
    }
}

impl Serialize for Part {
    fn serialize<S: serde::Serializer>(&self, s: S) -> std::result::Result<S::Ok, S::Error> {
        s.serialize_str(self.name())
    }
}

impl<'de> Deserialize<'de> for Part {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> std::result::Result<Self, D::Error> {
        let name = String::deserialize(d)?;
        Part::from_name(&name)
            .ok_or_else(|| serde::de::Error::custom(format!("no part called {name:?}")))
    }
}

/// A preset's parts as its file has them: a name this build does not
/// know (one from a newer build) is passed over with a word in the log
/// rather than the whole preset refused, and a null is none.
fn known_parts<'de, D: serde::Deserializer<'de>>(d: D) -> std::result::Result<Vec<Part>, D::Error> {
    let names = Option::<Vec<String>>::deserialize(d)?.unwrap_or_default();
    let mut parts = Vec::new();
    for n in &names {
        let these = Part::from_file_name(n);
        if these.is_empty() {
            log::warn!("preset: no part called {n:?}, passed over");
        }
        for p in these {
            if !parts.contains(&p) {
                parts.push(p);
            }
        }
    }
    Ok(parts)
}

/// A preset from the day the effects were one section, `effects`, and
/// each effect one of its parts, `effects.bloom`, read as the sections
/// each is now: the whole the three, a part its effect. Within version
/// 10: it never shipped.
fn effects_split(obj: &mut serde_json::Map<String, serde_json::Value>) {
    use serde_json::Value;
    let mut whole: Vec<&str> = Vec::new();
    if let Some(Value::Array(sections)) = obj.get_mut("sections") {
        if sections.iter().any(|s| s == "effects") {
            whole.extend(["bloom", "halation", "diffusion"]);
        }
        sections.retain(|s| s != "effects");
    }
    if let Some(Value::Array(parts)) = obj.get_mut("parts") {
        for (part, section) in [
            ("effects.bloom", "bloom"),
            ("effects.halation", "halation"),
            ("effects.diffusion", "diffusion"),
        ] {
            if parts.iter().any(|p| p == part) {
                whole.push(section);
            }
        }
        parts.retain(|p| !p.as_str().is_some_and(|p| p.starts_with("effects.")));
    }
    if whole.is_empty() {
        return;
    }
    let sections = obj
        .entry("sections")
        .or_insert_with(|| Value::Array(Vec::new()));
    if let Value::Array(sections) = sections {
        for name in whole {
            if !sections.iter().any(|s| s == name) {
                sections.push(name.into());
            }
        }
    }
}

/// A preset's sections as its file has them: those a file may carry.
fn sections_in_presets<S: serde::Serializer>(
    sections: &[Section],
    s: S,
) -> std::result::Result<S::Ok, S::Error> {
    s.collect_seq(sections.iter().filter(|x| x.in_presets()))
}

/// How a preset's masks land on a picture's.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Masks {
    /// In place of the picture's, as they always have.
    #[default]
    Replace,
    /// After the picture's own, which stay.
    Join,
}

impl Masks {
    pub fn is_replace(&self) -> bool {
        *self == Masks::Replace
    }
}

/// What goes across, as a sheet chooses it: whole sections, parts of
/// others, which masks, and how they land. [`Preset::from_choice`]
/// keeps it.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Choice {
    /// Whole sections. [`Section::Adjustments`] among them carries the
    /// masks `masks` names.
    pub sections: Vec<Section>,
    /// Parts of sections not among `sections`.
    pub parts: Vec<Part>,
    /// The masks, by id, when the masks go: `None` for every one.
    pub masks: Option<Vec<u64>>,
    pub masks_land: Masks,
}

impl Choice {
    /// Whole sections and nothing else: what a sheet chose before it
    /// had parts.
    pub fn whole(sections: &[Section]) -> Self {
        Self {
            sections: sections.to_vec(),
            ..Self::default()
        }
    }

    /// Whether nothing at all is chosen.
    pub fn is_empty(&self) -> bool {
        self.sections.is_empty() && self.parts.is_empty()
    }

    /// The words for how much goes: "3 sections", "1 part", "2
    /// sections and 4 parts".
    pub fn words(&self) -> String {
        carried_words(self.sections.len(), self.parts.len())
    }
}

/// "N sections and M parts", either left out at none.
pub fn carried_words(sections: usize, parts: usize) -> String {
    let plural = |n: usize| if n == 1 { "" } else { "s" };
    match (sections, parts) {
        (s, 0) => format!("{s} section{}", plural(s)),
        (0, p) => format!("{p} part{}", plural(p)),
        (s, p) => format!("{s} section{} and {p} part{}", plural(s), plural(p)),
    }
}

impl Section {
    /// Its parts, in the panel's order; none for a section that is
    /// one control. The masks' parts are the masks themselves, one
    /// picture's own, and are not listed here.
    pub fn parts(self) -> impl Iterator<Item = Part> {
        Part::ALL
            .iter()
            .copied()
            .filter(move |p| p.section() == self)
    }
}

/// `parts` in [`Part::ALL`]'s order, each once, less those of a
/// section carried whole, which the whole carries already.
fn parts_in_order(parts: &[Part], whole: &[Section]) -> Vec<Part> {
    Part::ALL
        .iter()
        .copied()
        .filter(|p| parts.contains(p) && !whole.contains(&p.section()))
        .collect()
}

/// Whether `edit` has a mask that is `mask` in all but its id.
fn has_mask(edit: &Edit, mask: &crate::Adjustment) -> bool {
    edit.adjustments.iter().any(|a| {
        let matching = crate::Adjustment {
            id: mask.id,
            ..a.clone()
        };
        if matching == *mask {
            return true;
        }
        // A joined copy may have lost its association to avoid two
        // masks for one brush. It is still the same copied mask.
        let collides = mask.quick_brush.as_ref().is_some_and(|brush| {
            edit.adjustments.iter().any(|existing| {
                existing
                    .quick_brush
                    .as_ref()
                    .is_some_and(|other| other.id == brush.id)
            })
        });
        if matching.quick_brush.is_none() && collides {
            let mut detached = mask.clone();
            detached.quick_brush = None;
            return matching == detached;
        }
        false
    })
}

/// A preset file's extension.
pub const EXTENSION: &str = "gcp";
/// The file in a store that lists the shipped presets put there.
const SEEDED: &str = "seeded";

/// A named part of an edit.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Preset {
    /// The schema version of the edit inside.
    pub version: u32,
    pub name: String,
    /// What it carries whole, in [`Section::ALL`]'s order, each once.
    /// Written without the crop, which no preset's file carries
    /// ([`Section::in_presets`]).
    #[serde(serialize_with = "sections_in_presets")]
    pub sections: Vec<Section>,
    /// What it carries of a section it does not carry whole, in
    /// [`Part::ALL`]'s order, each once. Left out of the file when
    /// there are none, so a preset of whole sections is written as it
    /// always was, and a file without it is whole sections.
    #[serde(
        default,
        skip_serializing_if = "Vec::is_empty",
        deserialize_with = "known_parts"
    )]
    pub parts: Vec<Part>,
    /// How the masks it carries land: in place of the picture's, or
    /// after them. Left out of the file at the first, which is what a
    /// file without it means.
    #[serde(default, skip_serializing_if = "Masks::is_replace")]
    pub masks: Masks,
    /// The carried sections' and parts' settings; the rest at their
    /// defaults. Its masks are the ones carried.
    pub edit: Edit,
    /// The frame the carried crop was drawn on: its whole geometry and
    /// where it stood, what fits the crop to each frame it is laid on
    /// ([`Preset::crop_onto`]). A sync's or a paste's alone, never
    /// written.
    #[serde(skip)]
    pub crop_from: Option<(crate::geometry::Geometry, crate::geometry::Stood)>,
    /// It is a frame's settings going to other frames
    /// ([`Preset::between_frames`]), so its Lens takes a desqueeze off
    /// where that frame has none. A preset's does not
    /// ([`Preset::sets_desqueeze`]). Never written.
    #[serde(skip)]
    pub of_a_frame: bool,
}

impl Default for Preset {
    fn default() -> Self {
        Self {
            version: VERSION,
            name: String::new(),
            sections: Vec::new(),
            parts: Vec::new(),
            masks: Masks::Replace,
            edit: Edit::default(),
            crop_from: None,
            of_a_frame: false,
        }
    }
}

impl Preset {
    /// The chosen sections of `edit`, whole, under a name. What is
    /// not chosen is not written.
    pub fn from_edit(name: &str, edit: &Edit, sections: &[Section]) -> Self {
        Self::from_choice(name, edit, &Choice::whole(sections))
    }

    /// What `choice` picks of `edit`, under a name: its sections whole,
    /// its parts of the others, and of the masks the ones it names.
    /// What is not chosen is not written.
    pub fn from_choice(name: &str, edit: &Edit, choice: &Choice) -> Self {
        let sections: Vec<Section> = Section::ALL
            .iter()
            .copied()
            .filter(|s| choice.sections.contains(s))
            .collect();
        let parts = parts_in_order(&choice.parts, &sections);
        // The masks named, in the picture's order, before the copy
        // gives them ids of their own.
        let picked;
        let source = match &choice.masks {
            Some(ids) if sections.contains(&Section::Adjustments) => {
                let mut e = edit.clone();
                e.adjustments.retain(|a| ids.contains(&a.id));
                picked = e;
                &picked
            }
            _ => edit,
        };
        let mut kept = Edit::default();
        for s in &sections {
            s.copy(source, &mut kept);
        }
        for p in &parts {
            p.copy(source, &mut kept);
        }
        // A preset's exposure is from the default of whatever frame it
        // lands on, not from the zero its source frame rested at.
        kept.light.baseline = None;
        // How masks land says something only when masks go.
        let masks = if sections.contains(&Section::Adjustments) {
            choice.masks_land
        } else {
            Masks::Replace
        };
        Self {
            version: VERSION,
            name: shown_name(name).trim().to_string(),
            sections,
            parts,
            masks,
            edit: kept,
            crop_from: None,
            of_a_frame: false,
        }
    }

    /// What `choice` picks of a frame's edit to lay over other frames,
    /// a paste or a sync: [`Preset::from_choice`], and where the Light
    /// section or its exposure goes, the zero the source's exposure was
    /// set against goes with it ([`crate::Light::baseline`]), so an
    /// older edit synced onto a frame of its body lands where the
    /// source sits. A new edit has none to carry, so its exposure lands
    /// from the target's body's default. A preset saved to a file is
    /// made by [`Preset::from_choice`] and carries none.
    pub fn between_frames(edit: &Edit, choice: &Choice) -> Self {
        let mut p = Self::from_choice("", edit, choice);
        p.of_a_frame = true;
        if p.sections.contains(&Section::Light) || p.parts.contains(&Part::LightExposure) {
            p.edit.light.baseline = edit.light.baseline;
        }
        p
    }

    /// The mask of `edit` with id `id`, alone, to join the masks of
    /// the frames it is pasted onto: what Copy mask holds and Paste
    /// mask lays, as a sync or paste of that one mask with Add to
    /// masks lays it.
    pub fn of_mask(edit: &Edit, id: u64) -> Self {
        Self::between_frames(
            edit,
            &Choice {
                sections: vec![Section::Adjustments],
                parts: Vec::new(),
                masks: Some(vec![id]),
                masks_land: Masks::Join,
            },
        )
    }

    /// Whether it sets a frame's desqueeze: that part of the Lens
    /// section, or the section whole. A preset of the whole section that
    /// has none says nothing of it, as one saved before there was a
    /// desqueeze cannot, and leaves the frame its own; one that is to
    /// take it off carries the part. Between frames the whole section is
    /// the frame's, none and all.
    fn sets_desqueeze(&self) -> bool {
        self.parts.contains(&Part::LensDesqueeze)
            || (self.sections.contains(&Section::Lens)
                && (self.of_a_frame || self.edit.geometry.desqueeze != 1.0))
    }

    /// Whether what a frame of geometry `onto` gets of it depends on how
    /// the frame stands ([`Preset::crop_onto`]): it carries a crop, or a
    /// desqueeze that takes a crop held to a ratio off that ratio.
    pub fn needs_stance(&self, onto: &crate::geometry::Geometry) -> bool {
        self.sections.contains(&Section::Crop)
            || (self.sets_desqueeze()
                && self.edit.geometry.desqueeze != onto.desqueeze
                && onto.crop.is_some()
                && match onto.aspect {
                    crate::geometry::Aspect::Ratio { .. } => true,
                    // The picture's own shape is the same share of it
                    // at any squeeze; stood the other way up it is not.
                    crate::geometry::Aspect::Original => onto.portrait,
                    crate::geometry::Aspect::Free => false,
                })
    }

    /// This preset as it reaches a frame whose geometry is `onto`,
    /// standing as `onto_at` says: where it carries the crop, the crop
    /// fitted there ([`crate::geometry::Geometry::crop_laid`]), so
    /// laying it is what that frame should get; without the crop where
    /// either frame's shape is not known, or the frame it came from is
    /// not said ([`Preset::crop_from`]), the rest as it is. Where it
    /// carries a desqueeze and no crop, a crop of the frame's own held to
    /// a ratio goes along fitted to that ratio on the picture desqueezed,
    /// or stays as it was where the shape is not known. Itself otherwise.
    pub fn crop_onto(
        &self,
        onto: &crate::geometry::Geometry,
        onto_at: crate::geometry::Stood,
    ) -> Preset {
        let mut out = self.clone();
        if !self.needs_stance(onto) {
            return out;
        }
        // The frame as it will be under the crop.
        let mut under = onto.clone();
        if self.sets_desqueeze() {
            under.desqueeze = self.edit.geometry.desqueeze;
        }
        let laid = if self.sections.contains(&Section::Crop) {
            self.crop_from
                .as_ref()
                .and_then(|(from, at)| from.crop_laid(*at, &under, onto_at))
        } else {
            onto.crop_laid(onto_at, &under, onto_at)
        };
        match laid {
            Some(g) => {
                out.edit.geometry.crop = g.crop;
                out.edit.geometry.aspect = g.aspect;
                out.edit.geometry.portrait = g.portrait;
                out.edit.geometry.past_edge = g.past_edge;
                out.edit.geometry.fill_edge = g.fill_edge;
                out.edit.geometry.angle = g.angle;
                if !out.sections.contains(&Section::Crop) {
                    out.sections.push(Section::Crop);
                }
            }
            None => out.sections.retain(|s| *s != Section::Crop),
        }
        out.crop_from = None;
        out
    }

    /// Whether it carries a film and names no format for it, 35 mm being
    /// left out of a file: the frame it goes onto keeps its own film's, or
    /// with no film yet picks one by its size.
    pub fn leaves_film_format(&self) -> bool {
        self.sections.contains(&Section::Film)
            && self.edit.film.chosen()
            && self.edit.film.format == crate::FilmFormat::default()
    }

    /// Whether it carries nothing.
    pub fn is_empty(&self) -> bool {
        self.sections.is_empty() && self.parts.is_empty()
    }

    /// Whether the masks it carries join a picture's rather than
    /// replace them.
    fn joins_masks(&self) -> bool {
        self.masks == Masks::Join && self.sections.contains(&Section::Adjustments)
    }

    /// Lay the carried sections and parts over `onto`. Masks that
    /// join go after the picture's own, each with an id after theirs,
    /// and one the picture has already (the same in all but its id)
    /// is not laid twice, so a second paste adds nothing; none past
    /// [`crate::MAX_MASKS`], which would be listed and never drawn.
    pub fn apply(&self, onto: &mut Edit) {
        for s in &self.sections {
            if *s == Section::Adjustments && self.joins_masks() {
                for a in &self.edit.adjustments {
                    if onto.adjustments.len() < crate::MAX_MASKS && !has_mask(onto, a) {
                        let id = onto.next_id();
                        let mut copy = crate::Adjustment { id, ..a.clone() };
                        if let Some(brush) = &mut copy.quick_brush {
                            brush.fresh = false;
                        }
                        if let Some(brush) = &copy.quick_brush
                            && onto.adjustments.iter().any(|existing| {
                                existing
                                    .quick_brush
                                    .as_ref()
                                    .is_some_and(|other| other.id == brush.id)
                            })
                        {
                            copy.quick_brush = None;
                        }
                        onto.adjustments.push(copy);
                    }
                }
            } else {
                let own = onto.geometry.desqueeze;
                s.copy(&self.edit, onto);
                if *s == Section::Lens && !self.sets_desqueeze() {
                    onto.geometry.desqueeze = own;
                }
            }
        }
        for p in &self.parts {
            p.copy(&self.edit, onto);
        }
    }

    /// This preset with its camera's tone curve switch kept only where
    /// `loader` says the DCP it names carries a curve
    /// ([`crate::camera::Camera::settle`]): what a door that lays a
    /// preset without the panel lays.
    pub fn settled(&self, loader: &dyn crate::Loader) -> Preset {
        let mut out = self.clone();
        out.edit.camera.settle(loader);
        out
    }

    /// [`Preset::settled`] on the word of `carries`, asked for the DCP
    /// the preset names.
    pub fn settled_by(&self, carries: impl FnOnce(&str) -> bool) -> Preset {
        let mut out = self.clone();
        out.edit.camera.keep_tone_curve_if(carries);
        out
    }

    /// `edit` with the preset laid over it.
    pub fn applied(&self, edit: &Edit) -> Edit {
        let mut out = edit.clone();
        self.apply(&mut out);
        out
    }

    /// Whether `edit` already has every carried section and part as
    /// the preset has it; masks that join, when it has each of them
    /// among its own.
    pub fn is_applied(&self, edit: &Edit) -> bool {
        self.sections.iter().all(|s| {
            if *s == Section::Adjustments && self.joins_masks() {
                self.edit.adjustments.iter().all(|a| has_mask(edit, a))
            } else if *s == Section::Lens && !self.sets_desqueeze() {
                self.edit.lens == edit.lens
            } else {
                s.same(&self.edit, edit)
            }
        }) && self.parts.iter().all(|p| p.same(&self.edit, edit))
    }

    pub fn to_json(&self) -> String {
        serde_json::to_string_pretty(self).expect("a preset serializes")
    }

    /// Read a preset, the edit inside migrated to this build's schema.
    /// A fault in its JSON is said as the preset's, not the sidecar's
    /// that [`Error::Json`] names.
    pub fn from_json(json: &str) -> Result<Self> {
        Self::read_json(json).map_err(|e| match e {
            Error::Json(e) => Error::Preset(e.to_string()),
            e => e,
        })
    }

    fn read_json(json: &str) -> Result<Self> {
        let mut value: serde_json::Value = serde_json::from_str(json)?;
        // A list of the fields in order would carry an edit that no
        // migration had touched (see `migrate`).
        let Some(obj) = value.as_object_mut() else {
            return Err(refused("a preset is an object"));
        };
        effects_split(obj);
        let version = obj.get("version").cloned();
        if let Some(mut edit) = obj.remove("edit") {
            // The edit's own version is the file's.
            if let (Some(v), Some(e)) = (version, edit.as_object_mut())
                && !e.contains_key("version")
            {
                e.insert("version".into(), v);
            }
            obj.insert("edit".into(), migrate(edit)?);
        }
        obj.insert("version".into(), VERSION.into());
        let mut preset: Preset = serde_json::from_value(value)?;
        preset.name = shown_name(&preset.name);
        // A crop is no preset's: a file that names one (by hand) is
        // read without it.
        preset.sections = Section::ALL
            .iter()
            .copied()
            .filter(|s| s.in_presets() && preset.sections.contains(s))
            .collect();
        preset.parts = parts_in_order(&preset.parts, &preset.sections);
        if !preset.sections.contains(&Section::Adjustments) {
            preset.masks = Masks::Replace;
        }
        // The migration keeps the zero an older edit was made against;
        // a preset carries none ([`Preset::from_choice`]).
        preset.edit.light.baseline = None;
        Ok(preset)
    }

    pub fn load(path: &Path) -> Result<Self> {
        let mut preset = Self::from_json(&std::fs::read_to_string(path)?)?;
        if preset.name.is_empty() {
            preset.name = stem_name(path);
        }
        Ok(preset)
    }

    /// Write the preset, whole, through a temporary file.
    pub fn save_to(&self, path: &Path) -> Result<()> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        crate::replace_synced(path, self.to_json().as_bytes())?;
        Ok(())
    }

    /// The shipped preset this is, by our name for it: one of
    /// [`SHIPPED`], or the contributor's own copy of one, which has
    /// the same values and, on five, their spelling of the names. None
    /// for one that differs in anything else.
    pub fn shipped_name(&self) -> Option<&'static str> {
        let ours = |name: &str| {
            name.replace("Colour", "Color")
                .replace("Polariser", "Polarizer")
                .replace("Solarised", "Solarized")
        };
        let mut read = self.clone();
        read.name = ours(&read.name);
        for a in &mut read.edit.adjustments {
            a.name = ours(&a.name);
        }
        shipped_presets()
            .iter()
            .find(|p| p.name == read.name && **p == read)
            .map(|p| p.name.as_str())
    }

    /// Whether this is a preset greycard ships ([`SHIPPED`]) as this
    /// build or an earlier one wrote it. One the user has saved over is
    /// the user's, under whatever name.
    pub fn is_shipped(&self) -> bool {
        static BEFORE: std::sync::LazyLock<Vec<Preset>> = std::sync::LazyLock::new(|| {
            SUPERSEDED
                .iter()
                .filter_map(|s| Preset::from_json(s.text).ok())
                .collect()
        });
        shipped_presets()
            .iter()
            .chain(&*BEFORE)
            .any(|p| p.name == self.name && p == self)
    }
}

/// [`SHIPPED`] read, in its order: once a process.
fn shipped_presets() -> &'static [Preset] {
    static OURS: std::sync::LazyLock<Vec<Preset>> = std::sync::LazyLock::new(|| {
        SHIPPED
            .iter()
            .map(|s| Preset::from_json(s.text).expect("a shipped preset reads"))
            .collect()
    });
    &OURS
}

/// An error's own words: a file system's without the "sidecar: " that
/// [`Error::Io`] puts before them, which a preset is not.
pub fn plain(e: &Error) -> String {
    match e {
        Error::Io(e) => e.to_string(),
        e => e.to_string(),
    }
}

/// A name as a list or a terminal may show it: without control
/// characters (C0, DEL, C1), which a file from anywhere can put in one
/// and a terminal would take as orders. Tab, LF, VT, FF, CR, and NEL
/// become an ASCII space and any other is dropped. A run of ASCII
/// spaces the change made or touched (one holding such a space, or
/// where a control was dropped) becomes one space, or none at either
/// end. Every other character, other Unicode spaces and runs of spaces
/// the change did not touch among them, stays as it was; a name
/// without control characters is untouched.
pub fn shown_name(name: &str) -> String {
    if !name.chars().any(char::is_control) {
        return name.to_string();
    }
    // What each character comes to: itself, a space it became, or
    // nothing where it was dropped.
    enum Kept {
        Char(char),
        Became,
        Dropped,
    }
    let kept: Vec<Kept> = name
        .chars()
        .map(|c| match c {
            '\t' | '\n' | '\u{b}' | '\u{c}' | '\r' | '\u{85}' => Kept::Became,
            c if c.is_control() => Kept::Dropped,
            c => Kept::Char(c),
        })
        .collect();
    let mut out = String::with_capacity(name.len());
    let mut i = 0;
    while i < kept.len() {
        if let Kept::Char(c) = kept[i]
            && c != ' '
        {
            out.push(c);
            i += 1;
            continue;
        }
        // A run of ASCII spaces, spaces become, and drops.
        let start = i;
        let (mut spaces, mut touched) = (0, false);
        while let Some(k) = kept.get(i) {
            match k {
                Kept::Char(' ') => spaces += 1,
                Kept::Became => {
                    spaces += 1;
                    touched = true;
                }
                Kept::Dropped => touched = true,
                Kept::Char(_) => break,
            }
            i += 1;
        }
        let at_an_end = start == 0 || i == kept.len();
        match (touched, spaces) {
            (false, n) => out.extend(std::iter::repeat_n(' ', n)),
            (true, 0) => {}
            (true, _) if at_an_end => {}
            (true, _) => out.push(' '),
        }
    }
    out
}

/// A file's stem as a name.
pub fn stem_name(path: &Path) -> String {
    path.file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "Preset".into())
}

/// Whether two names are one preset's: compared as they are shown
/// ([`shown_name`]), case and the spaces at either end aside.
pub fn same_name(a: &str, b: &str) -> bool {
    let key = |n: &str| shown_name(n).trim().to_lowercase();
    key(a) == key(b)
}

/// The longest file name [`slug`] makes, in bytes: under the 255 every
/// file system takes, with room for a number and the extensions.
const SLUG_MAX: usize = 200;

/// A preset's file name from its name: the letters and digits, in
/// lower case, runs of anything else a dash. A file every platform
/// takes: a long name is cut short, and one Windows keeps for a device
/// (`con`) has `-preset` after it.
pub fn slug(name: &str) -> String {
    let mut out = String::new();
    let mut dash = false;
    for c in name.chars() {
        if c.is_alphanumeric() {
            if dash && !out.is_empty() {
                out.push('-');
            }
            dash = false;
            out.extend(c.to_lowercase());
        } else {
            dash = true;
        }
    }
    if out.len() > SLUG_MAX {
        out.truncate(out.floor_char_boundary(SLUG_MAX));
        out.truncate(out.trim_end_matches('-').len());
    }
    if out.is_empty() {
        out.push_str("preset");
    }
    if crate::look::is_device(&out) {
        out.push_str("-preset");
    }
    out
}

/// `stem`'s preset file in `dir`, then `stem-2`, `stem-3`, and on.
fn numbered(dir: &Path, stem: &str) -> impl Iterator<Item = PathBuf> {
    std::iter::once(format!("{stem}.{EXTENSION}"))
        .chain((2..).map(move |n: u32| format!("{stem}-{n}.{EXTENSION}")))
        .map(|file| dir.join(file))
}

/// The first of [`numbered`] with no file.
fn free_file(dir: &Path, stem: &str) -> PathBuf {
    numbered(dir, stem)
        .find(|p| !p.exists())
        .expect("a free file name")
}

/// A group's name as a folder can have it on every platform: a slash,
/// a backslash, a control character, and any of `<>:"|?*` made a dash,
/// with spaces and dots trimmed from either end (a folder starting with
/// a dot is not read as a group). None for nothing left.
pub fn group_folder(name: &str) -> Option<String> {
    let made: String = name
        .chars()
        .map(|c| {
            if c.is_control() || matches!(c, '/' | '\\' | '<' | '>' | ':' | '"' | '|' | '?' | '*') {
                '-'
            } else {
                c
            }
        })
        .collect();
    let made = made.trim_matches(|c: char| c.is_whitespace() || c == '.');
    (!made.is_empty()).then(|| made.to_string())
}

/// `text` written to `path`, its folder made.
fn put(path: &Path, text: &str) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    crate::rewrite_synced(path, text.as_bytes())
}

/// Each preset written to its path, and the stems of those that were; a
/// failure is a word in the log. Several at once: each write waits on
/// the disk, and the first start writes them all before the window is
/// up.
fn put_all(wanted: &[(&Shipped, PathBuf)]) -> Vec<String> {
    const AT_ONCE: usize = 16;
    let share = wanted.len().div_ceil(AT_ONCE).max(1);
    let written = |(s, path): &(&Shipped, PathBuf)| match put(path, s.text) {
        Ok(()) => Some(s.stem.to_string()),
        Err(e) => {
            log::warn!("preset {}: {e}", path.display());
            None
        }
    };
    std::thread::scope(|scope| {
        let threads: Vec<_> = wanted
            .chunks(share)
            .map(|these| scope.spawn(move || these.iter().filter_map(written).collect::<Vec<_>>()))
            .collect();
        threads
            .into_iter()
            .flat_map(|t| t.join().unwrap_or_default())
            .collect()
    })
}

/// A preset as found in the store.
#[derive(Debug, Clone, PartialEq)]
pub struct Entry {
    pub path: PathBuf,
    pub preset: Preset,
}

impl Entry {
    /// The name a shipped preset would find itself under: our name for
    /// it, if this is one in the contributor's spelling, else its own.
    fn known_as(&self) -> String {
        self.preset
            .shipped_name()
            .map_or_else(|| self.preset.name.clone(), str::to_string)
    }
}

/// Where the presets live: a directory of `.gcp` files, and its
/// subfolders, one a group.
///
/// A group is a folder and nothing more: no record names it, so a
/// folder made or renamed by hand is a group made or renamed, and the
/// presets in it are found as they are. Groups are one level deep; a
/// folder in a group, and a folder whose name starts with a dot, are
/// not read. A name is meant to be one preset's across the groups, as
/// [`Store::save`] and the import keep it; two files that hold the
/// same name are both listed, and a lookup by name takes the first in
/// [`Store::list`]'s order: outside any group first, then the groups
/// alphabetically.
#[derive(Debug, Clone)]
pub struct Store {
    dir: PathBuf,
}

impl Store {
    /// `$XDG_CONFIG_HOME/greycard/presets` when that is set, else
    /// `greycard/presets` under the platform's configuration
    /// directory: `~/.config` on Linux, `~/Library/Application
    /// Support` on macOS, `%APPDATA%` on Windows.
    pub fn user() -> Option<Self> {
        let base = std::env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
            .or_else(dirs::config_dir)?;
        Some(Self::at(base.join("greycard").join("presets")))
    }

    pub fn at(dir: PathBuf) -> Self {
        Self { dir }
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// Every preset in the store: those outside any group first, then
    /// each group's, the groups alphabetically, and by name within
    /// each; a file that will not read is passed over with a word in
    /// the log.
    pub fn list(&self) -> Vec<Entry> {
        let mut out = Vec::new();
        for group in std::iter::once(None).chain(self.groups().into_iter().map(Some)) {
            let Ok(dir) = std::fs::read_dir(self.group_dir(group.as_deref())) else {
                continue;
            };
            let mut these: Vec<Entry> = dir
                .filter_map(|e| e.ok())
                .map(|e| e.path())
                .filter(|p| p.extension().is_some_and(|x| x == EXTENSION) && p.is_file())
                .filter_map(|path| match Preset::load(&path) {
                    Ok(preset) => Some(Entry { path, preset }),
                    Err(e) => {
                        log::warn!("preset {}: {e}", path.display());
                        None
                    }
                })
                .collect();
            these.sort_by(|a, b| {
                a.preset
                    .name
                    .to_lowercase()
                    .cmp(&b.preset.name.to_lowercase())
                    .then_with(|| a.path.cmp(&b.path))
            });
            out.extend(these);
        }
        out
    }

    /// The groups: the store's subfolders, by name, alphabetically,
    /// case aside. An empty one is a group too, until a preset moved
    /// or removed takes it away ([`Store::move_to`]).
    pub fn groups(&self) -> Vec<String> {
        let Ok(dir) = std::fs::read_dir(&self.dir) else {
            return Vec::new();
        };
        let mut out: Vec<String> = dir
            .filter_map(|e| e.ok())
            .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
            .filter_map(|e| e.file_name().to_str().map(str::to_string))
            .filter(|n| !n.starts_with('.'))
            .collect();
        out.sort_by(|a, b| a.to_lowercase().cmp(&b.to_lowercase()).then(a.cmp(b)));
        out
    }

    /// The folder a group's presets are kept in; the store's own for
    /// none.
    pub fn group_dir(&self, group: Option<&str>) -> PathBuf {
        match group {
            Some(g) => self.dir.join(g),
            None => self.dir.clone(),
        }
    }

    /// The group a preset's file is in: the folder under the store's
    /// it sits in, or none for one in the store's own.
    pub fn group_of(&self, path: &Path) -> Option<String> {
        let parent = path.parent()?;
        if parent == self.dir || parent.parent() != Some(self.dir.as_path()) {
            return None;
        }
        parent.file_name()?.to_str().map(str::to_string)
    }

    /// A preset's file as a key the settings can keep: its path under
    /// the store, a slash between group and file whatever the
    /// platform's separator. None for a file outside the store.
    pub fn key_of(&self, path: &Path) -> Option<String> {
        let file = path.file_name()?.to_str()?;
        if path.parent()? == self.dir {
            return Some(file.to_string());
        }
        Some(format!("{}/{file}", self.group_of(path)?))
    }

    /// The file `key` names ([`Store::key_of`]), there or not. None for
    /// a key that is no preset file of the store's own folder or of one
    /// group's: a settings file edited by hand names nothing outside it.
    pub fn path_of(&self, key: &str) -> Option<PathBuf> {
        let (group, file) = match key.split_once('/') {
            Some((group, file)) => (Some(group), file),
            None => (None, key),
        };
        let path = group.map_or_else(|| self.dir.clone(), |g| self.dir.join(g));
        let path = path.join(file);
        let preset = path.extension().is_some_and(|x| x == EXTENSION);
        // Read back as the key it was, or it climbs out or names a drive.
        (preset && self.key_of(&path).as_deref() == Some(key)).then_some(path)
    }

    /// A group of this name already there, case aside, or the name as
    /// a folder can have it ([`group_folder`]); none for a name that is
    /// nothing once made one.
    fn group_named(&self, name: &str) -> Option<String> {
        let folder = group_folder(name)?;
        let wanted = folder.to_lowercase();
        Some(
            self.groups()
                .into_iter()
                .find(|g| g.to_lowercase() == wanted)
                .unwrap_or(folder),
        )
    }

    /// Move a preset into `group`, made if it is not there, or out of
    /// any for none, and say where its file is now. The file is moved
    /// as it is, so the preset keeps its name and what it holds; it
    /// keeps its file name too, unless the group has a file of that
    /// name already, when it takes the first free `stem-2`, `stem-3`.
    /// A group left empty is taken away.
    pub fn move_to(&self, entry: &Entry, group: Option<&str>) -> Result<PathBuf> {
        let group = match group {
            Some(name) => Some(
                self.group_named(name)
                    .ok_or_else(|| Error::Preset("a group needs a name".into()))?,
            ),
            None => None,
        };
        let from = self.group_of(&entry.path);
        if from == group {
            return Ok(entry.path.clone());
        }
        let dir = self.group_dir(group.as_deref());
        std::fs::create_dir_all(&dir)?;
        let stem = entry
            .path
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| slug(&entry.preset.name));
        let to = free_file(&dir, &stem);
        std::fs::rename(&entry.path, &to)?;
        self.prune(from.as_deref());
        Ok(to)
    }

    /// Rename a group's folder, and say the name it has now: the new
    /// name as a folder can have it. Refused for a group that is not
    /// there, a name that is nothing once made a folder's, and a name
    /// another group has, case aside.
    pub fn rename_group(&self, old: &str, new: &str) -> Result<String> {
        let new = group_folder(new).ok_or_else(|| Error::Preset("a group needs a name".into()))?;
        let groups = self.groups();
        if !groups.iter().any(|g| g == old) {
            return Err(Error::Preset(format!("there is no group called \"{old}\"")));
        }
        if new == old {
            return Ok(new);
        }
        let wanted = new.to_lowercase();
        if let Some(taken) = groups
            .into_iter()
            .find(|g| g != old && g.to_lowercase() == wanted)
        {
            return Err(Error::Preset(format!(
                "there is a group called \"{taken}\" already"
            )));
        }
        std::fs::rename(self.group_dir(Some(old)), self.group_dir(Some(&new)))?;
        Ok(new)
    }

    /// Take a group's folder away once nothing is in it: a folder with
    /// anything in it, a file of the user's or a preset that will not
    /// read, stays.
    fn prune(&self, group: Option<&str>) {
        if let Some(g) = group {
            let _ = std::fs::remove_dir(self.group_dir(Some(g)));
        }
    }

    /// The preset called `name`, case aside, compared as names are
    /// shown ([`shown_name`]), so a name given with the control
    /// characters a list's name lost still finds it; or, for a path
    /// that is a file, that file.
    pub fn find(&self, name: &str) -> Option<Entry> {
        let path = Path::new(name);
        if path.is_file() {
            return Preset::load(path).ok().map(|preset| Entry {
                path: path.to_path_buf(),
                preset,
            });
        }
        self.holding(name)
    }

    /// The preset called `name` ([`same_name`]), whatever its file and
    /// its group: the one [`Store::save`] would write over.
    pub fn holding(&self, name: &str) -> Option<Entry> {
        self.list()
            .into_iter()
            .find(|e| same_name(&e.preset.name, name))
    }

    /// Give the preset at `path` another name, and say where its file
    /// is now. Refused for no name and for a name another preset has,
    /// in any group.
    ///
    /// The name inside the file is written first and the file renamed
    /// after it, in the folder it is in, so a stop between the two
    /// leaves a whole preset of the new name in a file of the old. The
    /// rest of the file is kept as it reads, what this build does not
    /// know included. The file takes the new name's first free
    /// ([`slug`], then `-2`), never one that is there; when the system
    /// will not rename it, it keeps its own, which changes nothing the
    /// list shows.
    pub fn rename(&self, path: &Path, new: &str) -> Result<PathBuf> {
        let new = shown_name(new);
        let new = new.trim();
        if new.is_empty() {
            return Err(Error::Preset("a preset needs a name".into()));
        }
        let list = self.list();
        let Some(entry) = list.iter().find(|e| e.path == path) else {
            return Err(Error::Preset(format!(
                "{} is no longer in the list",
                stem_name(path)
            )));
        };
        if entry.preset.name == new {
            return Ok(path.to_path_buf());
        }
        if let Some(taken) = list
            .iter()
            .find(|e| e.path != path && same_name(&e.preset.name, new))
        {
            return Err(Error::Preset(format!(
                "Another preset is already named \"{}\".",
                taken.preset.name
            )));
        }
        let mut file: serde_json::Map<String, serde_json::Value> =
            serde_json::from_str(&std::fs::read_to_string(path)?)
                .map_err(|e| Error::Preset(e.to_string()))?;
        file.insert("name".into(), new.into());
        let json = serde_json::to_string_pretty(&file).expect("a preset serializes");
        crate::replace_synced(path, json.as_bytes())?;
        let lower = |p: &Path| p.file_name().map(|n| n.to_string_lossy().to_lowercase());
        let dir = path.parent().unwrap_or(&self.dir);
        for to in numbered(dir, &slug(new)) {
            // Its own already, or but for the case, which Windows and
            // macOS take for one name.
            if lower(&to) == lower(path) {
                break;
            }
            match crate::rename_noreplace(path, &to) {
                Ok(_) => return Ok(to),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
                Err(e) => {
                    log::warn!("preset {}: its file keeps its name: {e}", path.display());
                    break;
                }
            }
        }
        Ok(path.to_path_buf())
    }

    /// Write `preset` under its name, over one of the same name
    /// ([`Store::holding`]) and over no other: a file its own would be
    /// called, holding a preset of another name, is left alone.
    pub fn save(&self, preset: &Preset) -> Result<PathBuf> {
        if preset.name.trim().is_empty() {
            return Err(Error::Preset("a preset needs a name".into()));
        }
        // A file that holds the name already, whatever it is called.
        let path = self
            .holding(&preset.name)
            .map(|e| e.path)
            .unwrap_or_else(|| free_file(&self.dir, &slug(&preset.name)));
        preset.save_to(&path)?;
        Ok(path)
    }

    /// Remove a preset's file, and its group's folder with it when
    /// that was the last thing in it.
    pub fn remove(&self, entry: &Entry) -> Result<()> {
        std::fs::remove_file(&entry.path)?;
        self.prune(self.group_of(&entry.path).as_deref());
        Ok(())
    }

    /// Put the presets this build ships in the store, each one once, in
    /// its group.
    ///
    /// A store that was there before a preset shipped gets it too (a
    /// user with presets of their own is the common case, not the
    /// exception), so the record of what has been seeded is not the
    /// directory's existence but a `seeded` file in it listing the
    /// stems put there so far. A stem on that list is not written
    /// again: one edited, renamed, or moved stays so and one binned
    /// stays binned. The one exception is a copy still exactly as an
    /// earlier build wrote it ([`SUPERSEDED`]), which takes this
    /// build's text. A preset an earlier build shipped and this one
    /// does not stays in the store, as one of the user's own.
    ///
    /// Nothing is overwritten: where the store has a preset of a
    /// shipped one's name, in any group, or a file in its place, that
    /// stands and ours is not written beside it. A failure is a word
    /// in the log, not an error — a preset that could not be written is
    /// not a reason for the editor not to start.
    pub fn seed(&self) {
        self.seed_from(SHIPPED, SUPERSEDED);
    }

    fn seed_from(&self, shipped: &[Shipped], superseded: &[Shipped]) {
        if let Err(e) = std::fs::create_dir_all(&self.dir) {
            log::warn!("presets {}: {e}", self.dir.display());
            return;
        }
        let mut seeded = self.seeded();
        let known = seeded.len();
        // The store's names, read only when there is one to put in it.
        let mut names: Option<Vec<String>> = None;
        let mut wanted: Vec<(&Shipped, PathBuf)> = Vec::new();
        for s in shipped {
            // Where it goes, asked only for one that is to be looked at.
            let path = || self.shipped_dir(s).join(format!("{}.{EXTENSION}", s.stem));
            if seeded.iter().any(|have| have == s.stem) {
                // Seeded before. A copy still as an earlier build wrote
                // it takes this build's text; one the user changed, or
                // moved to another group, or binned, is left as it is.
                for old in superseded.iter().filter(|old| old.stem == s.stem) {
                    let path = path();
                    if std::fs::read_to_string(&path).is_ok_and(|have| have == old.text)
                        && let Err(e) = crate::rewrite_synced(&path, s.text.as_bytes())
                    {
                        log::warn!("preset {}: {e}", path.display());
                    }
                }
                continue;
            }
            let names = names
                .get_or_insert_with(|| self.list().into_iter().map(|e| e.known_as()).collect());
            let taken = Preset::from_json(s.text)
                .is_ok_and(|p| names.iter().any(|n| same_name(n, &p.name)));
            let path = path();
            if taken || path.exists() {
                seeded.push(s.stem.to_string());
            } else {
                wanted.push((s, path));
            }
        }
        seeded.extend(put_all(&wanted));
        if seeded.len() != known
            && let Err(e) = self.keep_seeded(&seeded)
        {
            log::warn!("presets {}: {e}", self.dir.join(SEEDED).display());
        }
    }

    /// The folder a shipped preset's group is kept in: a group of its
    /// name there already, in any case, else one of that name.
    fn shipped_dir(&self, s: &Shipped) -> PathBuf {
        self.group_dir(self.group_named(s.group).as_deref())
    }

    /// The names of the shipped presets the store is without: none of
    /// its presets goes by the shipped name, case aside. What a file
    /// under the shipped stem holds does not count: one the user has
    /// filled with a preset of another name, or one that will not
    /// read, leaves the shipped preset missing. In [`SHIPPED`]'s order.
    pub fn missing_shipped(&self) -> Vec<String> {
        let list = self.list();
        shipped_presets()
            .iter()
            .filter(|p| !list.iter().any(|e| same_name(&e.known_as(), &p.name)))
            .map(|p| p.name.clone())
            .collect()
    }

    /// Put back every shipped preset the store is without
    /// ([`Store::missing_shipped`]), in its group, and say which, by
    /// name.
    ///
    /// The way back from [`Store::seed`]'s "one binned stays binned":
    /// asked for, the binned ones return. Nothing is overwritten: a
    /// shipped stem whose file is there already, whatever it holds,
    /// sends the preset to the first free `stem-2`, `stem-3`. So a
    /// second run does nothing. Every shipped stem is on the `seeded`
    /// record after, as a seed would leave it, so a later seed writes
    /// none of them again.
    pub fn restore_shipped(&self) -> Result<Vec<String>> {
        std::fs::create_dir_all(&self.dir)?;
        let missing = self.missing_shipped();
        let was = self.seeded();
        let mut seeded = was.clone();
        for (s, preset) in SHIPPED.iter().zip(shipped_presets()) {
            if missing.contains(&preset.name) {
                put(&free_file(&self.shipped_dir(s), s.stem), s.text)?;
            }
            if !seeded.iter().any(|have| have == s.stem) {
                seeded.push(s.stem.to_string());
            }
        }
        if seeded != was {
            self.keep_seeded(&seeded)?;
        }
        Ok(missing)
    }

    /// The stems on the `seeded` record; none without a record.
    fn seeded(&self) -> Vec<String> {
        std::fs::read_to_string(self.dir.join(SEEDED))
            .map(|t| {
                t.lines()
                    .map(|l| l.trim().to_string())
                    .filter(|l| !l.is_empty())
                    .collect()
            })
            .unwrap_or_default()
    }

    fn keep_seeded(&self, seeded: &[String]) -> std::io::Result<()> {
        let text = seeded.join("\n") + "\n";
        crate::rewrite_synced(&self.dir.join(SEEDED), text.as_bytes())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Learned, WhiteBalance};

    /// The highlight fill goes with the Demosaic section and with no
    /// other section or part: a preset, a copy sheet, a paste, or a
    /// sync carries it only where Demosaic is chosen, and then on or
    /// off, a version this build lacks as it is. A preset saved without
    /// a say leaves Demosaic, and so the fill, behind.
    #[test]
    fn the_highlight_fill_goes_with_the_demosaic_alone() {
        let mut from = Edit::default();
        from.light.exposure = 0.5;
        from.highlight_fill = Some("hl-1".into());
        from.adjustments.push(crate::Adjustment {
            id: 1,
            ..Default::default()
        });
        let others: Vec<Section> = Section::ALL
            .iter()
            .copied()
            .filter(|s| *s != Section::Demosaic)
            .collect();
        let without = Choice {
            sections: others.clone(),
            parts: Part::ALL.to_vec(),
            masks: None,
            masks_land: Masks::Replace,
        };
        let kept = Edit {
            highlight_fill: Some("hl-9".into()),
            ..Edit::default()
        };
        let defaults: Vec<Section> = Section::ALL
            .iter()
            .copied()
            .filter(|s| s.by_default())
            .collect();
        let behind = [
            Preset::from_edit("Default", &from, &defaults),
            Preset::from_choice("Others", &from, &without),
            Preset::between_frames(&from, &without),
            Preset::of_mask(&from, 1),
        ];
        for p in &behind {
            assert_eq!(p.edit.highlight_fill, None, "{:?}", p.sections);
            assert!(!p.to_json().contains("highlight_fill"));
            assert_eq!(p.applied(&Edit::default()).highlight_fill, None);
            assert_eq!(p.applied(&kept).highlight_fill.as_deref(), Some("hl-9"));
        }
        let all = Choice {
            sections: Section::ALL.to_vec(),
            ..without.clone()
        };
        let carried = [
            Preset::from_edit("All", &from, Section::ALL),
            Preset::from_choice("All", &from, &all),
            Preset::between_frames(&from, &all),
            Preset::between_frames(&from, &Choice::whole(&[Section::Demosaic])),
        ];
        for p in &carried {
            assert_eq!(p.edit.highlight_fill.as_deref(), Some("hl-1"));
            let read = Preset::from_json(&p.to_json()).unwrap();
            assert_eq!(read.edit.highlight_fill.as_deref(), Some("hl-1"));
            assert_eq!(
                p.applied(&Edit::default()).highlight_fill.as_deref(),
                Some("hl-1")
            );
            assert_eq!(p.applied(&kept).highlight_fill.as_deref(), Some("hl-1"));
            assert!(p.is_applied(&p.applied(&kept)));
            assert!(!p.is_applied(&kept));
        }
        // Off is carried as off: it turns the fill off where it lands.
        let off = Preset::between_frames(&Edit::default(), &Choice::whole(&[Section::Demosaic]));
        assert_eq!(off.applied(&kept).highlight_fill, None);
        for s in Section::ALL {
            let mut onto = from.clone();
            onto.highlight_fill = None;
            assert_eq!(
                s.same(&from, &onto),
                *s != Section::Demosaic,
                "{s:?} reads the fill"
            );
        }
        for p in Part::ALL {
            let mut onto = Edit::default();
            p.copy(&from, &mut onto);
            assert_eq!(onto.highlight_fill, None, "{p:?}");
        }
    }

    /// A DCP named with the tone curve's switch on, laid where the
    /// profile has no curve (stripped of it, or not in the directory):
    /// the switch is dropped, so the frame's edit, its develop key, and
    /// its history do not move for nothing. Where the profile carries
    /// one, the switch lands.
    #[test]
    fn the_tone_curve_switch_is_laid_only_on_a_profile_with_a_curve() {
        use crate::Line;
        use crate::camera::{Camera, ProfileChoice};
        use std::sync::Arc;
        struct Store {
            curve: bool,
        }
        impl crate::Loader for Store {
            fn profile(&self, name: &str) -> Option<Arc<greycard_core::color::Profile>> {
                if name != "Natural" {
                    return None;
                }
                let bytes = greycard_core::testing::dcp::synthetic();
                let mut dcp = greycard_core::dcp::Dcp::from_bytes(&bytes).unwrap();
                if !self.curve {
                    dcp.tone_curve = None;
                }
                Some(Arc::new(dcp.profile().unwrap()))
            }
            fn look(
                &self,
                _: &str,
                _: f32,
                _: crate::DisplayCurve,
            ) -> Option<greycard_core::lut::Look> {
                None
            }
        }
        let camera = |name: &str, tone_curve| Camera {
            profile: ProfileChoice::Named(name.into()),
            look_table: true,
            tone_curve,
        };
        let on = |name: &str| {
            Preset::from_edit(
                "Curve",
                &Edit {
                    camera: camera(name, true),
                    ..Edit::default()
                },
                &[Section::Camera],
            )
        };
        let frame = Edit {
            camera: camera("Natural", false),
            ..Edit::default()
        };
        for (store, name) in [
            (Store { curve: false }, "Natural"),
            (Store { curve: true }, "Missing"),
        ] {
            let laid = on(name).settled(&store).applied(&frame);
            assert!(!laid.camera.tone_curve, "{name}");
            if name == "Natural" {
                assert_eq!(laid, frame, "the edit does not move");
                assert_eq!(
                    laid.develop_key_with(&[], None),
                    frame.develop_key_with(&[], None)
                );
                let mut line = Line::of(frame.clone(), 0).unwrap();
                assert!(
                    !line.record_as(laid, Some("Preset Curve".into()), 0),
                    "no history step"
                );
            }
        }
        let laid = on("Natural")
            .settled(&Store { curve: true })
            .applied(&frame);
        assert!(laid.camera.tone_curve, "a curve to render with");
    }

    /// Every door that lays a Camera section naming a DCP on a frame
    /// turns its look table on, whatever the frame had and whatever the
    /// source says, so one preset over a batch lands one way; the
    /// preset then reads as applied. An undo gives the frame its switch
    /// back.
    #[test]
    fn a_dcp_through_any_door_comes_with_its_look_table() {
        use crate::Line;
        use crate::camera::{Camera, ProfileChoice};
        let named = |name: &str, look_table| Camera {
            profile: ProfileChoice::Named(name.into()),
            look_table,
            tone_curve: false,
        };
        let edit_on = |camera: Camera| Edit {
            camera,
            ..Edit::default()
        };
        // An old preset (no switch in its file) onto a frame on the
        // file's own profile, and onto an old frame on another DCP.
        let old_preset = Preset::from_json(
            r#"{"version": 8, "name": "Old", "sections": ["camera"],
                "edit": {"version": 8, "camera": {"profile": "Natural"}}}"#,
        )
        .unwrap();
        assert!(!old_preset.edit.camera.look_table);
        for frame in [Edit::default(), edit_on(named("Vivid", false))] {
            let after = old_preset.applied(&frame);
            assert_eq!(after.camera, named("Natural", true));
        }
        // Onto an old frame on the same profile too, and from a
        // source that has the table.
        let old_frame = edit_on(named("Natural", false));
        assert!(!old_preset.is_applied(&old_frame));
        let after = old_preset.applied(&old_frame);
        assert_eq!(after.camera, named("Natural", true));
        assert!(old_preset.is_applied(&after));
        let new_preset =
            Preset::from_edit("New", &edit_on(named("Natural", true)), &[Section::Camera]);
        assert_eq!(
            new_preset.applied(&old_frame).camera,
            named("Natural", true)
        );
        assert!(new_preset.is_applied(&after));
        // The file's own profile has no table.
        let own = Preset::from_edit("Own", &Edit::default(), &[Section::Camera]);
        assert_eq!(own.applied(&old_frame).camera, Camera::default());
        assert!(own.is_applied(&Edit::default()));

        // A paste or a sync: the section copied from another frame's
        // edit, an old one among them.
        let mut onto = Edit::default();
        let paste = Preset::from_choice("Paste", &old_frame, &Choice::whole(&[Section::Camera]));
        paste.apply(&mut onto);
        assert_eq!(onto.camera, named("Natural", true));
        let mut onto = edit_on(named("Vivid", false));
        Section::Camera.copy(&old_frame, &mut onto);
        assert_eq!(onto.camera, named("Natural", true));

        // An undo restores the switch as it was; a snapshot restores
        // the edit whole too, through the same record.
        let mut line = Line {
            current: old_frame.clone(),
            ..Line::default()
        };
        assert!(line.record(old_preset.applied(&edit_on(named("Vivid", false))), 0));
        assert!(line.record(edit_on(named("Vivid", false)), 0));
        assert!(line.record(old_preset.applied(&line.current.clone()), 0));
        assert!(line.current.camera.look_table);
        assert!(line.undo());
        assert_eq!(line.current.camera, named("Vivid", false));
        assert!(line.undo() && line.undo());
        assert_eq!(line.current.camera, named("Natural", false));
    }

    fn dir(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("greycard-preset-{tag}-{}", std::process::id()));
        greycard_core::testing::remove_dir_retry(&d);
        d
    }

    /// A lens picked by hand goes with the profile's part and with the
    /// whole section, as the profile's switch does.
    #[test]
    fn a_picked_lens_travels_with_the_profile() {
        let mut from = Edit::default();
        from.lens.chosen = crate::LensChoice::Lcp("a.lcp".into());
        let mut onto = Edit::default();
        Part::LensProfile.copy(&from, &mut onto);
        assert_eq!(onto.lens.chosen, from.lens.chosen);
        let mut onto = Edit::default();
        Section::Lens.copy(&from, &mut onto);
        assert_eq!(onto.lens.chosen, from.lens.chosen);
        let mut onto = Edit::default();
        Part::LensVignetting.copy(&from, &mut onto);
        assert!(onto.lens.chosen.is_from_file());
    }

    /// The aberration's mode goes with either half of it, and neither
    /// half from an edit with no mode starts an automatic correction
    /// that was off, unless its switch asks for one.
    #[test]
    fn a_lens_mode_travels_with_its_parts() {
        use crate::LensMode;
        let in_mode = |mode| {
            let mut e = Edit::default();
            e.lens.ca_mode = mode;
            e
        };
        let mut onto = Edit::default();
        Part::LensChromaticAberration.copy(&in_mode(Some(LensMode::Manual)), &mut onto);
        assert!(!onto.lens.measures_ca());
        let mut unswitched = Edit::default();
        unswitched.lens.chromatic_aberration = false;
        Part::LensChromaticAberration.copy(&unswitched, &mut onto);
        assert!(!onto.lens.measures_ca(), "still by hand");
        Part::LensChromaticAberration.copy(&Edit::default(), &mut onto);
        assert!(onto.lens.measures_ca(), "asked for");
        let mut amounts = Edit::default();
        amounts.lens.ca_red = 0.002;
        for (had, measures) in [
            (None, true),
            (Some(LensMode::Auto), true),
            (Some(LensMode::Manual), false),
        ] {
            let mut onto = in_mode(had);
            Part::LensManualChromaticAberration.copy(&amounts, &mut onto);
            assert!(onto.lens.manual_ca().is_some(), "{had:?}");
            assert_eq!(onto.lens.measures_ca(), measures, "{had:?}");
        }
    }

    /// The shipped preset of this stem.
    fn shipped(stem: &str) -> Preset {
        let s = SHIPPED.iter().find(|s| s.stem == stem).expect("shipped");
        Preset::from_json(s.text).expect("it reads")
    }

    /// Every shipped preset reads, under this build's schema, with a
    /// name no other has, nor any of the three we shipped before, in a
    /// group a folder can be named for.
    #[test]
    fn every_shipped_preset_reads_under_a_name_of_its_own() {
        let mut names: Vec<String> = ["Muted Slide", "Red-Filter Mono", "Warm Negative"]
            .map(String::from)
            .to_vec();
        let mut stems = vec!["muted-slide", "red-filter-mono", "warm-negative"];
        for s in SHIPPED {
            let p = Preset::from_json(s.text).unwrap_or_else(|e| panic!("{}: {e}", s.stem));
            assert_eq!(shown_name(&p.name), p.name);
            assert!(!p.name.trim().is_empty(), "{}", s.stem);
            assert!(
                !names.iter().any(|n| same_name(n, &p.name)),
                "{} twice",
                p.name
            );
            assert!(!stems.contains(&s.stem), "{} twice", s.stem);
            assert_eq!(group_folder(s.group).as_deref(), Some(s.group));
            // Our spelling, in the names of its masks too.
            let shown = std::iter::once(&p.name).chain(p.edit.adjustments.iter().map(|a| &a.name));
            for name in shown {
                let name = name.to_lowercase();
                for british in ["colour", "polaris", "solaris", "centre", "gray"] {
                    assert!(!name.contains(british), "{name}");
                }
            }
            names.push(p.name);
            stems.push(s.stem);
        }
    }

    /// Every section and part a shipped file lists is one this build
    /// knows, and what its edit sets is listed: a misspelt one would
    /// be read past in silence. Each but Diffusion's, which go over
    /// another, carries Black and white, on or off, so a color one laid
    /// over a black and white one brings the color back.
    #[test]
    fn a_shipped_preset_carries_what_its_file_sets() {
        // What a section left out of a file reads as.
        let bare = Edit::default().with_left_out();
        for s in SHIPPED {
            let p = Preset::from_json(s.text).unwrap();
            let file: serde_json::Value = serde_json::from_str(s.text).unwrap();
            let listed = |key: &str| -> Vec<String> {
                let list = file.get(key).and_then(|v| v.as_array());
                list.into_iter()
                    .flatten()
                    .map(|v| v.as_str().unwrap().to_string())
                    .collect()
            };
            for name in listed("sections") {
                let section = Section::from_name(&name);
                assert!(
                    section.is_some_and(|x| p.sections.contains(&x)),
                    "{}: {name}",
                    p.name
                );
            }
            for name in listed("parts") {
                let part = Part::from_name(&name);
                assert!(
                    part.is_some_and(|x| p.parts.contains(&x)),
                    "{}: {name}",
                    p.name
                );
            }
            for section in Section::ALL {
                if p.sections.contains(section) {
                    continue;
                }
                // The edit put back at the carried parts is bare.
                let mut rest = p.edit.clone();
                for part in section.parts().filter(|x| p.parts.contains(x)) {
                    part.copy(&bare, &mut rest);
                }
                assert!(
                    section.same(&rest, &bare),
                    "{}: {} is set and not carried",
                    p.name,
                    section.name()
                );
            }
            assert_eq!(
                p.sections.contains(&Section::BlackWhite),
                s.group != "Diffusion",
                "{}",
                p.name
            );
        }
    }

    /// No shipped preset needs a file of the user's or belongs to one
    /// picture or camera: no look or LUT, no camera profile or lens, no
    /// white balance, no crop, and no path in its text. Its masks have
    /// only the shapes a frame can have for itself.
    #[test]
    fn a_shipped_preset_needs_nothing_of_the_users() {
        for s in SHIPPED {
            let p = Preset::from_json(s.text).unwrap();
            for not in [
                Section::Look,
                Section::Camera,
                Section::Lens,
                Section::WhiteBalance,
                Section::Demosaic,
                Section::Crop,
            ] {
                assert!(
                    !p.sections.contains(&not) && !p.parts.iter().any(|x| x.section() == not),
                    "{} carries {}",
                    p.name,
                    not.name()
                );
            }
            assert!(p.edit.look_lut.lut.is_none(), "{}", p.name);
            assert!(
                !s.text.contains('/') && !s.text.contains('\\'),
                "{}",
                p.name
            );
            for c in p.edit.adjustments.iter().flat_map(|a| &a.mask.components) {
                assert!(
                    matches!(
                        c.shape,
                        crate::mask::Shape::Sky { .. }
                            | crate::mask::Shape::Landscape { .. }
                            | crate::mask::Shape::Depth { .. }
                            | crate::mask::Shape::Luminance { .. }
                    ) && !c.shape.is_unknown(),
                    "{}: {}",
                    p.name,
                    c.shape.name()
                );
            }
        }
    }

    /// The presets whose masks a model makes, by name: what the guide
    /// says of them follows this list.
    #[test]
    fn the_shipped_presets_with_masks_are_these() {
        let masked: Vec<&str> = SHIPPED
            .iter()
            .filter(|s| {
                !Preset::from_json(s.text)
                    .unwrap()
                    .edit
                    .adjustments
                    .is_empty()
            })
            .map(|s| s.stem)
            .collect();
        assert_eq!(
            masked,
            [
                "instant-flash",
                "blue-and-yellow-polarizer-blue",
                "blue-and-yellow-polarizer-gold",
                "fog"
            ]
        );
    }

    /// A shipped preset as an earlier build might have had it, and as
    /// it is.
    fn brought_up() -> (Shipped, Shipped) {
        let now = SHIPPED[0];
        let text: &'static str = Box::leak(now.text.replace("0.", "0.0").into_boxed_str());
        assert_ne!(text, now.text);
        (Shipped { text, ..now }, now)
    }

    /// A seeded copy still as an earlier build wrote it takes this
    /// build's, in its group; one the user changed stands.
    #[test]
    fn an_untouched_copy_of_an_earlier_shipped_preset_is_brought_up() {
        let d = dir("seed-superseded");
        let store = Store::at(d.clone());
        let (old, now) = brought_up();
        store.seed_from(&[old], &[]);
        let path = d.join(now.group).join(format!("{}.{EXTENSION}", now.stem));
        assert_eq!(std::fs::read_to_string(&path).unwrap(), old.text);
        store.seed_from(&[now], &[old]);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), now.text);

        // Changed by the user: left as it is.
        let mine = old.text.replace("0.0", "0.1");
        std::fs::write(&path, &mine).unwrap();
        store.seed_from(&[now], &[old]);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), mine);
        greycard_core::testing::remove_dir_retry(&d);
    }

    /// Every shipped preset is seeded once, each in its group, into a
    /// new store and into one the user already had, and a binned one,
    /// or one moved to another group, stays so.
    #[test]
    fn the_shipped_presets_are_seeded_once_each() {
        let d = dir("seed");
        let store = Store::at(d.clone());
        store.seed();
        let list = store.list();
        assert_eq!(list.len(), SHIPPED.len());
        for s in SHIPPED {
            let e = store.find(&shipped(s.stem).name).unwrap();
            assert_eq!(store.group_of(&e.path).as_deref(), Some(s.group));
            assert_eq!(std::fs::read_to_string(&e.path).unwrap(), s.text);
        }

        // Bin one and move another, and seed again: they are on the
        // record, so neither is put back where it was.
        store.remove(&store.find("Fog").unwrap()).unwrap();
        let moved = store
            .move_to(&store.find("Sepia").unwrap(), Some("Mine"))
            .unwrap();
        store.seed();
        assert_eq!(store.list().len(), SHIPPED.len() - 1);
        assert!(store.find("Fog").is_none());
        assert_eq!(store.find("Sepia").unwrap().path, moved);
        greycard_core::testing::remove_dir_retry(&d);
    }

    /// A shipped file in the contributor's own spelling, as their
    /// repository has it.
    fn in_their_spelling(stem: &str) -> String {
        let s = SHIPPED.iter().find(|s| s.stem == stem).unwrap();
        s.text
            .replace("Autumn Color", "Autumn Colour")
            .replace("Polarizer", "Polariser")
            .replace("Color Infrared", "Colour Infrared")
            .replace("Solarized", "Solarised")
    }

    /// Their copy of a preset we ship, brought in before we did, is the
    /// same preset, whatever its spelling: ours is not put beside it,
    /// nor called missing. One the user changed is their own.
    #[test]
    fn the_contributors_own_copies_are_not_doubled() {
        let d = dir("seed-theirs");
        let store = Store::at(d.clone());
        let theirs = [
            ("autumn-color", "Autumn Colour"),
            (
                "blue-and-yellow-polarizer-blue",
                "Blue and Yellow Polariser Blue",
            ),
            (
                "blue-and-yellow-polarizer-gold",
                "Blue and Yellow Polariser Gold",
            ),
            ("false-color-infrared", "False Colour Infrared"),
            ("solarized", "Solarised"),
        ];
        std::fs::create_dir_all(d.join("Theirs")).unwrap();
        for (stem, name) in theirs {
            let text = in_their_spelling(stem);
            let read = Preset::from_json(&text).unwrap();
            assert_eq!(read.name, name);
            assert_eq!(read.shipped_name(), Some(shipped(stem).name.as_str()));
            assert!(!read.is_shipped(), "theirs to rename");
            std::fs::write(d.join("Theirs").join(format!("{stem}.gcp")), text).unwrap();
        }
        store.seed();
        assert_eq!(store.list().len(), SHIPPED.len());
        assert!(store.find("Autumn Color").is_none());
        assert!(store.missing_shipped().is_empty());
        let mut changed = Preset::from_json(&in_their_spelling("autumn-color")).unwrap();
        changed.edit.light.exposure += 0.1;
        assert_eq!(changed.shipped_name(), None);
        greycard_core::testing::remove_dir_retry(&d);
    }

    /// A store from before these shipped: the three an earlier build
    /// put there stay as they are, the user's own now, to rename and to
    /// remove for good. A preset of the user's with a shipped name, in
    /// any group and any case, stands, and ours is not put beside it;
    /// nor is a file of theirs in our place written over. A group of
    /// theirs in another case is the group.
    #[test]
    fn a_store_from_before_keeps_what_it_has() {
        let d = dir("seed-existing");
        let store = Store::at(d.clone());
        let old = r#"{"name": "Muted Slide", "sections": ["light"], "edit": {"light": {"exposure": 1.0}}}"#;
        std::fs::create_dir_all(d.join("landscape")).unwrap();
        std::fs::write(d.join("muted-slide.gcp"), old).unwrap();
        // One binned in the earlier build.
        store
            .keep_seeded(&["muted-slide".into(), "warm-negative".into()])
            .unwrap();
        let mut edit = Edit::default();
        edit.light.exposure = 0.3;
        let theirs = Preset::from_edit("FOG", &edit, &[Section::Light]);
        theirs.save_to(&d.join("Weather").join("mine.gcp")).unwrap();
        std::fs::create_dir_all(d.join("Vintage")).unwrap();
        std::fs::write(d.join("Vintage").join("old-postcard.gcp"), "not a preset").unwrap();
        for _ in 0..2 {
            store.seed();
            assert_eq!(
                std::fs::read_to_string(d.join("muted-slide.gcp")).unwrap(),
                old
            );
            assert!(store.find("Warm Negative").is_none(), "binned stays so");
            assert_eq!(store.find("fog").unwrap().preset, theirs);
            assert_eq!(
                std::fs::read_to_string(d.join("Vintage").join("old-postcard.gcp")).unwrap(),
                "not a preset"
            );
            // Fog and Old Postcard are the two not put there.
            assert_eq!(store.list().len(), SHIPPED.len() - 2 + 2);
            let clear = store.find("Clear Day").unwrap();
            assert_eq!(store.group_of(&clear.path).as_deref(), Some("landscape"));
        }
        assert!(!store.find("Muted Slide").unwrap().preset.is_shipped());
        assert_eq!(store.missing_shipped(), ["Old Postcard"]);
        greycard_core::testing::remove_dir_retry(&d);
    }

    /// A binned shipped preset comes back to its group when asked for,
    /// once, and the seed's record still keeps it from being written
    /// twice.
    #[test]
    fn a_binned_shipped_preset_is_restored_when_asked() {
        let d = dir("restore");
        let store = Store::at(d.clone());
        store.seed();
        assert!(store.missing_shipped().is_empty());
        assert_eq!(store.restore_shipped().unwrap(), Vec::<String>::new());

        // The whole of a group, whose folder goes with the last.
        for name in ["Black Mist", "Golden Mist", "Sepia"] {
            store.remove(&store.find(name).unwrap()).unwrap();
        }
        assert!(!d.join("Diffusion").exists());
        let gone = ["Sepia", "Black Mist", "Golden Mist"];
        assert_eq!(store.missing_shipped(), gone);
        assert_eq!(store.restore_shipped().unwrap(), gone);
        assert!(store.missing_shipped().is_empty());
        assert_eq!(store.list().len(), SHIPPED.len());
        let back = store.find("Sepia").unwrap();
        assert_eq!(back.path, d.join("Black and White").join("sepia.gcp"));
        assert_eq!(back.preset, shipped("sepia"), "as shipped");

        // Again: nothing to do, and nothing written twice by a seed.
        assert!(store.restore_shipped().unwrap().is_empty());
        store.seed();
        assert_eq!(store.list().len(), SHIPPED.len());
        let record = std::fs::read_to_string(d.join(SEEDED)).unwrap();
        for s in SHIPPED {
            assert_eq!(
                record.lines().filter(|l| *l == s.stem).count(),
                1,
                "{}",
                s.stem
            );
        }
        greycard_core::testing::remove_dir_retry(&d);
    }

    /// A restore writes over nothing of the user's. A preset of a
    /// shipped name counts as the shipped one; a file under a shipped
    /// stem that holds another name, or will not read, does not, and
    /// the shipped preset goes beside it under a free stem.
    #[test]
    fn a_restore_overwrites_nothing_of_the_users() {
        let d = dir("restore-theirs");
        let store = Store::at(d.clone());
        // A store from before anything was seeded: no record at all.
        let vintage = d.join("Vintage");
        std::fs::create_dir_all(&vintage).unwrap();
        std::fs::write(
            vintage.join("old-postcard.gcp"),
            r#"{"name": "My Postcard", "sections": ["light"], "edit": {"light": {"exposure": 1.0}}}"#,
        )
        .unwrap();
        std::fs::write(vintage.join("nostalgia-matte.gcp"), "not a preset").unwrap();
        let mut edit = Edit::default();
        edit.light.exposure = -0.5;
        let mine = store
            .save(&Preset::from_edit("sepia", &edit, &[Section::Light]))
            .unwrap();

        assert_eq!(store.restore_shipped().unwrap().len(), SHIPPED.len() - 1);
        assert!(store.missing_shipped().is_empty());
        let theirs = Preset::load(&vintage.join("old-postcard.gcp")).unwrap();
        assert_eq!(theirs.name, "My Postcard", "the stem's file stands");
        assert_eq!(
            std::fs::read_to_string(vintage.join("nostalgia-matte.gcp")).unwrap(),
            "not a preset",
            "an unreadable one stands too"
        );
        let beside = Preset::load(&vintage.join("old-postcard-2.gcp")).unwrap();
        assert_eq!(beside.name, "Old Postcard");
        let beside = Preset::load(&vintage.join("nostalgia-matte-2.gcp")).unwrap();
        assert_eq!(beside.name, "Nostalgia Matte");
        let kept = Preset::load(&mine).unwrap();
        assert_eq!(kept.edit.light.exposure, -0.5, "the name's file stands");
        assert_eq!(store.list().len(), SHIPPED.len() + 1);

        // Nothing more to do, and every stem is on the record now, so
        // a seed adds nothing either.
        assert!(store.restore_shipped().unwrap().is_empty());
        store.seed();
        assert_eq!(store.list().len(), SHIPPED.len() + 1);
        greycard_core::testing::remove_dir_retry(&d);
    }

    #[test]
    fn a_preset_carries_its_sections_and_no_more() {
        let mut edit = Edit::default();
        edit.light.exposure = 1.5;
        edit.vignette.amount = -1.0;
        edit.vignette.place = crate::vignette::Place::Display;
        edit.white_balance = WhiteBalance::Custom {
            temperature: 3200.0,
            tint: 0.0,
        };
        edit.noise.learned = Learned::Best;
        let preset = Preset::from_edit(
            " Warm ",
            &edit,
            &[Section::Vignette, Section::Light, Section::Light],
        );
        assert_eq!(preset.name, "Warm");
        // In the panel's order, each once.
        assert_eq!(preset.sections, vec![Section::Light, Section::Vignette]);
        assert_eq!(preset.edit.light.exposure, 1.5);
        assert_eq!(preset.edit.vignette.amount, -1.0);
        assert_eq!(
            preset.edit.white_balance,
            WhiteBalance::AsShot,
            "not chosen"
        );
        assert_eq!(preset.edit.noise, crate::Noise::default());

        // Laid over another edit, the sections replace and the rest stays.
        let mut other = Edit::default();
        other.light.exposure = -2.0;
        other.grain.amount = 0.3;
        other.white_balance = WhiteBalance::Custom {
            temperature: 6500.0,
            tint: 0.01,
        };
        assert!(!preset.is_applied(&other));
        let out = preset.applied(&other);
        assert_eq!(out.light.exposure, 1.5);
        assert_eq!(out.vignette.amount, -1.0);
        assert_eq!(out.vignette.place, crate::vignette::Place::Display);
        assert_eq!(out.grain.amount, 0.3);
        assert!(
            matches!(out.white_balance, WhiteBalance::Custom { temperature, .. } if temperature == 6500.0)
        );
        assert!(preset.is_applied(&out));

        // The JSON says what is carried, and reads back.
        let json = preset.to_json();
        assert!(json.contains("\"vignette\""), "{json}");
        assert_eq!(Preset::from_json(&json).unwrap(), preset);
    }

    #[test]
    fn the_noise_section_carries_the_profiled_pass_not_the_learned_blend() {
        // A picture edited with the learned denoiser on, at whatever
        // blend its ISO gave it.
        let mut edit = Edit::default();
        edit.noise.profiled = true;
        edit.noise.strength = 1.8;
        edit.noise.learned = Learned::Best;
        edit.noise.learned_strength = 0.35;
        let preset = Preset::from_edit("Denoise", &edit, &[Section::Noise]);
        // The profiled pass comes across; the learned tier and its
        // blend do not, since they are the file's own (its ISO), not
        // the preset's.
        assert!(preset.edit.noise.profiled);
        assert_eq!(preset.edit.noise.strength, 1.8);
        assert_eq!(preset.edit.noise.learned, crate::Noise::default().learned);
        assert_eq!(
            preset.edit.noise.learned_strength,
            crate::Noise::default().learned_strength
        );

        // Laid over a file whose blend already follows its own ISO,
        // with its own tier chosen, applying the preset leaves both
        // alone.
        let mut other = Edit::default();
        other.noise.learned = Learned::Balanced;
        other.noise.learned_strength = crate::Noise::blend_for_iso(Some(100));
        let out = preset.applied(&other);
        assert!(out.noise.profiled);
        assert_eq!(out.noise.strength, 1.8);
        assert_eq!(out.noise.learned, Learned::Balanced, "the file's own tier");
        assert_eq!(
            out.noise.learned_strength,
            crate::Noise::blend_for_iso(Some(100)),
            "the file's own ISO blend, not stamped by the preset"
        );

        // The save sheet's "changed from default" check agrees: a
        // fresh file's ISO-driven blend alone does not make the
        // Noise section look worth saving.
        let mut iso_only = Edit::default();
        iso_only.noise.learned_strength = crate::Noise::blend_for_iso(Some(100));
        assert!(Section::Noise.same(&iso_only, &Edit::default()));
    }

    #[test]
    fn a_quick_brush_copy_detaches_only_on_collision() {
        let brush = crate::brush::QuickBrush {
            id: "midtones-minus".into(),
            radius: 0.2,
            opacity: 0.4,
            ..Default::default()
        };
        let mut source = Edit::default();
        source.adjustments.push(crate::Adjustment {
            id: 1,
            name: "Darker".into(),
            quick_brush: Some(brush.clone()),
            ..Default::default()
        });
        let mut duplicate = source.clone();
        duplicate.duplicate_mask(0).unwrap();
        assert_eq!(duplicate.adjustments[0].quick_brush, Some(brush.clone()));
        assert!(duplicate.same_brush_settings(&source));
        assert_eq!(duplicate.adjustments[1].quick_brush, None);

        let copied = Preset::of_mask(&source, 1);
        let mut fresh_source = source.clone();
        fresh_source.adjustments[0]
            .quick_brush
            .as_mut()
            .unwrap()
            .fresh = true;
        let fresh_copy = Preset::of_mask(&fresh_source, 1);
        assert!(
            !fresh_copy.edit.adjustments[0]
                .quick_brush
                .as_ref()
                .unwrap()
                .fresh
        );
        let mut ordinary = source.clone();
        ordinary.adjustments[0].quick_brush = None;
        copied.apply(&mut ordinary);
        assert_eq!(ordinary.adjustments.len(), 2);
        assert!(ordinary.adjustments[1].quick_brush.is_some());
        let mut target = Edit::default();
        copied.apply(&mut target);
        assert_eq!(target.adjustments[0].quick_brush, Some(brush));
        assert!(target.same_brush_settings(&source));
        target.adjustments[0].name = "Modified".into();
        copied.apply(&mut target);
        assert_eq!(target.adjustments.len(), 2);
        assert_eq!(target.adjustments[1].quick_brush, None);
        copied.apply(&mut target);
        assert_eq!(target.adjustments.len(), 2);
    }

    #[test]
    fn adjustments_come_with_fresh_ids() {
        let mut edit = Edit::default();
        for id in [7, 9] {
            edit.adjustments.push(crate::Adjustment {
                id,
                name: format!("Mask {id}"),
                ..Default::default()
            });
        }
        // A mask with a shape switched off carries the switch: the
        // preset lays down the mask as it was edited, not as it would
        // read with every shape on.
        edit.adjustments[0].mask.components = vec![
            crate::mask::Component::default(),
            crate::mask::Component {
                mode: crate::mask::Mode::Subtract,
                enabled: false,
                ..Default::default()
            },
        ];
        let preset = Preset::from_edit("Masks", &edit, &[Section::Adjustments]);
        let mut onto = Edit::default();
        onto.adjustments.push(crate::Adjustment {
            id: 3,
            name: "Old".into(),
            ..Default::default()
        });
        preset.apply(&mut onto);
        let ids: Vec<u64> = onto.adjustments.iter().map(|a| a.id).collect();
        assert_eq!(ids, vec![1, 2]);
        assert_eq!(onto.adjustments[1].name, "Mask 9");
        assert_eq!(onto.next_id(), 3);
        let carried = &onto.adjustments[0].mask.components;
        assert!(carried[0].enabled);
        assert!(!carried[1].enabled);
    }

    #[test]
    fn one_mask_copied_joins_another_edit_once() {
        use crate::mask::{Component, Shape};
        let mut edit = Edit::default();
        edit.light.exposure = 1.0;
        for (id, shape) in [(2, Shape::Subject { fine: false }), (5, Shape::skin())] {
            let mut look = crate::Look::default();
            look.light.exposure = -0.5;
            edit.adjustments.push(crate::Adjustment {
                id,
                name: format!("{} {id}", shape.name()),
                mask: crate::Mask {
                    components: vec![Component {
                        shape,
                        ..Default::default()
                    }],
                    invert: false,
                    ..Default::default()
                },
                look,
                ..Default::default()
            });
        }
        // The copy: that mask and nothing else of the edit.
        let copied = Preset::of_mask(&edit, 5);
        assert_eq!(copied.sections, [Section::Adjustments]);
        assert_eq!(copied.edit.light.exposure, Edit::default().light.exposure);
        assert_eq!(copied.edit.adjustments.len(), 1);
        assert_eq!(copied.edit.adjustments[0].name, "Color 5");
        // Pasted: after the other edit's own, under the next id, its
        // shapes, look and name as copied, the rest untouched.
        let mut onto = Edit::default();
        onto.light.exposure = 0.3;
        onto.adjustments.push(crate::Adjustment {
            id: 3,
            name: "Mine".into(),
            ..Default::default()
        });
        copied.apply(&mut onto);
        assert_eq!(onto.light.exposure, 0.3);
        let pasted = &onto.adjustments[1];
        assert_eq!((onto.adjustments[0].name.as_str(), pasted.id), ("Mine", 4));
        let source = &edit.adjustments[1];
        assert_eq!(
            (&pasted.name, &pasted.mask, &pasted.look),
            (&source.name, &source.mask, &source.look)
        );
        // A second paste adds nothing, nor one onto the edit it came from.
        let once = onto.clone();
        copied.apply(&mut onto);
        assert_eq!(onto, once);
        assert_eq!(copied.applied(&edit), edit);
        // An id the edit does not have carries no mask.
        assert_eq!(Preset::of_mask(&edit, 9).applied(&once), once);
        // A frame at the most masks a picture carries takes none more;
        // one short of it takes one of two.
        let mut full = Edit {
            adjustments: (1..=crate::MAX_MASKS as u64)
                .map(|id| crate::Adjustment {
                    id,
                    ..Default::default()
                })
                .collect(),
            ..Default::default()
        };
        assert_eq!(copied.applied(&full), full);
        full.adjustments.pop();
        let both = Preset::from_choice(
            "",
            &edit,
            &Choice {
                sections: vec![Section::Adjustments],
                masks_land: Masks::Join,
                ..Default::default()
            },
        );
        let took = both.applied(&full);
        assert_eq!(took.adjustments.len(), crate::MAX_MASKS);
        assert_eq!(took.adjustments.last().unwrap().name, "Subject 2");
    }

    #[test]
    fn an_old_presets_edit_is_migrated() {
        // Version 1's noise.enabled was the profiled denoiser's.
        let old = r#"{"version": 1, "name": "Clean", "sections": ["noise"],
                      "edit": {"noise": {"enabled": true, "strength": 2.0}}}"#;
        let p = Preset::from_json(old).unwrap();
        assert_eq!(p.version, VERSION);
        assert!(p.edit.noise.profiled);
        assert_eq!(p.edit.noise.strength, 2.0);
        // Unknown sections are dropped, and unknown fields ignored.
        let odd = r#"{"name": "X", "sections": ["light"], "edit": {}, "color": 3}"#;
        assert_eq!(
            Preset::from_json(odd).unwrap().sections,
            vec![Section::Light]
        );
        assert!(Preset::from_json(r#"{"version": 99, "edit": {"version": 99}}"#).is_err());
    }

    /// An edit with something set in every part of Light, Detail and
    /// Curves, so a part copied alone shows against the rest.
    fn busy() -> Edit {
        let mut e = Edit::default();
        e.light.exposure = 1.25;
        e.light.tone.contrast = 1.3;
        e.light.tone.highlights = -0.8;
        e.light.tone.midtones = 0.4;
        e.light.tone.shadows = 0.6;
        e.light.tone.whites = 0.2;
        e.light.tone.blacks = -0.1;
        e.detail.texture = 0.3;
        e.detail.clarity = 0.4;
        e.detail.structure = 0.6;
        e.detail.dehaze = 0.5;
        e.curves.red = vec![[0.0, 0.0], [0.5, 0.62], [1.0, 1.0]];
        e.curves.blue = vec![[0.0, 0.1], [1.0, 0.9]];
        e.curves.parametric.lights = 0.4;
        e
    }

    #[test]
    fn the_tint_s_switch_goes_with_its_section() {
        // Tint has no parts: the switch is carried and compared with
        // the hue and the amount, as a whole section's is.
        let from = Edit {
            tint: crate::Tint {
                enabled: false,
                ..crate::Tint::new(210.0, 0.4)
            },
            ..Edit::default()
        };
        let mut onto = Edit {
            tint: crate::Tint::new(210.0, 0.4),
            ..Edit::default()
        };
        assert!(!Section::Tint.same(&from, &onto), "only the switch differs");
        Section::Tint.copy(&from, &mut onto);
        assert!(!onto.tint.enabled);
        assert!(Section::Tint.same(&from, &onto));
    }

    #[test]
    fn a_part_carries_its_slider_and_leaves_the_rest_of_the_section() {
        let from = busy();
        let mut onto = Edit::default();
        onto.light.tone.shadows = -0.3;
        onto.detail.clarity = -0.2;
        onto.detail.enabled = false;
        onto.curves.blue = vec![[0.0, 0.0], [0.4, 0.3], [1.0, 1.0]];

        // Light's exposure alone.
        let choice = Choice {
            parts: vec![Part::LightExposure],
            ..Choice::default()
        };
        let p = Preset::from_choice("Exposure", &from, &choice);
        assert!(p.sections.is_empty());
        assert_eq!(p.parts, vec![Part::LightExposure]);
        let out = p.applied(&onto);
        assert_eq!(out.light.exposure, 1.25);
        let mut want = onto.clone();
        want.light.exposure = 1.25;
        assert_eq!(out, want, "nothing but the exposure moved");
        assert!(p.is_applied(&out));
        assert!(!p.is_applied(&onto));

        // Detail's Dehaze alone: Texture and Clarity are the frame's,
        // and so is the section's switch.
        let p = Preset::from_choice(
            "",
            &from,
            &Choice {
                parts: vec![Part::DetailDehaze],
                ..Choice::default()
            },
        );
        let out = p.applied(&onto);
        let mut want = onto.clone();
        want.detail.dehaze = 0.5;
        assert_eq!(out, want);
        assert!(!out.detail.enabled, "the switch goes only with the whole");

        // Structure alone, by its own name in the file.
        let p = Preset::from_choice(
            "",
            &from,
            &Choice {
                parts: vec![Part::DetailStructure],
                ..Choice::default()
            },
        );
        let out = p.applied(&onto);
        let mut want = onto.clone();
        want.detail.structure = 0.6;
        assert_eq!(out, want);
        assert_eq!(
            Part::from_name("detail.structure"),
            Some(Part::DetailStructure)
        );
        assert_eq!(Part::DetailStructure.title(), crate::STRUCTURE);

        // One curve: the red, and not the blue the frame has its own of.
        let p = Preset::from_choice(
            "",
            &from,
            &Choice {
                parts: vec![Part::CurvesRed],
                ..Choice::default()
            },
        );
        let out = p.applied(&onto);
        let mut want = onto.clone();
        want.curves.red = from.curves.red.clone();
        assert_eq!(out, want);
        assert_eq!(out.curves.parametric, onto.curves.parametric);

        // A part of a section chosen whole is the whole's already.
        let p = Preset::from_choice(
            "",
            &from,
            &Choice {
                sections: vec![Section::Detail],
                parts: vec![Part::DetailDehaze, Part::LightWhites, Part::LightWhites],
                ..Choice::default()
            },
        );
        assert_eq!(p.sections, vec![Section::Detail]);
        assert_eq!(p.parts, vec![Part::LightWhites]);
        let out = p.applied(&onto);
        assert_eq!(out.detail, from.detail);
        assert_eq!(out.light.tone.whites, 0.2);
        assert_eq!(out.light.exposure, onto.light.exposure);
    }

    /// Midtones goes with the whole of Light, a preset's or a sync's,
    /// and alone as its own part, through the file and back.
    #[test]
    fn midtones_goes_with_light_and_alone() {
        let from = busy();
        let mut onto = Edit::default();
        onto.light.tone.midtones = -1.0;
        let whole = Preset::from_edit("Light", &from, &[Section::Light]);
        let whole = Preset::from_json(&whole.to_json()).unwrap();
        assert_eq!(whole.applied(&onto).light, from.light);
        let p = Preset::from_choice(
            "",
            &from,
            &Choice {
                parts: vec![Part::LightMidtones],
                ..Choice::default()
            },
        );
        let json = p.to_json();
        assert!(json.contains("\"light.midtones\""), "{json}");
        let p = Preset::from_json(&json).unwrap();
        let out = p.applied(&onto);
        let mut want = onto.clone();
        want.light.tone.midtones = 0.4;
        assert_eq!(out, want);
        assert_eq!(Part::LightMidtones.title(), "Midtones");
        assert_eq!(Part::LightMidtones.section(), Section::Light);
        // A section chosen whole compares it: a frame whose midtones
        // differs has not had the preset laid.
        let laid = whole.applied(&onto);
        assert!(whole.is_applied(&laid));
        let mut moved = laid.clone();
        moved.light.tone.midtones = 0.0;
        assert!(!whole.is_applied(&moved));
    }

    #[test]
    fn every_part_moves_only_itself_and_the_parts_make_the_section() {
        // A default edit against one with every slider moved: each
        // part laid alone changes the edit, and all of a section's
        // parts together are the section, its switch aside.
        let mut from = busy();
        from.color.vibrance = 0.2;
        from.color.saturation = -0.3;
        from.curves.rgb = vec![[0.0, 0.05], [1.0, 1.0]];
        from.curves.green = vec![[0.0, 0.05], [1.0, 1.0]];
        from.curves.red_green = vec![[0.0, 0.45], [1.0, 0.5]];
        from.curves.blue_yellow = vec![[0.0, 0.55], [1.0, 0.5]];
        for (b, hue) in from.mixer.hue.iter_mut().enumerate() {
            *hue = 0.1 * (b as f32 + 1.0);
        }
        from.bw.weights = [0.3; crate::mixer::BANDS];
        from.bw.strength = 0.5;
        from.grading.shadows.hue = 200.0;
        from.grading.shadows.saturation = 0.2;
        from.grading.midtones.saturation = 0.2;
        from.grading.highlights.saturation = 0.2;
        from.grading.balance = 0.4;
        from.lens.profile = !from.lens.profile;
        from.lens.vignetting = !from.lens.vignetting;
        from.lens.chromatic_aberration = !from.lens.chromatic_aberration;
        from.lens.ca_red = 0.001;
        from.lens.manual = -0.02;
        from.lens.scale = 1.1;
        from.lens.auto_scale = !from.lens.auto_scale;
        from.geometry.desqueeze = 1.5;
        from.lens.defringe = !from.lens.defringe;
        from.vignette.amount = -0.7;
        from.vignette.midpoint = 0.3;
        from.vignette.feather = 0.2;
        from.vignette.roundness = 0.6;
        from.vignette.center = [0.2, 0.7];
        from.vignette.place = crate::vignette::Place::Display;
        from.grain.amount = 0.4;
        from.grain.size = 40.0;
        from.grain.roughness = 0.9;
        from.grain.kind = crate::grain::Kind::Tabular;
        from.effects.bloom.amount = 0.3;
        from.effects.halation.hue = 10.0;
        from.effects.diffusion.radius = 0.9;
        from.negative.base = [0.62, 0.47, 0.32];
        from.negative.base_source = crate::BaseSource::Sampled;
        from.negative.film_type = crate::NegativeKind::BlackWhiteNegative;
        from.negative.exposure = 1.0;
        from.negative.balance = [0.5, 0.0, -0.5];
        from.negative.black = [0.1; 3];
        from.negative.white = [1.8; 3];
        from.negative.auto_black_white = false;
        from.negative.black_white_linked = false;
        let plain = Edit::default();
        // The vignette's amount takes where it acts with it.
        let mut laid = plain.clone();
        Part::VignetteAmount.copy(&from, &mut laid);
        assert_eq!(laid.vignette.place, crate::vignette::Place::Display);
        for &p in Part::ALL {
            assert!(!p.same(&from, &plain), "{p:?} moves nothing");
            assert_eq!(Part::from_name(p.name()), Some(p));
            // Laid alone, it moves no other part.
            let mut laid = plain.clone();
            p.copy(&from, &mut laid);
            for &q in Part::ALL {
                if q != p {
                    assert!(q.same(&laid, &plain), "{p:?} moves {q:?}");
                }
            }
        }
        for &s in Section::ALL {
            let parts: Vec<Part> = s.parts().collect();
            if parts.is_empty() {
                continue;
            }
            let mut laid = plain.clone();
            for p in &parts {
                p.copy(&from, &mut laid);
            }
            let mut whole = plain.clone();
            s.copy(&from, &mut whole);
            assert_eq!(laid, whole, "{s:?}'s parts are not the section");
        }
        // The sections without parts are the ones that are one choice:
        // an effect goes whole, as it did when it was a part.
        let none: Vec<Section> = Section::ALL
            .iter()
            .copied()
            .filter(|s| s.parts().next().is_none())
            .collect();
        assert_eq!(
            none,
            vec![
                Section::Look,
                Section::WhiteBalance,
                Section::DisplayCurve,
                Section::Film,
                Section::Tint,
                Section::Noise,
                Section::Sharpen,
                Section::OutputSharpen,
                Section::Bloom,
                Section::Halation,
                Section::Diffusion,
                Section::LensBlur,
                Section::Demosaic,
                Section::Camera,
                Section::Crop,
                Section::Adjustments,
            ]
        );
    }

    /// The grading whole carries its harmony, through a file too; one
    /// wheel carries none, and laid against the target's ends it.
    #[test]
    fn the_grading_whole_carries_its_harmony_and_a_wheel_none() {
        use crate::grading::Range;
        use crate::harmony::Rule;
        let linked = |hue: f32, rule| {
            let mut e = Edit::default();
            e.grading.shadows.hue = hue;
            e.grading.shadows.saturation = 0.3;
            e.grading.harmonize(Some(rule), Range::Shadows);
            e
        };
        let (from, onto) = (linked(60.0, Rule::Triad), linked(200.0, Rule::Analogous));
        let whole = Preset::from_edit("Triad", &from, &[Section::Grading]);
        let whole = Preset::from_json(&whole.to_json()).unwrap();
        for onto in [&onto, &Edit::default()] {
            let laid = whole.applied(onto);
            assert_eq!(laid.grading, from.grading);
            assert!(whole.is_applied(&laid));
        }
        // A grading with none takes the target's away with its hues.
        let mut plain = from.clone();
        plain.grading.harmonize(None, Range::Shadows);
        let off = Preset::from_edit("Off", &plain, &[Section::Grading]);
        assert_eq!(off.applied(&onto).grading, plain.grading);

        let part = |part| {
            let choice = Choice {
                parts: vec![part],
                ..Choice::default()
            };
            Preset::between_frames(&from, &choice)
        };
        let wheel = part(Part::GradingMidtones);
        assert_eq!(wheel.edit.grading.harmony, None);
        assert_eq!(wheel.applied(&Edit::default()).grading.harmony, None);
        let laid = wheel.applied(&onto);
        assert_eq!(laid.grading.harmony, None, "the rule is broken: ended");
        assert_eq!(laid.grading.midtones, from.grading.midtones);
        assert_eq!(laid.grading.shadows, onto.grading.shadows);
        assert!(wheel.is_applied(&laid));
        let balance = part(Part::GradingBalance).applied(&onto);
        assert_eq!(balance.grading.harmony, onto.grading.harmony, "kept");
    }

    /// A preset of the effects' sections, each its own, round trips
    /// through its file and lays only the sections it carries, each
    /// with its switch.
    #[test]
    fn a_preset_carries_each_effect_as_its_own_section() {
        let mut from = Edit::default();
        from.light.exposure = 1.0;
        from.effects.bloom.amount = 0.4;
        from.effects.halation.amount = 0.2;
        from.effects.halation.hue = 15.0;
        from.effects.halation.enabled = false;
        from.effects.diffusion.radius = 0.8;
        let mut onto = Edit::default();
        onto.effects.diffusion.amount = 0.3;
        let all = [Section::Bloom, Section::Halation, Section::Diffusion];
        let whole = Preset::from_edit("Glow", &from, &all);
        let back = Preset::from_json(&whole.to_json()).unwrap();
        assert_eq!(back, whole);
        let laid = back.applied(&onto);
        assert_eq!(laid.effects, from.effects);
        assert_eq!(laid.light, onto.light);
        assert!(back.is_applied(&laid));

        let one = Preset::from_edit("Red", &from, &[Section::Halation]);
        let json = one.to_json();
        assert!(json.contains("\"halation\""), "{json}");
        let laid = Preset::from_json(&json).unwrap().applied(&onto);
        assert_eq!(laid.effects.halation, from.effects.halation);
        assert!(!laid.effects.halation.enabled, "its switch goes with it");
        assert_eq!(laid.effects.diffusion, onto.effects.diffusion);
        assert_eq!(laid.effects.bloom, onto.effects.bloom);
    }

    /// A preset saved while the effects were one section, `effects`,
    /// carries the three; one of its parts, `effects.halation`, carries
    /// that effect's section.
    #[test]
    fn a_preset_of_the_one_effects_section_reads_as_the_three() {
        let old = r#"{"version": 10, "name": "Glow", "sections": ["light", "effects"],
            "edit": {"effects": {"enabled": false, "bloom": {"amount": 0.4}}}}"#;
        let p = Preset::from_json(old).unwrap();
        assert_eq!(
            p.sections,
            [
                Section::Light,
                Section::Bloom,
                Section::Halation,
                Section::Diffusion
            ]
        );
        assert!(p.parts.is_empty());
        assert_eq!(p.edit.effects.bloom.amount, 0.4);
        assert!(!p.edit.effects.bloom.enabled && !p.edit.effects.diffusion.enabled);
        let old = r#"{"version": 10, "name": "Red", "sections": [],
            "parts": ["effects.halation", "light.exposure"],
            "edit": {"effects": {"halation": {"amount": 0.2}}}}"#;
        let p = Preset::from_json(old).unwrap();
        assert_eq!(p.sections, [Section::Halation]);
        assert_eq!(p.parts, [Part::LightExposure]);
        assert_eq!(p.edit.effects.halation.amount, 0.2);
    }

    /// A preset of the LENS BLUR section round trips through its file
    /// and lays everything but the Focus, which goes back to Auto on the
    /// frame laid on; the frame's own Focus moved after does not make the
    /// preset any less applied.
    #[test]
    fn a_preset_carries_the_lens_blur_but_its_focus() {
        let mut from = Edit::default();
        from.lens_blur.enabled = true;
        from.lens_blur.amount = 0.8;
        from.lens_blur.focus = Some(0.6);
        from.lens_blur.range = 0.25;
        from.lens_blur.boost = 0.5;
        let whole = Preset::from_edit("Shallow", &from, &[Section::LensBlur]);
        let back = Preset::from_json(&whole.to_json()).unwrap();
        assert_eq!(back, whole);
        let mut onto = Edit::default();
        onto.lens_blur.focus = Some(0.2);
        let mut laid = back.applied(&onto);
        assert_eq!(laid.lens_blur.focus, None, "Auto");
        assert_eq!(laid.lens_blur, from.lens_blur.carried());
        assert!(back.is_applied(&laid));
        laid.lens_blur.focus = Some(0.9);
        assert!(back.is_applied(&laid));
        laid.lens_blur.boost = 0.1;
        assert!(!back.is_applied(&laid));
    }

    /// A preset of the FILM section round trips through its file and
    /// lays the film whole, its stocks and recorded base with it.
    #[test]
    fn a_preset_carries_the_film_whole() {
        let mut from = Edit::default();
        from.light.exposure = 1.0;
        from.film.enabled = true;
        from.film.negative = "kodak_gold_200".into();
        from.film.paper = "kodak_portra_endura".into();
        from.film.base = Some(-0.3);
        from.film.exposure = 0.5;
        from.film.grain = false;
        from.film.filter = crate::LensFilter::Yellow;
        let whole = Preset::from_edit("Gold", &from, &[Section::Film]);
        let back = Preset::from_json(&whole.to_json()).unwrap();
        assert_eq!(back, whole);
        let onto = Edit::default();
        let mut laid = back.applied(&onto);
        assert_eq!(laid.film, from.film);
        assert_eq!(laid.light, onto.light);
        assert!(back.is_applied(&laid));
        laid.film.exposure = 0.0;
        assert!(!back.is_applied(&laid));
        laid.film = from.film.clone();
        laid.film.filter = crate::LensFilter::None;
        assert!(!back.is_applied(&laid), "the filter is the preset's");
        // Its format too: one from before it lays 35 mm.
        assert!(!whole.to_json().contains("35mm"));
        from.film.format = crate::FilmFormat::SixNine;
        let sized = Preset::from_edit("Gold", &from, &[Section::Film]);
        let sized = Preset::from_json(&sized.to_json()).unwrap();
        let mut laid = sized.applied(&onto);
        assert_eq!(laid.film, from.film);
        assert!(!whole.is_applied(&laid));
        assert_eq!(
            whole.applied(&laid).film.format,
            crate::FilmFormat::default()
        );
        laid.film.format = crate::FilmFormat::FourFive;
        assert!(!sized.is_applied(&laid), "the format is the preset's");
        // Its amounts too, and over a frame's own: a preset with none,
        // as one from before them, lays the film's own.
        from.film.set_halation(0.4);
        from.film.set_grain(1.75);
        from.film.set_grain_color(Some(0.5));
        let amounts = Preset::from_edit("Gold", &from, &[Section::Film]);
        let back = Preset::from_json(&amounts.to_json()).unwrap();
        assert_eq!(back, amounts);
        let mut laid = back.applied(&onto);
        assert_eq!(laid.film, from.film);
        laid.film.set_grain_color(None);
        assert!(!back.is_applied(&laid), "the split is the preset's");
        laid.film.set_grain_color(Some(0.5));
        assert!(back.is_applied(&laid));
        laid.film.set_grain(1.5);
        assert!(!back.is_applied(&laid));
        let json = whole.to_json();
        assert!(!json.contains("halation_amount") && !json.contains("grain_amount"));
        assert!(!json.contains("grain_color_amount"));
        let old = whole.applied(&laid).film;
        assert_eq!((old.halation_held(), old.grain_held()), (1.0, 0.0));
        assert_eq!(old.grain_color_held(), None);
        assert!(Section::Film.by_default());
    }

    #[test]
    fn a_preset_with_parts_round_trips_and_an_old_file_is_whole_sections() {
        let mut from = busy();
        from.adjustments.push(crate::Adjustment {
            id: 4,
            name: "Sky 4".into(),
            ..Default::default()
        });
        let choice = Choice {
            sections: vec![Section::Color, Section::Adjustments],
            parts: vec![Part::DetailDehaze, Part::CurvesRed],
            masks: Some(vec![4]),
            masks_land: Masks::Join,
        };
        let p = Preset::from_choice("Haze", &from, &choice);
        let json = p.to_json();
        assert!(json.contains("\"detail.dehaze\""), "{json}");
        assert!(json.contains("\"masks\": \"join\""), "{json}");
        assert_eq!(Preset::from_json(&json).unwrap(), p);

        // Whole sections write what they always wrote: no parts, no
        // masks key.
        let whole = Preset::from_edit("Old", &from, &[Section::Light]);
        let json = whole.to_json();
        assert!(!json.contains("\"parts\""), "{json}");
        assert!(!json.contains("\"masks\""), "{json}");

        // A file from before parts: whole sections, masks replacing.
        let old = r#"{"version": 3, "name": "Old", "sections": ["light", "adjustments"],
                      "edit": {"light": {"exposure": 0.5},
                               "adjustments": [{"id": 1, "name": "Mask 1"}]}}"#;
        let p = Preset::from_json(old).unwrap();
        assert_eq!(p.sections, vec![Section::Light, Section::Adjustments]);
        assert!(p.parts.is_empty());
        assert_eq!(p.masks, Masks::Replace);
        let mut onto = Edit::default();
        onto.light.tone.shadows = 0.4;
        onto.adjustments.push(crate::Adjustment {
            id: 7,
            name: "Mine".into(),
            ..Default::default()
        });
        let out = p.applied(&onto);
        assert_eq!(out.light.exposure, 0.5);
        assert_eq!(out.light.tone.shadows, 0.0, "the whole of Light, as before");
        let names: Vec<&str> = out.adjustments.iter().map(|a| a.name.as_str()).collect();
        assert_eq!(names, vec!["Mask 1"]);

        // A part this build does not know is passed over, not the file.
        let newer = r#"{"name": "New", "sections": [], "parts": ["detail.dehaze", "light.glow"],
                        "edit": {}}"#;
        assert_eq!(
            Preset::from_json(newer).unwrap().parts,
            vec![Part::DetailDehaze]
        );
    }

    #[test]
    fn the_chromatic_aberration_of_an_older_preset_carries_both_its_halves() {
        // Saved when the profile's switch and the amounts by hand were
        // one part: both come across, as they did then.
        let old = r#"{"name": "Fringe", "sections": [], "parts": ["lens.chromatic-aberration"],
                      "edit": {"lens": {"chromatic_aberration": true, "ca_red": 0.002,
                                        "ca_blue": -0.001}}}"#;
        let p = Preset::from_json(old).unwrap();
        assert_eq!(
            p.parts,
            vec![
                Part::LensChromaticAberration,
                Part::LensManualChromaticAberration
            ]
        );
        let out = p.applied(&Edit::default());
        assert!(out.lens.chromatic_aberration);
        assert_eq!((out.lens.ca_red, out.lens.ca_blue), (0.002, -0.001));
        // Written again, each by its own name; the old one never is.
        let json = p.to_json();
        assert!(
            json.contains(r#""lens.profile-chromatic-aberration""#),
            "{json}"
        );
        assert!(
            json.contains(r#""lens.manual-chromatic-aberration""#),
            "{json}"
        );
        assert!(!json.contains(r#""lens.chromatic-aberration""#), "{json}");
        // The switch alone leaves the amounts as the picture has them.
        let mut onto = Edit::default();
        onto.lens.ca_red = -0.003;
        let mut from = Edit::default();
        from.lens.chromatic_aberration = true;
        Part::LensChromaticAberration.copy(&from, &mut onto);
        assert!(onto.lens.chromatic_aberration);
        assert_eq!(onto.lens.ca_red, -0.003);
    }

    #[test]
    fn a_whole_section_preset_writes_what_it_wrote_before_parts() {
        // The preset as it was before parts and the masks' landing:
        // these four keys, in this order.
        #[derive(Serialize)]
        struct Before<'a> {
            version: u32,
            name: &'a str,
            sections: &'a [&'a str],
            edit: &'a Edit,
        }
        let mut edit = busy();
        edit.look_lut.strength = 0.7;
        let p = Preset::from_edit("Warm", &edit, &[Section::Light, Section::Look]);
        let golden = serde_json::to_string_pretty(&Before {
            version: VERSION,
            name: "Warm",
            // The sections in the panel's order, Look first.
            sections: &["look", "light"],
            edit: &p.edit,
        })
        .unwrap();
        assert_eq!(p.to_json(), golden);
        assert!(p.to_json().starts_with(
            "{\n  \"version\": 10,\n  \"name\": \"Warm\",\n  \"sections\": [\n    \"look\",\n    \"light\"\n  ],\n  \"edit\": {"
        ));
    }

    #[test]
    fn how_masks_land_is_kept_only_when_masks_go() {
        let mut from = busy();
        from.adjustments.push(crate::Adjustment {
            id: 1,
            name: "Sky 1".into(),
            ..Default::default()
        });
        // "Add to masks" chosen with no mask ticked: nothing about
        // masks is written.
        let p = Preset::from_choice(
            "",
            &from,
            &Choice {
                sections: vec![Section::Light],
                masks_land: Masks::Join,
                ..Choice::default()
            },
        );
        assert_eq!(p.masks, Masks::Replace);
        assert!(!p.to_json().contains("\"masks\""));
        // A file that says join with no masks carried reads as replace.
        let odd = r#"{"name": "X", "sections": ["light"], "masks": "join", "edit": {}}"#;
        assert_eq!(Preset::from_json(odd).unwrap().masks, Masks::Replace);
        // With the masks it stays.
        let p = Preset::from_choice(
            "",
            &from,
            &Choice {
                sections: vec![Section::Adjustments],
                masks_land: Masks::Join,
                ..Choice::default()
            },
        );
        assert_eq!(p.masks, Masks::Join);
        // A null list of parts is none.
        let null = r#"{"name": "N", "sections": ["light"], "parts": null, "edit": {}}"#;
        assert!(Preset::from_json(null).unwrap().parts.is_empty());
    }

    #[test]
    fn chosen_masks_replace_the_frames_or_join_them() {
        let mask = |id: u64, name: &str| crate::Adjustment {
            id,
            name: name.into(),
            ..Default::default()
        };
        let from = Edit {
            adjustments: vec![mask(2, "Sky 2"), mask(5, "Face 5"), mask(6, "Linear 6")],
            ..Edit::default()
        };
        let onto = Edit {
            adjustments: vec![mask(1, "Mine 1"), mask(3, "Mine 3")],
            ..Edit::default()
        };

        // One mask, replacing: the frame's own are gone.
        let one = |land| Choice {
            sections: vec![Section::Adjustments],
            masks: Some(vec![5]),
            masks_land: land,
            ..Choice::default()
        };
        let p = Preset::from_choice("", &from, &one(Masks::Replace));
        let out = p.applied(&onto);
        let names: Vec<&str> = out.adjustments.iter().map(|a| a.name.as_str()).collect();
        assert_eq!(names, vec!["Face 5"]);
        assert_eq!(out.adjustments[0].id, 1);

        // Joining: the frame's own kept, the mask after them with an
        // id after theirs.
        let p = Preset::from_choice("", &from, &one(Masks::Join));
        let out = p.applied(&onto);
        let names: Vec<&str> = out.adjustments.iter().map(|a| a.name.as_str()).collect();
        assert_eq!(names, vec!["Mine 1", "Mine 3", "Face 5"]);
        let ids: Vec<u64> = out.adjustments.iter().map(|a| a.id).collect();
        assert_eq!(ids, vec![1, 3, 4]);
        // Laid again, nothing is added twice.
        assert!(p.is_applied(&out));
        assert_eq!(p.applied(&out), out);

        // Every mask, None, is all of them in the picture's order.
        let p = Preset::from_choice(
            "",
            &from,
            &Choice {
                sections: vec![Section::Adjustments],
                masks_land: Masks::Join,
                ..Choice::default()
            },
        );
        let out = p.applied(&onto);
        let names: Vec<&str> = out.adjustments.iter().map(|a| a.name.as_str()).collect();
        assert_eq!(
            names,
            vec!["Mine 1", "Mine 3", "Sky 2", "Face 5", "Linear 6"]
        );
        // The masks named are only read when the masks go.
        let p = Preset::from_choice(
            "",
            &from,
            &Choice {
                sections: vec![Section::Light],
                masks: Some(vec![5]),
                ..Choice::default()
            },
        );
        assert!(p.edit.adjustments.is_empty());
        assert_eq!(p.applied(&onto).adjustments, onto.adjustments);
    }

    #[test]
    fn carried_words_count_sections_and_parts() {
        assert_eq!(carried_words(3, 0), "3 sections");
        assert_eq!(carried_words(1, 0), "1 section");
        assert_eq!(carried_words(0, 1), "1 part");
        assert_eq!(carried_words(2, 4), "2 sections and 4 parts");
    }

    /// The display curve is a section of its own: checked, a paste
    /// lays the source's curve on the target; unchecked, or with Light
    /// alone, the target keeps its own; and a preset written before the
    /// section, which cannot name it, leaves every picture's as it is.
    #[test]
    fn the_display_curve_goes_as_a_section_of_its_own() {
        use crate::DisplayCurve;
        let mut agx = Edit {
            display_curve: DisplayCurve::Agx,
            ..Edit::default()
        };
        agx.light.exposure = 0.5;
        let channels = Edit::default();
        let with = Preset::between_frames(
            &agx,
            &Choice::whole(&[Section::Light, Section::DisplayCurve]),
        );
        assert_eq!(with.applied(&channels).display_curve, DisplayCurve::Agx);
        assert!(with.is_applied(&with.applied(&channels)));
        // Back the other way: per channel is laid too, not passed over
        // as a default.
        let back = Preset::between_frames(&channels, &Choice::whole(&[Section::DisplayCurve]));
        assert_eq!(back.applied(&agx).display_curve, DisplayCurve::Channels);
        assert!(!back.is_applied(&agx));
        // Unchecked: the light goes, the target's curve stays.
        let without = Preset::between_frames(&agx, &Choice::whole(&[Section::Light]));
        let out = without.applied(&channels);
        assert_eq!(out.light.exposure, 0.5);
        assert_eq!(out.display_curve, DisplayCurve::Channels);
        assert_eq!(without.applied(&agx).display_curve, DisplayCurve::Agx);
        // A file round trip keeps it, and an older file without it
        // reads and carries none.
        let read = Preset::from_json(&with.to_json()).unwrap();
        assert_eq!(read.sections, vec![Section::Light, Section::DisplayCurve]);
        assert_eq!(read.applied(&channels).display_curve, DisplayCurve::Agx);
        let old = r#"{"name": "Old", "sections": ["light"], "edit": {}}"#;
        let old = Preset::from_json(old).unwrap();
        assert_eq!(old.applied(&agx).display_curve, DisplayCurve::Agx);
    }

    #[test]
    fn section_names_round_trip() {
        for s in Section::ALL {
            assert_eq!(Section::from_name(s.name()), Some(*s));
            assert_eq!(
                serde_json::to_string(s).unwrap(),
                format!("\"{}\"", s.name())
            );
        }
        let on: Vec<_> = Section::ALL.iter().filter(|s| s.by_default()).collect();
        assert_eq!(on.len(), 20);
        // A film preset is a look and a strength, so the look comes
        // across by default as the rest of the look does.
        assert!(on.contains(&&Section::Look));
    }

    #[test]
    fn slugs_are_file_names() {
        assert_eq!(slug("Warm Film, v2"), "warm-film-v2");
        assert_eq!(slug("  --  "), "preset");
        assert_eq!(slug("Été/été"), "été-été");
        // What no platform refuses: a device's name, and a long one.
        assert_eq!(slug("CON"), "con-preset");
        assert_eq!(slug("Con trast"), "con-trast");
        assert_eq!(slug("com¹."), "com¹-preset");
        let long = slug(&"é ".repeat(300));
        assert!(long.len() <= 200 && long.ends_with('é'), "{long}");
    }

    /// A name with control characters in it, from a preset's JSON or
    /// made from an edit, comes without them: no terminal escape
    /// reaches the list or the command line. One without is as it was.
    #[test]
    fn a_name_loses_its_control_characters() {
        assert_eq!(shown_name("a\0b\n\x1b[31mred"), "ab [31mred");
        assert_eq!(shown_name("Warm\tFilm\r\n"), "Warm Film");
        // DEL and CSI dropped; NEL, a line's end, a space.
        assert_eq!(shown_name("\u{7f}x\u{85}y\u{9b}z"), "x yz");
        assert_eq!(shown_name("\n\0\t"), "");
        // Only the spaces the change made or touched run together;
        // other spaces, Unicode's or a double one elsewhere, stay.
        assert_eq!(shown_name("東京\u{3000}夜\t"), "東京\u{3000}夜");
        assert_eq!(shown_name("a  b\tc"), "a  b c");
        assert_eq!(shown_name("a \t b"), "a b");
        assert_eq!(shown_name("a \0 b"), "a b");
        assert_eq!(shown_name("\u{a0}x\u{2009}y\n"), "\u{a0}x\u{2009}y");
        assert_eq!(shown_name("  a\u{1b}"), "  a");
        assert_eq!(shown_name("  Two  spaces  "), "  Two  spaces  ");
        assert_eq!(shown_name("Été"), "Été");
        let made = Preset::from_edit("\u{1b}]0;title\u{7}Mine", &Edit::default(), &[]);
        assert_eq!(made.name, "]0;titleMine");
        let read =
            Preset::from_json(r#"{"name": "a\u001b[2Jb", "sections": [], "edit": {}}"#).unwrap();
        assert_eq!(read.name, "a[2Jb");
        assert_eq!(Preset::from_json(&read.to_json()).unwrap(), read);

        // The store finds it by the name as given before it lost them.
        let d = dir("shown-name");
        let store = Store::at(d.clone());
        let mut edit = Edit::default();
        edit.light.exposure = 0.5;
        store
            .save(&Preset::from_edit("Warm\tOne", &edit, &[Section::Light]))
            .unwrap();
        for asked in ["Warm\tOne", "warm one", "WARM\u{1b} one\n"] {
            let found = store.find(asked).map(|e| e.preset.name);
            assert_eq!(found.as_deref(), Some("Warm One"), "{asked:?}");
        }
        assert!(store.find("Warm\u{1b}One").is_none());
        greycard_core::testing::remove_dir_retry(&d);
    }

    #[test]
    fn the_store_lists_saves_finds_and_removes() {
        let store = Store::at(dir("store"));
        assert!(store.list().is_empty(), "no directory is no presets");
        let mut edit = Edit::default();
        edit.light.exposure = 0.3;
        let warm = Preset::from_edit("Warm", &edit, &[Section::Light]);
        let path = store.save(&warm).unwrap();
        assert!(path.ends_with("warm.gcp"), "{path:?}");
        edit.grain.amount = 0.5;
        let grainy = Preset::from_edit("a grainy one", &edit, &[Section::Grain]);
        store.save(&grainy).unwrap();
        // A file of a name of its own, with no name inside.
        std::fs::write(
            store.dir().join("odd-name.gcp"),
            r#"{"sections": ["grain"], "edit": {"grain": {"amount": 0.1}}}"#,
        )
        .unwrap();
        std::fs::write(store.dir().join("junk.gcp"), "not json").unwrap();
        std::fs::write(store.dir().join("notes.txt"), "nor a preset").unwrap();
        let names: Vec<_> = store.list().into_iter().map(|e| e.preset.name).collect();
        assert_eq!(names, vec!["a grainy one", "odd-name", "Warm"]);

        assert_eq!(store.find("warm").unwrap().preset, warm);
        assert!(store.find("cool").is_none());
        assert_eq!(store.find(path.to_str().unwrap()).unwrap().preset, warm);
        // Saved again under the name, the same file is written.
        let warmer = Preset::from_edit("WARM", &edit, &[Section::Light, Section::Grain]);
        assert_eq!(store.save(&warmer).unwrap(), path);
        assert_eq!(store.list().len(), 3);
        assert_eq!(store.find("Warm").unwrap().preset.sections.len(), 2);
        assert!(store.save(&Preset::default()).is_err(), "a name is needed");

        let entry = store.find("odd-name").unwrap();
        store.remove(&entry).unwrap();
        assert_eq!(store.list().len(), 2);
        greycard_core::testing::remove_dir_retry(store.dir());
    }

    fn light(name: &str, ev: f32) -> Preset {
        let mut edit = Edit::default();
        edit.light.exposure = ev;
        Preset::from_edit(name, &edit, &[Section::Light])
    }

    /// The preset files of `dir`, by name.
    fn files(dir: &Path) -> Vec<String> {
        let mut out: Vec<String> = std::fs::read_dir(dir)
            .unwrap()
            .map(|e| e.unwrap())
            .filter(|e| e.file_type().unwrap().is_file())
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        out.sort();
        out
    }

    /// A name of another case is the same preset's, accents too; one
    /// that only comes to the same file name is another's, whose file
    /// is left alone.
    #[test]
    fn a_save_writes_over_its_own_name_and_no_other() {
        let store = Store::at(dir("save-over"));
        let first = store.save(&light("Été", 0.1)).unwrap();
        assert!(store.holding("ÉTÉ ").is_some());
        assert_eq!(store.save(&light("ÉTÉ", 0.2)).unwrap(), first);
        store.save(&light("Warm!", 0.3)).unwrap();
        assert!(store.holding("Warm?").is_none());
        store.save(&light("Warm?", 0.4)).unwrap();
        assert_eq!(files(store.dir()), ["warm-2.gcp", "warm.gcp", "été.gcp"]);
        let exposure = |name: &str| store.find(name).unwrap().preset.edit.light.exposure;
        assert_eq!((exposure("Warm!"), exposure("Warm?")), (0.3, 0.4));
        greycard_core::testing::remove_dir_retry(store.dir());
    }

    /// A save, a rename, and a seed cut short by a full disk each leave
    /// what was there, and nothing beside it.
    #[test]
    fn a_failed_write_leaves_the_store_as_it_was() {
        let store = Store::at(dir("write-fails"));
        let path = store.save(&light("Warm", 0.1)).unwrap();
        let before = std::fs::read(&path).unwrap();
        crate::fail_next_write(true);
        assert!(store.save(&light("Warm", 0.9)).is_err());
        crate::fail_next_write(true);
        assert!(store.rename(&path, "Cool").is_err());
        assert_eq!(std::fs::read(&path).unwrap(), before);
        assert_eq!(files(store.dir()), ["warm.gcp"]);

        store.seed();
        let record = store.seeded();
        assert_eq!(record.len(), SHIPPED.len());
        crate::fail_next_write(true);
        assert!(store.keep_seeded(&["other".into()]).is_err());
        assert_eq!(store.seeded(), record);
        // An untouched copy of an earlier build's, not brought up to
        // this build's: whole as it was, and tried again next time.
        let (old, now) = brought_up();
        let path = store
            .group_dir(Some(now.group))
            .join(format!("{}.{EXTENSION}", now.stem));
        std::fs::write(&path, old.text).unwrap();
        crate::fail_next_write(true);
        store.seed_from(&[now], &[old]);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), old.text);
        store.seed_from(&[now], &[old]);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), now.text);
        greycard_core::testing::remove_dir_retry(store.dir());
    }

    /// A temporary file a killed write left, in the store and in a
    /// group, is no preset and makes no group, and stops no save.
    #[test]
    fn a_left_temporary_file_is_no_preset() {
        let store = Store::at(dir("left-temp"));
        store.save(&light("Warm", 0.1)).unwrap();
        let group = store.dir().join("Film");
        std::fs::create_dir_all(&group).unwrap();
        light("Gold", 0.2).save_to(&group.join("gold.gcp")).unwrap();
        let text = light("Ghost", 0.3).to_json();
        for left in [
            store.dir().join(".~warm.gcp.4242-0.tmp"),
            group.join(".~gold.gcp.4242-1.tmp"),
        ] {
            std::fs::write(left, &text).unwrap();
        }
        let names =
            |s: &Store| -> Vec<String> { s.list().into_iter().map(|e| e.preset.name).collect() };
        assert_eq!(names(&store), ["Warm", "Gold"]);
        assert_eq!(store.groups(), ["Film"]);
        store.save(&light("Warm", 0.4)).unwrap();
        assert_eq!(names(&store), ["Warm", "Gold"]);
        greycard_core::testing::remove_dir_retry(store.dir());
    }

    /// The seeds write through a link, as they did.
    #[cfg(unix)]
    #[test]
    fn a_linked_seed_stays_a_link() {
        let store = Store::at(dir("seed-link"));
        let (old, now) = brought_up();
        store.seed_from(&[old], &[]);
        let link = store
            .group_dir(Some(now.group))
            .join(format!("{}.{EXTENSION}", now.stem));
        let real = store.dir().join("real.txt");
        std::fs::write(&real, old.text).unwrap();
        std::fs::remove_file(&link).unwrap();
        std::os::unix::fs::symlink(&real, &link).unwrap();
        store.seed_from(&[now], &[old]);
        assert!(link.is_symlink());
        assert_eq!(std::fs::read_to_string(&real).unwrap(), now.text);
        greycard_core::testing::remove_dir_retry(store.dir());
    }

    /// A rename changes the name in the file and the file's own, in its
    /// group, and nothing else the file holds.
    #[test]
    fn a_rename_keeps_the_group_and_what_the_file_holds() {
        let store = Store::at(dir("rename"));
        let film = store.dir().join("Film");
        std::fs::create_dir_all(&film).unwrap();
        let path = film.join("warm.gcp");
        std::fs::write(
            &path,
            r#"{"name": "Warm", "sections": ["light"], "later": [1, 0.1],
                "edit": {"light": {"exposure": 0.3}}}"#,
        )
        .unwrap();
        let before = store.find("Warm").unwrap().preset;
        let to = store.rename(&path, "  Slow / Gold ").unwrap();
        assert_eq!(to, film.join("slow-gold.gcp"));
        assert_eq!(files(&film), ["slow-gold.gcp"]);
        let after = store.find("Slow / Gold").unwrap().preset;
        assert_eq!(
            after,
            Preset {
                name: "Slow / Gold".into(),
                ..before
            }
        );
        let text = std::fs::read_to_string(&to).unwrap();
        let kept: serde_json::Value = serde_json::from_str(&text).unwrap();
        assert_eq!(kept["later"], serde_json::json!([1, 0.1]));
        greycard_core::testing::remove_dir_retry(store.dir());
    }

    /// Only the case changed: the name is, and the file stays, whatever
    /// the file system makes of case. A file someone named by hand too.
    #[test]
    fn a_rename_of_case_alone_keeps_the_file() {
        let store = Store::at(dir("rename-case"));
        let path = store.save(&light("warm", 0.3)).unwrap();
        assert_eq!(store.rename(&path, "Warm").unwrap(), path);
        assert_eq!(store.list()[0].preset.name, "Warm");
        let by_hand = store.dir().join("COOL.gcp");
        light("cool", 0.1).save_to(&by_hand).unwrap();
        assert_eq!(store.rename(&by_hand, "Cool").unwrap(), by_hand);
        assert_eq!(files(store.dir()), ["COOL.gcp", "warm.gcp"]);
        greycard_core::testing::remove_dir_retry(store.dir());
    }

    /// Refused with nothing touched: no name, a name taken in any group
    /// and any case, a preset that is gone. A file in the way, holding
    /// no preset of the name, is gone around.
    #[test]
    fn a_rename_is_refused_and_never_writes_over_a_file() {
        let store = Store::at(dir("rename-refused"));
        let path = store.save(&light("Warm", 0.3)).unwrap();
        let cool = store.save(&light("Cool", 0.1)).unwrap();
        let entry = store.find("Cool").unwrap();
        assert_ne!(store.move_to(&entry, Some("Film")).unwrap(), cool);
        let was = std::fs::read_to_string(&path).unwrap();
        let why = |to: &str| store.rename(&path, to).unwrap_err().to_string();
        assert!(why(" ").ends_with("a preset needs a name"));
        assert!(why("COOL").ends_with("Another preset is already named \"Cool\"."));
        assert!(store.rename(&cool, "Gone").is_err());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), was);

        std::fs::write(store.dir().join("gold.gcp"), "not a preset").unwrap();
        let to = store.rename(&path, "Gold").unwrap();
        assert_eq!(to, store.dir().join("gold-2.gcp"));
        assert_eq!(
            std::fs::read_to_string(store.dir().join("gold.gcp")).unwrap(),
            "not a preset"
        );
        assert_eq!(files(store.dir()), ["gold-2.gcp", "gold.gcp"]);
        greycard_core::testing::remove_dir_retry(store.dir());
    }

    /// A shipped preset is greycard's as it was written, today or by an
    /// earlier build, and the user's once saved over.
    #[test]
    fn a_shipped_preset_is_known_until_it_is_saved_over() {
        let store = Store::at(dir("shipped-known"));
        store.seed();
        assert!(store.list().iter().all(|e| e.preset.is_shipped()));
        for s in SUPERSEDED {
            assert!(Preset::from_json(s.text).unwrap().is_shipped());
        }
        let name = store.list()[0].preset.name.clone();
        store.save(&light(&name, 0.3)).unwrap();
        assert!(!store.find(&name).unwrap().preset.is_shipped());
        greycard_core::testing::remove_dir_retry(store.dir());
    }

    /// The presets outside any group come first, then each group's,
    /// the groups alphabetically and case aside, by name within each.
    /// A folder in a group and a hidden folder are not groups. A name
    /// is found in whichever group holds it, and two files of one name
    /// give the first in that order.
    #[test]
    fn the_store_lists_groups_after_the_ungrouped_in_order() {
        let store = Store::at(dir("groups"));
        let save_in = |group: Option<&str>, name: &str| {
            let d = store.group_dir(group);
            std::fs::create_dir_all(&d).unwrap();
            Preset::from_edit(name, &Edit::default(), &[Section::Light])
                .save_to(&d.join(format!("{}.{EXTENSION}", slug(name))))
                .unwrap();
        };
        save_in(None, "Zed");
        save_in(None, "alpha");
        save_in(Some("film"), "Portra");
        save_in(Some("film"), "Ektar");
        save_in(Some("Black and white"), "Tri-X");
        save_in(Some(".hidden"), "Hidden");
        save_in(Some("film/deeper"), "Deeper");
        save_in(Some("Black and white"), "alpha");
        let listed: Vec<(Option<String>, String)> = store
            .list()
            .into_iter()
            .map(|e| (store.group_of(&e.path), e.preset.name))
            .collect();
        let g = |s: &str| Some(s.to_string());
        assert_eq!(
            listed,
            [
                (None, "alpha".to_string()),
                (None, "Zed".into()),
                (g("Black and white"), "alpha".into()),
                (g("Black and white"), "Tri-X".into()),
                (g("film"), "Ektar".into()),
                (g("film"), "Portra".into()),
            ]
        );
        assert_eq!(store.groups(), ["Black and white", "film"]);
        assert_eq!(
            store.group_of(&store.find("ektar").unwrap().path),
            g("film")
        );
        assert_eq!(store.group_of(&store.find("alpha").unwrap().path), None);
        let key = store.key_of(&store.find("Tri-X").unwrap().path).unwrap();
        assert_eq!(key, "Black and white/tri-x.gcp");
        assert_eq!(
            store.key_of(&store.find("Zed").unwrap().path).unwrap(),
            "zed.gcp"
        );
        // And back, for a file there or not; a key out of the store, or
        // of no preset file, names nothing.
        assert_eq!(store.path_of(&key), Some(store.find("Tri-X").unwrap().path));
        let gone = store.path_of("gone.gcp");
        assert_eq!(gone, Some(store.dir().join("gone.gcp")));
        let out = store.dir().join("zed.gcp");
        for bad in [
            "",
            "..",
            "../zed.gcp",
            "film/../zed.gcp",
            "film/deeper/zed.gcp",
            "film/ektar.json",
            out.to_str().unwrap(),
        ] {
            assert_eq!(store.path_of(bad), None, "{bad:?}");
        }
        // A save of a grouped name is written where it is.
        let path = store.find("Portra").unwrap().path;
        let again = Preset::from_edit("portra", &Edit::default(), &[Section::Grain]);
        assert_eq!(store.save(&again).unwrap(), path);
        greycard_core::testing::remove_dir_retry(store.dir());
    }

    /// A preset moved into a group, between groups, and out again
    /// keeps its name and what it holds. A file name the group has
    /// takes the next free one; a name typed in another case finds the
    /// group there; the group a move or a removal empties goes.
    /// Renamed, a group keeps its presets; a name another group has,
    /// and one that is nothing as a folder's, are refused.
    #[test]
    fn a_preset_moved_between_groups_keeps_its_name_and_content() {
        let store = Store::at(dir("move"));
        let mut edit = Edit::default();
        edit.grain.amount = 0.4;
        let grain = Preset::from_edit("Grain", &edit, &[Section::Grain]);
        let path = store.save(&grain).unwrap();
        let entry = |name: &str| store.find(name).unwrap();

        let moved = store.move_to(&entry("Grain"), Some("Film")).unwrap();
        assert_eq!(moved, store.dir().join("Film").join("grain.gcp"));
        assert!(!path.exists());
        assert_eq!(entry("Grain").preset, grain);
        assert_eq!(
            store.group_of(&entry("Grain").path).as_deref(),
            Some("Film")
        );

        // Into another group, typed in another case, which holds a file
        // of that name already.
        std::fs::create_dir_all(store.dir().join("Mono")).unwrap();
        Preset::from_edit("Other", &Edit::default(), &[Section::Light])
            .save_to(&store.dir().join("Mono").join("grain.gcp"))
            .unwrap();
        let moved = store.move_to(&entry("Grain"), Some(" mono ")).unwrap();
        assert_eq!(moved, store.dir().join("Mono").join("grain-2.gcp"));
        assert_eq!(entry("Grain").preset, grain);
        assert!(!store.dir().join("Film").exists(), "the empty group goes");
        assert_eq!(store.groups(), ["Mono"]);
        // Where it is already: nothing moves.
        assert_eq!(store.move_to(&entry("Grain"), Some("Mono")).unwrap(), moved);

        // Renamed: the presets go with it.
        assert!(store.rename_group("Mono", "  ").is_err());
        assert!(store.rename_group("Gone", "New").is_err());
        std::fs::create_dir_all(store.dir().join("Taken")).unwrap();
        let e = store.rename_group("Mono", "taken").unwrap_err();
        assert_eq!(
            e.to_string(),
            "preset: there is a group called \"Taken\" already"
        );
        assert_eq!(
            store.rename_group("Mono", "Black/White").unwrap(),
            "Black-White"
        );
        assert_eq!(
            store.group_of(&entry("Grain").path).as_deref(),
            Some("Black-White")
        );

        // Out of any group: the store's own folder, under its file
        // name again, and the group it leaves holds the other preset.
        let moved = store.move_to(&entry("Grain"), None).unwrap();
        assert_eq!(moved, store.dir().join("grain-2.gcp"));
        assert_eq!(entry("Grain").preset, grain);
        assert!(store.dir().join("Black-White").exists());
        store.remove(&entry("Other")).unwrap();
        assert!(
            !store.dir().join("Black-White").exists(),
            "a removal empties it"
        );
        assert!(store.move_to(&entry("Grain"), Some("..")).is_err());
        greycard_core::testing::remove_dir_retry(store.dir());
    }

    #[test]
    fn a_group_name_is_made_a_folder_s() {
        assert_eq!(group_folder("Film: Kodak").as_deref(), Some("Film- Kodak"));
        assert_eq!(group_folder(" .hidden. ").as_deref(), Some("hidden"));
        assert_eq!(group_folder("a/b\\c").as_deref(), Some("a-b-c"));
        assert_eq!(group_folder(" .. "), None);
        assert_eq!(group_folder(""), None);
    }

    /// A frame's geometry with a crop and everything else of its own.
    fn cropped(crop: [f32; 4], aspect: crate::geometry::Aspect) -> Edit {
        let mut e = Edit {
            geometry: crate::geometry::Geometry {
                crop: Some(crate::geometry::Crop::of(crop)),
                aspect,
                angle: 3.0,
                turns: 2,
                flip: true,
                vertical: 5.0,
                ..Default::default()
            },
            ..Edit::default()
        };
        e.light.exposure = 0.4;
        e
    }

    /// The fill of a crop's corners goes with the crop, on and off, as it
    /// stands and fitted to the frame it lands on.
    #[test]
    fn a_crop_carries_whether_its_corners_are_filled() {
        use crate::geometry::{Aspect, Stood};
        let at = Stood {
            shape: Some(1.5),
            facing: None,
        };
        for fill in [true, false] {
            let mut from = cropped([0.0, 0.0, 1.0, 1.0], Aspect::Free);
            from.geometry.past_edge = true;
            from.geometry.fill_edge = fill;
            let mut onto = Edit::default();
            onto.geometry.fill_edge = !fill;
            let mut p = Preset::between_frames(&from, &Choice::whole(&[Section::Crop]));
            assert!(!p.is_applied(&onto));
            assert_eq!(p.applied(&onto).geometry.fill_edge, fill);
            p.crop_from = Some((from.geometry.clone(), at));
            // As it reaches the frame, whatever it stood at in hand.
            p.edit.geometry.fill_edge = !fill;
            let fitted = p.crop_onto(&onto.geometry, at);
            assert_eq!(fitted.applied(&onto).geometry.fill_edge, fill);
            let light = Preset::between_frames(&from, &Choice::whole(&[Section::Light]));
            assert_eq!(light.applied(&onto).geometry.fill_edge, !fill);
        }
    }

    /// A desqueeze goes with the lens, to another frame and through a
    /// preset's file, and never with the crop.
    #[test]
    fn a_desqueeze_goes_with_the_lens() {
        let mut from = Edit::default();
        from.geometry.desqueeze = 1.33;
        from.geometry.vertical = 5.0;
        let onto = Edit::default();
        let lens = Preset::between_frames(&from, &Choice::whole(&[Section::Lens]));
        let out = lens.applied(&onto).geometry;
        assert_eq!((out.desqueeze, out.vertical), (1.33, 0.0));
        let file = Preset::from_choice("Scope", &from, &Choice::whole(&[Section::Lens])).to_json();
        let read = Preset::from_json(&file).unwrap();
        assert_eq!(read.applied(&onto).geometry.desqueeze, 1.33, "{file}");
        let crop = Preset::between_frames(&from, &Choice::whole(&[Section::Crop]));
        assert_eq!(crop.applied(&onto).geometry.desqueeze, 1.0);
        // And taken off by one that has none.
        let plain = Preset::between_frames(&onto, &Choice::whole(&[Section::Lens]));
        assert_eq!(plain.applied(&from).geometry.desqueeze, 1.0);
    }

    /// A preset of the whole Lens with no desqueeze in it, as one saved
    /// before there was one, leaves a frame's own, and counts as laid
    /// there; one that carries the part takes it off.
    #[test]
    fn a_lens_preset_that_says_no_desqueeze_leaves_the_frames_own() {
        let mut squeezed = Edit::default();
        squeezed.geometry.desqueeze = 1.33;
        let mut from = Edit::default();
        from.lens.scale = 1.1;
        let lens = Choice::whole(&[Section::Lens]);
        let file = Preset::from_choice("Lens", &from, &lens).to_json();
        assert!(!file.contains("desqueeze"), "{file}");
        let read = Preset::from_json(&file).unwrap();
        let out = read.applied(&squeezed);
        assert_eq!((out.geometry.desqueeze, out.lens.scale), (1.33, 1.1));
        assert!(read.is_applied(&out));
        // Its own crop held to a ratio is not moved for it either.
        let mut square = squeezed.geometry.clone();
        square.crop = Some(crate::geometry::Crop::of([0.2, 0.0, 0.5, 1.0]));
        square.aspect = crate::geometry::Aspect::Ratio { w: 1.0, h: 1.0 };
        assert!(!read.needs_stance(&square));
        let part = Choice {
            parts: vec![Part::LensDesqueeze],
            ..Choice::whole(&[])
        };
        let off = Preset::from_choice("Off", &from, &part).to_json();
        let off = Preset::from_json(&off).unwrap();
        assert_eq!(off.applied(&squeezed).geometry.desqueeze, 1.0);
    }

    /// A crop of the picture's own shape stood the other way up is
    /// fitted again too, and one the way it stands keeps its place.
    #[test]
    fn a_desqueeze_carried_refits_an_original_crop_on_end() {
        use crate::geometry::{Aspect, Stood};
        let mut from = Edit::default();
        from.geometry.desqueeze = 2.0;
        let lens = Preset::between_frames(&from, &Choice::whole(&[Section::Lens]));
        let at = Stood {
            shape: Some(1.5),
            facing: None,
        };
        let mut onto = cropped([0.3, 0.0, 4.0 / 9.0, 1.0], Aspect::Original);
        onto.geometry.angle = 0.0;
        onto.geometry.portrait = false;
        assert!(!lens.needs_stance(&onto.geometry));
        onto.geometry.portrait = true;
        let out = lens.crop_onto(&onto.geometry, at).applied(&onto).geometry;
        let c = out.crop.unwrap();
        assert!((c.w * 3.0 / c.h - 1.0 / 3.0).abs() < 1e-3, "{c:?}");
    }

    /// A crop of the frame's own held to a ratio is that ratio still on
    /// the picture desqueezed; a free one, and one on a frame of no
    /// known shape, keep their place.
    #[test]
    fn a_desqueeze_carried_refits_a_crop_held_to_a_ratio() {
        use crate::geometry::{Aspect, Stood};
        let mut from = Edit::default();
        from.geometry.desqueeze = 2.0;
        let lens = Preset::between_frames(&from, &Choice::whole(&[Section::Lens]));
        let at = Stood {
            shape: Some(1.5),
            facing: None,
        };
        let square = Aspect::Ratio { w: 1.0, h: 1.0 };
        // Square on 3:2: a third of the width off.
        let mut onto = cropped([0.2, 0.0, 2.0 / 3.0, 1.0], square);
        onto.geometry.angle = 0.0;
        assert!(lens.needs_stance(&onto.geometry));
        let out = lens.crop_onto(&onto.geometry, at).applied(&onto).geometry;
        let c = out.crop.unwrap();
        assert_eq!((out.desqueeze, out.aspect), (2.0, square));
        assert!((c.w * 3.0 - c.h).abs() < 1e-3, "{c:?}");
        // The same frame again wants nothing more.
        let mut again = onto.clone();
        again.geometry = out;
        assert!(!lens.needs_stance(&again.geometry));
        // Its shape not known: the desqueeze, the crop as it was.
        let blind = lens.crop_onto(&onto.geometry, Stood::default());
        let out = blind.applied(&onto).geometry;
        assert_eq!((out.desqueeze, out.crop), (2.0, onto.geometry.crop));
        let mut free = onto.clone();
        free.geometry.aspect = Aspect::Free;
        assert!(!lens.needs_stance(&free.geometry));
    }

    #[test]
    fn the_crop_goes_frame_to_frame_alone_and_never_into_a_preset() {
        use crate::geometry::{Aspect, Crop, Geometry, Stood};
        let from = cropped([0.1, 0.2, 0.6, 0.5], Aspect::Free);
        let mut onto = Edit::default();
        onto.geometry.turns = 1;
        onto.geometry.horizontal = -4.0;
        onto.light.exposure = -1.0;
        // A paste's or a sync's: off unless ticked, and never a
        // preset's.
        assert!(!Section::Crop.syncs_by_default());
        assert!(!Section::Crop.by_default());
        assert!(!Section::Crop.in_presets());
        assert!(
            Section::ALL
                .iter()
                .all(|s| *s == Section::Crop || s.in_presets())
        );
        // The crop, its aspect and the straighten go; the turns, the
        // mirror and the keystone, and every other section, stay.
        let p = Preset::between_frames(&from, &Choice::whole(&[Section::Crop]));
        let out = p.applied(&onto);
        assert_eq!(out.geometry.crop, from.geometry.crop);
        assert_eq!(out.geometry.angle, 3.0);
        assert_eq!(
            (out.geometry.turns, out.geometry.flip),
            (1, false),
            "the frame's own"
        );
        assert_eq!(
            (out.geometry.vertical, out.geometry.horizontal),
            (0.0, -4.0)
        );
        assert_eq!(out.light.exposure, -1.0);
        assert!(p.is_applied(&out));
        assert!(!p.is_applied(&onto));
        assert!(Section::Crop.same(&from, &out));
        // Fitted to a frame standing the other way, the facings not
        // known: a quarter turn.
        let wide = Stood {
            shape: Some(1.5),
            facing: None,
        };
        let tall_at = Stood {
            shape: Some(2.0 / 3.0),
            facing: None,
        };
        let mut level = from.geometry.clone();
        (level.angle, level.turns, level.flip) = (0.0, 0, false);
        let mut tall =
            Preset::between_frames(&from, &Choice::whole(&[Section::Crop, Section::Light]));
        tall.crop_from = Some((level, wide));
        let fitted = tall.crop_onto(&Geometry::default(), tall_at);
        assert!(fitted.crop_from.is_none());
        let laid = fitted.applied(&Edit::default());
        let c = laid.geometry.crop.unwrap();
        let want = Crop::of([0.2, 0.3, 0.5, 0.6]);
        assert!(
            [(c.x, want.x), (c.y, want.y), (c.w, want.w), (c.h, want.h)]
                .iter()
                .all(|(a, b)| (a - b).abs() < 1e-5),
            "{c:?}"
        );
        // A frame of no known shape, or a source not said, takes the
        // rest and not the crop.
        for (from_at, at) in [(wide, Stood::default()), (Stood::default(), wide)] {
            let mut p = tall.clone();
            p.crop_from = Some((from.geometry.clone(), from_at));
            let fitted = p.crop_onto(&onto.geometry, at);
            assert_eq!(fitted.sections, vec![Section::Light]);
            let out = fitted.applied(&onto);
            assert_eq!(out.geometry, onto.geometry);
            assert_eq!(out.light.exposure, 0.4);
        }
        let mut unsaid = tall.clone();
        unsaid.crop_from = None;
        assert_eq!(
            unsaid.crop_onto(&onto.geometry, wide).sections,
            vec![Section::Light]
        );
        // Without the crop chosen, nothing of the geometry moves.
        let light = Preset::between_frames(&from, &Choice::whole(&[Section::Light]));
        assert_eq!(light.crop_onto(&onto.geometry, wide), light);
        assert_eq!(light.applied(&onto).geometry, onto.geometry);
        // A preset's file never carries it: a file naming it by hand
        // reads without it, the rest of the file as it was.
        let mut json: serde_json::Value = serde_json::from_str(
            &Preset::from_choice("Framed", &from, &Choice::whole(&[Section::Light])).to_json(),
        )
        .unwrap();
        json["sections"] = serde_json::json!(["light", "crop"]);
        let read = Preset::from_json(&json.to_string()).unwrap();
        assert_eq!(read.sections, vec![Section::Light]);
        assert_eq!(read.applied(&onto).geometry, onto.geometry);
        // Nor is the shape it was drawn on written, nor the crop by a
        // preset that carries it in hand.
        assert!(!tall.to_json().contains("crop_from"));
        let all = Preset::from_edit("All", &from, Section::ALL);
        assert!(all.sections.contains(&Section::Crop));
        let read = Preset::from_json(&all.to_json()).unwrap();
        assert_eq!(read.sections.len(), Section::ALL.len() - 1);
        let written: serde_json::Value = serde_json::from_str(&all.to_json()).unwrap();
        assert!(
            !written["sections"]
                .as_array()
                .unwrap()
                .contains(&"crop".into())
        );
    }
}
