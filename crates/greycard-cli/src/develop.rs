//! `greycard develop`: a RAW, or a picture, developed to a linear DNG,
//! a linear Rec.2020 TIFF or an sRGB preview.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use greycard_ai::denoise::{CardLoad, Tiling};
use greycard_core::decode::RawlerDecoder;
use greycard_core::develop::defringe;
use greycard_core::develop::dehaze::{self, DehazeOptions};
use greycard_core::develop::denoise::{
    DEFAULT_CHROMA, DEFAULT_HYBRID_FROM, DenoiseMethod, DenoiseOptions, Strength, denoise_rendered,
};
use greycard_core::develop::dual::{DualContrast, DualStats, ThresholdSource};
use greycard_core::develop::hotpixels::{
    DEFAULT_OTHERS, DEFAULT_RATIO, DEFAULT_SIGMAS, HotPixelOptions,
};
use greycard_core::develop::local_contrast::{LocalContrastOptions, local_contrast};
use greycard_core::develop::nlm::{DEFAULT_CENTER_WEIGHT, DEFAULT_SEARCH, NlmOptions};
use greycard_core::develop::noise::MID_GREY;
use greycard_core::develop::segments::SegmentOptions;
use greycard_core::develop::sharpen;
use greycard_core::develop::{
    apply_dng_warps, apply_gains_rgb, finish, prepare, prepare_unclipped,
};
use greycard_core::dng::{Compression, LinearDngOptions, write_linear_dng};
use greycard_core::output::{OnExists, Resolved};
use greycard_core::raw::{Orientation, SensorLayout};
use greycard_core::{
    CameraImage, DemosaicMethod, DevelopSettings, HighlightMode, RawFrame, TempTint, WhitePoint,
    WorkingImage, demosaic, develop,
};
use greycard_engine::ai::{Ai, card_free_now};
use greycard_engine::worker::{cached, run_tiling};

use crate::common::{
    SOFTWARE, denoiser_tiers, megabytes, on_exists_named, srgb_preview, write_linear_tiff,
};

// The `develop` subcommand's flags. Its help is the doc comment on
// `Command::Develop` in main.rs, so this struct carries none of its own.
#[derive(clap::Args)]
pub(crate) struct DevelopArgs {
    file: PathBuf,
    /// Linear DNG: demosaiced camera-space samples with the camera's
    /// color tags and EXIF, for any RAW editor to finish
    #[arg(long)]
    dng: Option<PathBuf>,
    /// Store the DNG samples uncompressed instead of lossless JPEG
    #[arg(long, requires = "dng")]
    uncompressed: bool,
    /// 16-bit linear Rec.2020 TIFF, the source's EXIF carried, no profile
    #[arg(short, long)]
    output: Option<PathBuf>,
    /// 8-bit sRGB PNG for looking at, exposure applied, highlights clipped
    #[arg(long)]
    preview: Option<PathBuf>,
    /// What to do when an output file is there already: write
    /// beside it under the first free "-1" name, write over it,
    /// or leave it and write nothing. The file being developed is
    /// never written over
    #[arg(long, value_name = "WHAT", default_value = "increment",
          value_parser = on_exists_named)]
    on_exists: OnExists,
    /// Scene white as a color temperature in Kelvin (default: as shot)
    #[arg(long)]
    temp: Option<f64>,
    /// Tint as Duv, positive toward green; only used with --temp
    #[arg(long, default_value_t = 0.0, allow_hyphen_values = true)]
    tint: f64,
    /// Exposure adjustment in stops, preview only
    #[arg(long, default_value_t = 0.0, allow_hyphen_values = true)]
    exposure: f64,
    /// Demosaic algorithm: amaze-vng4, rcd-vng4, amaze, rcd, vng4 or
    /// bilinear for a Bayer raw; markesteijn-3-bilinear, markesteijn-3,
    /// markesteijn-1, mimizan-bilinear, mimizan or bilinear for X-Trans.
    /// Left out, the raw's mosaic's default (amaze-vng4,
    /// markesteijn-3-bilinear); one the mosaic does not take is refused
    #[arg(long)]
    demosaic: Option<DemosaicMethod>,
    /// Camera profile: a DCP in the profile directory by name, a path to
    /// one, or "embedded" for the file's own calibrations
    #[arg(long, default_value = "embedded")]
    camera_profile: String,
    /// Clipped highlights: opposed (reconstruct), segments (reconstruct,
    /// then refine each region) or clip
    #[arg(long, default_value = "opposed")]
    highlights: HighlightMode,
    /// Segments: radius in blocks that joins nearby clipped areas, 0 to 8
    #[arg(long, default_value_t = SegmentOptions::default().combine)]
    combine: usize,
    /// Segments: how poor a reference spot may be and still count, 0 to 1
    #[arg(long, default_value_t = SegmentOptions::default().candidating)]
    candidating: f32,
    /// Leave lateral chromatic aberration uncorrected
    #[arg(long)]
    no_ca: bool,
    /// Leave hot and dead photosites as shot. The repair is on by
    /// default: it takes a photosite far out from its own color's
    /// neighbors only when the other colors round it sit at their
    /// background, which a glint, a star or a catchlight never does
    #[arg(long)]
    no_hot_pixels: bool,
    /// The old switch, from when the repair was off by default: accepted
    /// and ignored, with a warning, so scripts that pass it still run
    #[arg(long, hide = true)]
    hot_pixels: bool,
    /// How far out a photosite must be, in standard deviations of the
    /// measured noise beyond its brightest or darkest same-color neighbor
    #[arg(long, default_value_t = DEFAULT_SIGMAS)]
    hot_sigmas: f32,
    /// The factor a hot photosite must exceed its brightest same-color
    /// neighbor by
    #[arg(long, default_value_t = DEFAULT_RATIO)]
    hot_ratio: f32,
    /// The factor the other colors' adjacent photosites may stand above
    /// their own background with the site still a defect ("inf" leaves
    /// the test out)
    #[arg(long, default_value_t = DEFAULT_OTHERS)]
    hot_others: f32,
    /// The aggressive repair, the editor's "Aggressive": the threshold
    /// falls toward four sigmas on a frame dense with defects (a long
    /// exposure, a warm sensor), a defect's bleed into the next
    /// photosite does not spare it, and a defect of several photosites
    /// of one color is taken. On a daylight frame it now and then takes
    /// a speck of shadow noise at black. The threshold falls from
    /// --hot-sigmas to the lower of four and two thirds of it, so a
    /// --hot-sigmas of four or under still falls on a dense frame
    #[arg(long, conflicts_with = "no_hot_pixels")]
    aggressive_hot_pixels: bool,
    /// Capture sharpening: Richardson-Lucy deconvolution of the
    /// luminance, blended in by local contrast
    #[arg(long)]
    sharpen: bool,
    /// The point spread's width in pixels, or auto from the mosaic
    #[arg(long, default_value = "auto")]
    sharpen_radius: AutoF32,
    #[arg(long, default_value_t = sharpen::DEFAULT_ITERATIONS)]
    sharpen_iterations: usize,
    /// Local contrast below which a pixel is left alone, in percent,
    /// or auto from the picture's flattest patch
    #[arg(long, default_value = "auto")]
    sharpen_contrast: AutoF32,
    /// Local contrast at the fine scale, a few pixels: -1 to 1 (the
    /// panel's -100 to 100), negative smoothing instead
    #[arg(long, default_value_t = 0.0, allow_hyphen_values = true)]
    texture: f32,
    /// Local contrast at the coarse scale, a fortieth of the long
    /// edge, weighted to the mid-tones: -1 to 1, negative softening
    #[arg(long, default_value_t = 0.0, allow_hyphen_values = true)]
    clarity: f32,
    /// Local contrast at the widest scale, a twelfth of the long edge,
    /// soft-kneed and weighted to the mid-tones: -1 to 1
    #[arg(long, default_value_t = 0.0, allow_hyphen_values = true)]
    structure: f32,
    /// Haze removal by the dark channel prior, -100 to 100 as the
    /// panel has it; negative puts haze in
    #[arg(long, default_value_t = 0.0, allow_hyphen_values = true)]
    dehaze: f32,
    /// Write the transmission the dehaze applies as an 8-bit grey
    /// PNG, black for none through white for all, at the
    /// developed picture's size; wants --dehaze
    #[arg(long, requires = "dehaze")]
    dehaze_map: Option<PathBuf>,
    /// Contrast threshold of the dual demosaics (rcd-vng4, amaze-vng4):
    /// "auto" (from the frame's measured noise), "tiles" (RawTherapee's
    /// flattest-tile search), or a number in RawTherapee's percent
    #[arg(long, default_value = "auto")]
    dual_contrast: String,
    /// Profiled noise reduction, from noise measured on the frame
    #[arg(long)]
    denoise: bool,
    /// How hard to denoise: a multiplier on the wavelet thresholds, or
    /// auto to follow the measured noise
    #[arg(long, default_value = "auto")]
    denoise_strength: Strength,
    /// Further multiplier on the chrominance thresholds
    #[arg(long, default_value_t = DEFAULT_CHROMA)]
    denoise_chroma: f32,
    /// Denoiser: hybrid (non-local means, then wavelets from --hybrid-from), nlm, or wavelets
    #[arg(long, default_value = "hybrid")]
    denoise_method: DenoiseMethod,
    /// Non-local means patch radius, or auto from the noise
    #[arg(long, default_value = "auto")]
    nlm_patch: AutoUsize,
    /// Non-local means search radius
    #[arg(long, default_value_t = DEFAULT_SEARCH)]
    nlm_search: usize,
    /// Non-local means scattering of the search, 0 to 1, or auto
    #[arg(long, default_value = "auto")]
    nlm_scatter: AutoF32,
    /// Non-local means central pixel weight
    #[arg(long, default_value_t = DEFAULT_CENTER_WEIGHT)]
    nlm_center: f32,
    /// Hybrid: the first wavelet scale shrunk after the means
    #[arg(long, default_value_t = DEFAULT_HYBRID_FROM)]
    hybrid_from: usize,
    /// Demosaic and denoise with the learned model instead of the
    /// engine's own demosaic and profiled denoise: a tier from the
    /// model store (fast, balanced, best; see `greycard models
    /// --fetch`), each a network for a Bayer raw and one for an X-Trans
    /// raw, or a path to a model.
    /// Always run here at full blend; the editor's own sidecar
    /// starts a fresh file at a blend that follows its ISO (lower
    /// at base ISO, full from ISO 3200 up) and remembers whatever
    /// the NOISE panel's slider is set to after that
    #[arg(long, value_name = "TIER|MODEL.onnx")]
    ai_denoise: Option<String>,
    /// Correct the lens from its profile in the lens database
    /// (lensfun's own copy on the system, or `greycard lenses
    /// --fetch`): distortion, chromatic aberration and vignetting
    #[arg(long)]
    lens: bool,
    /// The lens to correct for, picked by hand for a file that names
    /// none or names the wrong one: a lens of the database's by its
    /// name, or an Adobe lens profile, a FILE.lcp in the profile
    /// directory or a path to one. Implies --lens
    #[arg(long, value_name = "NAME|FILE.lcp")]
    lens_pick: Option<String>,
    /// A distortion set by hand, poly3's k1 (negative for a
    /// picture that bows out), on top of the profile's
    #[arg(long, default_value_t = 0.0, allow_hyphen_values = true)]
    lens_distortion: f32,
    /// A chromatic aberration set by hand: the red's radius scaled
    /// beyond the green's, as a fraction, on top of the profile's
    #[arg(long, default_value_t = 0.0, allow_hyphen_values = true)]
    lens_ca_red: f32,
    /// The same for the blue
    #[arg(long, default_value_t = 0.0, allow_hyphen_values = true)]
    lens_ca_blue: f32,
    /// The magnification after the lens correction, in place of
    /// the smallest that leaves no edge empty
    #[arg(long)]
    lens_scale: Option<f32>,
    /// Neutralize axial chromatic aberration and purple fringing
    /// after the lens correction: where a pixel's chroma departs
    /// from its neighborhood's in a purple or a green direction,
    /// it takes the neighborhood's instead (--defringe-all-hues
    /// for every direction). A different fault from the lateral
    /// aberration the profile and --lens-ca-red correct
    #[arg(long)]
    defringe: bool,
    /// How far the local mean chroma is taken over, pixels
    #[arg(long, default_value_t = defringe::DEFAULT_RADIUS)]
    defringe_radius: f32,
    /// How far past the frame's mean chroma deviation a pixel must
    /// sit to count as fringing, RawTherapee's scale (0 to 100)
    #[arg(long, default_value_t = defringe::DEFAULT_THRESHOLD)]
    defringe_threshold: f32,
    /// Defringe every hue, not just the purple and green windows:
    /// the pass as it was before the windows, for a fringe in some
    /// other color
    #[arg(long)]
    defringe_all_hues: bool,
}

/// The `develop` subcommand: its flags made into the engine's
/// settings and the lens's, then the develop.
pub(crate) fn run(args: DevelopArgs) -> Result<()> {
    let DevelopArgs {
        file,
        dng,
        uncompressed,
        output,
        preview,
        on_exists,
        temp,
        tint,
        exposure,
        demosaic,
        camera_profile,
        highlights,
        combine,
        candidating,
        no_ca,
        no_hot_pixels,
        hot_pixels,
        hot_sigmas,
        hot_ratio,
        hot_others,
        aggressive_hot_pixels,
        sharpen,
        sharpen_radius,
        sharpen_iterations,
        sharpen_contrast,
        texture,
        clarity,
        structure,
        dehaze,
        dehaze_map,
        dual_contrast,
        denoise,
        denoise_strength,
        denoise_chroma,
        denoise_method,
        nlm_patch,
        nlm_search,
        nlm_scatter,
        nlm_center,
        hybrid_from,
        ai_denoise,
        lens,
        lens_pick,
        lens_distortion,
        lens_ca_red,
        lens_ca_blue,
        lens_scale,
        defringe,
        defringe_radius,
        defringe_threshold,
        defringe_all_hues,
    } = args;
    if dng.is_none() && output.is_none() && preview.is_none() {
        anyhow::bail!("nothing to write: pass --dng, --output and/or --preview");
    }
    if hot_pixels {
        tracing::warn!(
            "--hot-pixels does nothing now: the repair is on by default, and \
             --no-hot-pixels turns it off"
        );
    }
    let white_point = match temp {
        Some(cct) => WhitePoint::TempTint(TempTint { cct, duv: tint }),
        None => WhitePoint::AsShot,
    };
    let outputs = Outputs {
        dng: dng.as_deref(),
        compression: if uncompressed {
            Compression::Uncompressed
        } else {
            Compression::Lossless
        },
        tiff: output.as_deref(),
        preview: preview.as_deref(),
        dehaze_map: dehaze_map.as_deref(),
        on_exists,
    };
    // The Detail section through the edit crate's own type,
    // so a flag past the end is held to it the way the
    // panel's slider is.
    let detail_edit = greycard_edit::Detail {
        enabled: true,
        texture,
        clarity,
        structure,
        dehaze: dehaze / 100.0,
        sharpen: 0.0,
        output_sharpen: 0.0,
        output_sharpen_radius: None,
        output_sharpen_threshold: None,
    };
    // The dehaze and the sharpen are not the engine's: they go after
    // the lens correction, as `correct_and_sharpen` says and as the
    // editor has them.
    let after = After {
        dehaze: detail_edit.dehaze_options(),
        sharpen: sharpen.then_some(sharpen::SharpenOptions {
            radius: match sharpen_radius.0 {
                Some(r) => sharpen::Radius::Fixed(r),
                None => sharpen::Radius::Auto,
            },
            iterations: sharpen_iterations,
            contrast: match sharpen_contrast.0 {
                Some(c) => sharpen::Threshold::Fixed(c / 100.0),
                None => sharpen::Threshold::Auto,
            },
            stop_early: true,
            part: None,
            level_scale: 1.0,
            pixels_per_site: 1.0,
        }),
    };
    let settings = DevelopSettings {
        white_point,
        profile: chosen_profile(&camera_profile)?,
        profile_look: true,
        // Settled per file once it is decoded, as the demosaic is.
        look_baseline: 0.0,
        // The develop tool tones with its own curves: a phone's own
        // render is the editor's and the export's.
        gain_table: None,
        // The tool has no vignetting switch: a file's own shading
        // correction runs, as the editor's Auto has it.
        file_shading: true,
        // Settled per file once its mosaic is known
        // (`demosaic_for`).
        demosaic: demosaic.unwrap_or_default(),
        highlights,
        segments: SegmentOptions {
            combine,
            candidating,
        },
        chromatic_aberration: if no_ca {
            None
        } else {
            Some(Default::default())
        },
        hot_pixels: (!no_hot_pixels).then(|| {
            // The normal repair's gate is fixed at --hot-sigmas; the
            // aggressive one's falls from it toward its floor.
            let strength = if aggressive_hot_pixels {
                HotPixelOptions::aggressive_at(hot_sigmas)
            } else {
                HotPixelOptions {
                    sigmas: hot_sigmas,
                    floor: hot_sigmas,
                    ..HotPixelOptions::default()
                }
            };
            HotPixelOptions {
                ratio: hot_ratio,
                others: hot_others,
                ..strength
            }
        }),
        dual_contrast: if dual_contrast == "auto" {
            DualContrast::Auto
        } else if dual_contrast == "tiles" {
            DualContrast::Tiles
        } else {
            let percent: f32 = dual_contrast.parse().with_context(|| {
                format!("--dual-contrast {dual_contrast:?}: want a number or auto")
            })?;
            DualContrast::Fixed(percent / 100.0)
        },
        denoise: denoise.then_some(DenoiseOptions {
            strength: denoise_strength,
            chroma: denoise_chroma,
            method: denoise_method,
            nlm: NlmOptions {
                patch_radius: nlm_patch.0,
                search_radius: nlm_search,
                scattering: nlm_scatter.0,
                center_weight: nlm_center,
            },
            hybrid_from,
            // The develop sets it for the demosaic it runs.
            kept: [1.0; 3],
        }),
        // The file's own tag: the CLI develops a frame, not a
        // sidecar, so there are no quarter turns to put on it.
        orientation: None,
        clip_codes: false,
    };
    let ai_denoise = ai_denoise.as_deref().map(denoiser_for).transpose()?;
    // The model named, and then whether anything can run it:
    // before the frame, which a machine without ONNX Runtime
    // would otherwise decode and prepare only to stop at the
    // load.
    if ai_denoise.is_some()
        && let Err(why) = greycard_ai::runtime::status()
    {
        anyhow::bail!("--ai-denoise: {why}");
    }
    let detail = detail_edit.options();
    let mut lens = greycard_edit_lens(
        lens || lens_pick.is_some(),
        lens_distortion,
        (lens_ca_red, lens_ca_blue),
        lens_scale,
        (defringe, defringe_radius, defringe_threshold),
        defringe_all_hues,
    );
    if let Some(value) = &lens_pick {
        lens.chosen = picked_lens(value);
    }
    run_develop(
        &file,
        &outputs,
        &settings,
        after,
        demosaic,
        exposure,
        ai_denoise.as_ref(),
        &lens,
        detail,
    )
}

/// The lens flags as the edit crate would hold them, so the CLI and
/// the editor correct alike.
fn greycard_edit_lens(
    profile: bool,
    manual: f32,
    (ca_red, ca_blue): (f32, f32),
    scale: Option<f32>,
    (defringe, defringe_radius, defringe_threshold): (bool, f32, f32),
    all_hues: bool,
) -> greycard_edit::Lens {
    let mut lens = greycard_edit::Lens {
        profile,
        manual,
        ca_red,
        ca_blue,
        auto_scale: scale.is_none(),
        scale: scale.unwrap_or(1.0),
        defringe,
        defringe_radius,
        defringe_threshold,
        ..Default::default()
    };
    // The defaults are the two measured hue windows. One window over
    // the whole circle, with the other shut, is the pass as it was
    // before the windows: every hue at full strength.
    if all_hues {
        lens.defringe_purple_width = defringe::FULL_CIRCLE;
        lens.defringe_green_amount = 0.0;
    }
    lens
}

/// What to say when a tier is named but its model for the frame's
/// mosaic was never fetched: the way to get it is `greycard models`,
/// not the editor's panel, since the machine asking may have no window
/// at all. The tier's name fetches both its networks, Bayer and X-Trans.
fn missing_tier_complaint(store: &greycard_ai::Store, model: &greycard_ai::Model) -> String {
    let what = greycard_ai::tier_of(model).unwrap_or(model.id);
    format!(
        "{} is not in {}; run `greycard models --fetch {what}` to get it ({} MB, {})",
        model.name,
        store.root().display(),
        megabytes(model.bytes()),
        model.license.name
    )
}

/// The model for `--ai-denoise`: a registered tier from the model
/// store, whose answers the disk cache keeps, or a path. A tier is its
/// Bayer network here; a frame's mosaic picks the network it runs, and
/// whether the store has that one is asked there ([`develop_learned`]).
fn denoiser_for(name: &str) -> Result<(PathBuf, Option<&'static greycard_ai::Model>)> {
    let Some(model) = greycard_ai::denoiser(name) else {
        // Not a tier, so a path; a mistyped tier would otherwise go
        // to the runtime and come back as "File at `turbo` does not
        // exist", once per execution provider.
        let path = PathBuf::from(name);
        anyhow::ensure!(
            path.is_file(),
            "want a tier ({}) or the path of a model file, not {name}",
            denoiser_tiers()
        );
        return Ok((path, None));
    };
    let store = greycard_ai::Store::user().context("finding the model store")?;
    Ok((store.path(model, &model.files[0]), Some(model)))
}

/// The learned denoiser for `--ai-denoise`: a tier from `store` (which
/// a tier always has), or a file named by path. Either is refused on a
/// card the off-card record in `store` says lost the learned denoiser
/// (§712), the CPU not taken in its place; a path with no store has no
/// record to read.
fn load_learned(
    (path, model): (&Path, Option<&'static greycard_ai::Model>),
    store: Option<&greycard_ai::Store>,
    providers: &[greycard_ai::Provider],
    on: LoadOn,
) -> Result<greycard_ai::Denoiser> {
    // The record is the card's, so the load that is refused names it.
    let off = |s| greycard_ai::runtime::denoisers_off_here(s, providers);
    let (providers, card) = match on {
        LoadOn::Card(card) => (providers, card),
        LoadOn::Cpu if store.is_some_and(|s| off(s.root())) => (providers, CardLoad::AsGiven),
        LoadOn::Cpu => (&[greycard_ai::Provider::Cpu][..], CardLoad::AsGiven),
    };
    match (model, store) {
        (Some(model), Some(store)) => {
            greycard_ai::Denoiser::from_store_on(store, model, providers, card)
        }
        (Some(model), None) => Err(greycard_ai::runtime::Error::Missing(model.name)),
        // A model file named by hand rests as every tier does.
        (None, store) => greycard_ai::Denoiser::from_path(store, path, providers),
    }
    .with_context(|| format!("loading {}", path.display()))
}

/// Where a network is loaded ([`Learned::load`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LoadOn {
    /// On the machine's providers, the card opened as it has the room.
    Card(CardLoad),
    /// On the CPU alone, the card short at every tile.
    Cpu,
}

/// Said once when the card has not the room for the learned denoiser at
/// any tile, and it runs on the CPU.
const CARD_SHORT: &str = "warning: graphics card memory is short; denoising on the CPU (slower)";

/// The tiling a session loaded on `provider` at `held` runs at, as the
/// card has the room for it, or none where it is short at every tile. The
/// engine's own ask ([`Ai::denoise_room_at`]) and its smaller tiles:
/// ONNX Runtime does not survive a buffer the card has not the memory
/// for. `asks` is the model whose need is asked.
fn tiling_in_room(
    card: &mut Ai,
    asks: &'static greycard_ai::Model,
    provider: greycard_ai::Provider,
    held: Tiling,
) -> Option<Tiling> {
    if provider != greycard_ai::Provider::WebGpu {
        return Some(held);
    }
    let on = card.denoise_room_at(asks, held.tile).ok()?;
    Some(run_tiling(on, held))
}

/// A loaded network as [`Learned`] runs it: the learned denoiser, or a
/// test's stand-in.
trait Network {
    fn provider(&self) -> greycard_ai::Provider;
    fn tiling(&self) -> Tiling;
    fn runs(&self) -> greycard_ai::denoise::Runs;
    fn answer(
        &mut self,
        prepared: &greycard_core::develop::Prepared,
        tiling: Tiling,
    ) -> Result<Vec<f32>>;
}

impl Network for greycard_ai::Denoiser {
    fn provider(&self) -> greycard_ai::Provider {
        self.provider()
    }

    fn tiling(&self) -> Tiling {
        self.tiling()
    }

    fn runs(&self) -> greycard_ai::denoise::Runs {
        self.runs()
    }

    fn answer(
        &mut self,
        prepared: &greycard_core::develop::Prepared,
        tiling: Tiling,
    ) -> Result<Vec<f32>> {
        let pattern = prepared
            .pattern
            .as_ref()
            .context("the learned denoiser needs a mosaic")?;
        let noise = prepared
            .noise_model()
            .context("the learned denoiser needs the frame's noise model")?;
        Ok(self.run(
            &prepared.samples,
            prepared.width,
            prepared.height,
            pattern,
            &noise,
            tiling,
        )?)
    }
}

/// The network's answers for a frame's prepares: from the cache, else
/// run and kept there.
struct Learned<'a, N> {
    /// The registered tier, or none for a file named by path, whose
    /// answers have no model to key them by.
    model: Option<&'static greycard_ai::Model>,
    /// The model whose need the card is asked for: the tier, or for a
    /// file named by path the largest for the mosaic, its own need not
    /// known.
    asks: &'static greycard_ai::Model,
    cache: Option<&'a greycard_ai::DenoiseCache>,
    /// The engine's ask of the card before a run. It holds no model of
    /// its own.
    card: Ai,
    /// Loaded at the first prepare the cache has no answer for, so a
    /// frame already answered loads nothing: its key is made from what
    /// the last load settled on (`settled`).
    held: Option<N>,
    load: &'a dyn Fn(LoadOn) -> Result<N>,
    /// The tile the card would run the network at, asked where it is
    /// short of the load.
    tile_on_card: &'a dyn Fn() -> usize,
    /// Set once the CPU stands in for a card short of the load or of
    /// every tile, its network held to the end: the card's tile, which
    /// the CPU runs at too, so its answer is kept where the next run on
    /// the card looks for it.
    stands_in: Option<usize>,
    /// Called once, before the first run the CPU stands in for, and not
    /// where its answers are all in the cache.
    short: Option<&'a dyn Fn()>,
    settled: &'a dyn Fn() -> Option<(Tiling, greycard_ai::denoise::Runs)>,
}

impl<N: Network> Learned<'_, N> {
    /// The answer kept for `prepared` at `tiling` or one of the smaller
    /// tiles a card short of it ran at.
    fn read(
        &self,
        tiling: Tiling,
        runs: greycard_ai::denoise::Runs,
        prepared: &greycard_core::develop::Prepared,
    ) -> Option<Vec<f32>> {
        let start = std::time::Instant::now();
        let rgb = cached(self.cache?, self.model?, tiling, runs, prepared)?;
        tracing::info!(
            "learned denoiser's answer from the cache in {:.1} s",
            start.elapsed().as_secs_f32()
        );
        Some(rgb)
    }

    /// The network loaded, as the card has the room for it
    /// ([`Ai::denoise_load_room`]), or on the CPU.
    fn loaded(&mut self) -> Result<N> {
        // A file named by path is never raced against an NPU, and so
        // warms up on a small input.
        let room = match self.model {
            Some(m) => self.card.denoise_load_room(m),
            None => self
                .card
                .denoise_small_load_room(self.asks)
                .map(|()| CardLoad::AsGiven),
        };
        let Ok(card) = room else {
            return self.loaded_on_cpu((self.tile_on_card)());
        };
        let loaded = (self.load)(LoadOn::Card(card));
        // The NPU alone would not load it: the card's turn, as it has
        // the room.
        if loaded.is_err() && card == CardLoad::Without {
            if self.card.denoise_small_load_room(self.asks).is_err() {
                return self.loaded_on_cpu((self.tile_on_card)());
            }
            return (self.load)(LoadOn::Card(CardLoad::Small));
        }
        loaded
    }

    /// The network on the CPU, to run at `tile`, the card's, the card
    /// short of it.
    fn loaded_on_cpu(&mut self, tile: usize) -> Result<N> {
        self.stands_in = Some(tile);
        (self.load)(LoadOn::Cpu)
    }

    /// The tiling `network` runs at with nothing short, and its answers
    /// are looked for from: its own, or at the card's tile where the CPU
    /// stands in.
    fn tiling_of(&self, network: &N) -> Tiling {
        let own = network.tiling();
        let tile = self.stands_in.unwrap_or(own.tile);
        Tiling { tile, ..own }
    }

    /// The answer for one prepare: from the cache when it is there, else
    /// the network's, kept for the next run. The key covers the prepare,
    /// so the DNG's unclipped samples are a run of their own. How the
    /// denoiser runs is read at each call: a run can turn fp16 off for
    /// the process, and the next prepare reads and runs at fp32.
    fn answer(
        &mut self,
        frame: &RawFrame,
        prepared: &greycard_core::develop::Prepared,
    ) -> Result<Vec<f32>> {
        let tried = match &self.held {
            Some(d) => Some((self.tiling_of(d), d.runs())),
            None => (self.settled)(),
        };
        if let Some((tiling, runs)) = tried
            && let Some(rgb) = self.read(tiling, runs, prepared)
        {
            return Ok(rgb);
        }
        let mut network = match self.held.take() {
            Some(d) => d,
            None => self.loaded()?,
        };
        // Keyed by what it runs on before the run, as the window's
        // answers are: an answer whose run turned fp16 off part way is
        // kept as the fp16 run's, every tile of it checked, and an fp32
        // run never reads it.
        let mut runs = network.runs();
        // Read again where the load settled on another key than the
        // one tried; compared as the key takes them, fp16 as it is now.
        let key_of = |(t, r): (_, greycard_ai::denoise::Runs)| (t, r.fp16());
        let held = self.tiling_of(&network);
        if tried.map(key_of) != Some(key_of((held, runs)))
            && let Some(rgb) = self.read(held, runs, prepared)
        {
            self.held = Some(network);
            return Ok(rgb);
        }
        let start = std::time::Instant::now();
        let tiling = match tiling_in_room(&mut self.card, self.asks, network.provider(), held) {
            Some(tiling) => tiling,
            // Short at every tile: the card's session goes first.
            None => {
                drop(network);
                network = self.loaded_on_cpu(held.tile)?;
                runs = network.runs();
                held
            }
        };
        if self.stands_in.is_some()
            && let Some(short) = self.short.take()
        {
            short();
        }
        let rgb = network.answer(prepared, tiling)?;
        // On a card that says what it has free, the session goes with
        // what its run took, or the next ask would count that as another
        // program's; a load is a tenth of a second. Elsewhere nothing is
        // asked, and it is kept.
        if network.provider() != greycard_ai::Provider::WebGpu || card_free_now().is_none() {
            self.held = Some(network);
        }
        tracing::info!(
            "learned denoiser ran in {:.1} s",
            start.elapsed().as_secs_f32()
        );
        if let (Some(c), Some(m)) = (self.cache, self.model) {
            let k = greycard_ai::DenoiseCache::key(m, tiling, runs, prepared);
            match c.write(k, frame, prepared, &rgb) {
                Ok(()) => {
                    tracing::info!("the denoiser's answer kept in {}", c.path(k).display())
                }
                Err(e) => tracing::warn!("not kept: {e}"),
            }
        }
        Ok(rgb)
    }
}

/// The engine's develop with the learned denoiser in place of the
/// demosaic and the profiled denoise: a tier's network for the frame's
/// mosaic, Bayer or X-Trans, or the file named. The prepares and runs it
/// takes, and the linear DNG's picture beside the display develop, are
/// [`develop_learned_with_answer`]'s.
fn develop_learned(
    frame: &RawFrame,
    settings: &DevelopSettings,
    (path, model): &(PathBuf, Option<&'static greycard_ai::Model>),
    want_camera: bool,
) -> Result<(greycard_core::develop::Developed, Option<CameraImage>)> {
    // Before the model is loaded or the frame prepared: a tier has a
    // network for a 2x2 Bayer mosaic and one for X-Trans, and nothing
    // else.
    let xtrans = matches!(&frame.layout, SensorLayout::Cfa(p) if p.is_xtrans());
    if let SensorLayout::Cfa(p) = &frame.layout
        && !greycard_core::develop::rcd::is_bayer(p)
        && !xtrans
    {
        return Err(greycard_core::error::Error::Unsupported(format!(
            "the learned denoiser takes a 2x2 Bayer or an X-Trans mosaic, not a {p} one"
        ))
        .into());
    }
    let model = model.map(|m| greycard_ai::for_mosaic(m, xtrans));
    // A registered tier goes through the store, so a provider's
    // answer for it is read from and written to the record
    // (`runtime::Remembered`); a bare path (an arbitrary model file
    // named on the command line) has no store entry to key that on.
    // In a test, the off-card check is a test's: no user's store, ONNX
    // Runtime, or adapter asked for it.
    #[cfg(test)]
    greycard_ai::runtime::off_card_for_tests();
    let store = match model {
        Some(_) => Some(greycard_ai::Store::user().context("finding the model store")?),
        None => greycard_ai::Store::user().ok(),
    };
    let path = match (model, &store) {
        (Some(m), Some(store)) => {
            anyhow::ensure!(store.have(m), "{}", missing_tier_complaint(store, m));
            store.path(m, &m.files[0])
        }
        _ => path.clone(),
    };
    // A registered tier's answers are kept; a file named by path has no
    // model to key them by.
    let cache = model.and_then(|_| match greycard_ai::DenoiseCache::user() {
        Ok(cache) => Some(cache),
        Err(e) => {
            tracing::warn!("no cache for the denoiser's answer: {e}");
            None
        }
    });
    // Asked once, at the first that wants them: a hit with no record to
    // read by asks nothing.
    let providers = std::cell::OnceCell::new();
    let providers = || {
        providers
            .get_or_init(greycard_ai::Provider::available)
            .as_slice()
    };
    let load = |on| -> Result<greycard_ai::Denoiser> {
        let start = std::time::Instant::now();
        let denoiser = load_learned((&path, model), store.as_ref(), providers(), on)?;
        tracing::info!(
            "learned denoiser {} on {} ({:.1} s to load)",
            denoiser.version(),
            denoiser.label(),
            start.elapsed().as_secs_f32()
        );
        // Where the CPU stands in for a short card, that is this run's
        // alone: the next is to ask the card again.
        if let (Some(c), Some(m), LoadOn::Card(_)) = (&cache, model, on) {
            c.keep_runs(m, denoiser.provider());
        }
        Ok(denoiser)
    };
    let settled = || {
        let (c, s) = cache.as_ref().zip(store.as_ref())?;
        c.kept_runs(s, model?, providers())
    };
    let asks = model.unwrap_or(greycard_ai::for_mosaic(&greycard_ai::DENOISE_BEST, xtrans));
    let mut learned = Learned {
        model,
        asks,
        cache: cache.as_ref(),
        card: Ai::new(),
        held: None,
        load: &load,
        tile_on_card: &|| greycard_ai::denoise::webgpu_tile(asks),
        stands_in: None,
        short: Some(&|| eprintln!("{CARD_SHORT}")),
        settled: &settled,
    };
    let mut answer = |prepared: &_| learned.answer(frame, prepared);
    develop_learned_with_answer(frame, settings, want_camera, &mut answer)
}

/// The prepares and answers the learned path runs, with `answer` the
/// network's answer for one prepare (from the cache when it is there).
/// With `want_camera`, the linear DNG's picture is made too, from
/// samples prepared unclipped and without highlight reconstruction —
/// the camera's data plus the denoise and nothing else. The display
/// develop runs whenever a DNG is written, since the DNG's embedded
/// preview comes from it and must read as `--preview`. It takes the
/// DNG's answer when its mosaic is the DNG's to the bit, and a run of
/// its own when it is not: when highlights clip (the reconstruction
/// rebuilt a photosite at its clip, or `Clip` cut a balanced sample
/// over one) or the CA correction moved the mosaic. A frame with
/// neither runs the network once.
fn develop_learned_with_answer(
    frame: &RawFrame,
    settings: &DevelopSettings,
    want_camera: bool,
    answer: &mut dyn FnMut(&greycard_core::develop::Prepared) -> Result<Vec<f32>>,
) -> Result<(greycard_core::develop::Developed, Option<CameraImage>)> {
    // The DNG's samples: the camera's own, plus the denoise and nothing
    // else — no highlight reconstruction, no measured CA, no clip, as
    // [`demosaic`] reads them.
    let dng_settings = DevelopSettings {
        highlights: HighlightMode::Clip,
        chromatic_aberration: None,
        ..settings.clone()
    };
    if want_camera {
        let dng_prepared = prepare_unclipped(frame, &dng_settings, true)?;
        let dng_rgb = answer(&dng_prepared)?;
        let camera = camera_image(frame, &dng_prepared, &dng_rgb, settings.file_shading)?;
        // The display develop, whose rendering the DNG's preview carries.
        let prepared = prepare(frame, settings, true)?;
        let same = same_input(&prepared, &dng_prepared);
        drop(dng_prepared);
        let mut rgb = if same {
            dng_rgb
        } else {
            drop(dng_rgb);
            tracing::info!(
                "the display develop's mosaic is not the DNG's ({} photosites rebuilt, CA {}): a run of its own",
                prepared.highlights.map_or(0, |h| h.clipped),
                if prepared.chromatic_aberration.is_some() {
                    "corrected"
                } else {
                    "off"
                }
            );
            answer(&prepared)?
        };
        warp_answer(frame, &prepared, &mut rgb, settings.file_shading);
        Ok((finish(prepared, rgb, None, None, settings)?, Some(camera)))
    } else {
        let prepared = prepare(frame, settings, true)?;
        let mut rgb = answer(&prepared)?;
        warp_answer(frame, &prepared, &mut rgb, settings.file_shading);
        Ok((finish(prepared, rgb, None, None, settings)?, None))
    }
}

/// The file's gain maps and warps on the network's answer, as core's
/// develop runs them between its demosaic and its finish: the profile's
/// vignetting stands down for a file with gain maps, so a develop that
/// left them out would correct the shading nowhere.
fn warp_answer(
    frame: &RawFrame,
    prepared: &greycard_core::develop::Prepared,
    rgb: &mut Vec<f32>,
    shading: bool,
) {
    apply_dng_warps(
        frame,
        rgb,
        (prepared.width, prepared.height),
        1,
        prepared.warp_limit(),
        shading,
    );
}

/// Whether two prepares give the network the same input: the mosaic to
/// the bit, its pattern, and the noise model it is told.
fn same_input(a: &greycard_core::develop::Prepared, b: &greycard_core::develop::Prepared) -> bool {
    a.width == b.width
        && a.height == b.height
        && a.pattern == b.pattern
        && a.noise_model() == b.noise_model()
        && a.samples.len() == b.samples.len()
        && a.samples
            .iter()
            .zip(&b.samples)
            .all(|(x, y)| x.to_bits() == y.to_bits())
}

/// The linear DNG's camera-space picture of a denoiser's answer: the
/// file's warps in, the white balance's gains back out, a saturated
/// sample at 1.0 in its own channel — as [`demosaic`] ends.
fn camera_image(
    frame: &RawFrame,
    prepared: &greycard_core::develop::Prepared,
    rgb: &[f32],
    shading: bool,
) -> Result<CameraImage> {
    let (w, h) = (prepared.width, prepared.height);
    let mut rgb = rgb.to_vec();
    apply_dng_warps(frame, &mut rgb, (w, h), 1, prepared.gains, shading);
    apply_gains_rgb(&mut rgb, prepared.gains.map(|g| 1.0 / g));
    for s in &mut rgb {
        *s = s.clamp(0.0, 1.0);
    }
    Ok(CameraImage::from_data(w, h, rgb)?)
}

/// The camera profile a run asks for: nothing for the file's own, a
/// path to a DCP, or a name in the profile directory. Unlike a develop
/// from a sidecar, which falls back to the file's own calibrations and
/// says so in the log, a profile asked for outright and not found is an
/// error: the picture would not be the one that was asked for.
fn chosen_profile(name: &str) -> Result<Option<std::sync::Arc<greycard_core::Profile>>> {
    use greycard_edit::camera::ProfileChoice;
    let ProfileChoice::Named(name) = ProfileChoice::from_name(name) else {
        return Ok(None);
    };
    let path = profile_path(&name, greycard_edit_io::profiles::store_dir().as_deref())?;
    let dcp = greycard_core::Dcp::load(&path)
        .with_context(|| format!("reading {} as a camera profile", path.display()))?;
    let profile = dcp
        .profile()
        .with_context(|| format!("using {} as a camera profile", path.display()))?;
    Ok(Some(std::sync::Arc::new(profile)))
}

/// Where `--camera-profile`'s value is: a file named by its path (one
/// ending in `.dcp`, or one that is there), else a name in the profile
/// directory `dir`, its subfolders joined by `/` as an edit names it.
/// A value that is neither says which it failed to be.
fn profile_path(name: &str, dir: Option<&std::path::Path>) -> Result<PathBuf> {
    let as_path = std::path::Path::new(name);
    if name.to_lowercase().ends_with(".dcp") || as_path.is_file() {
        return Ok(as_path.to_path_buf());
    }
    // A path that is not there, not a name: said once, here.
    if !greycard_edit_io::profiles::is_name(name) {
        anyhow::bail!("{name}: no such file");
    }
    let Some(dir) = dir else {
        anyhow::bail!("{name}: no such file, and no profile directory on this machine");
    };
    match greycard_edit_io::profiles::path_in(Some(dir), name) {
        Some(path) if path.is_file() => Ok(path),
        Some(_) => anyhow::bail!(
            "{name}: no such file, and no profile of that name in {}",
            dir.display()
        ),
        None => anyhow::bail!("{name}: no such file"),
    }
}

/// The lens database a run wants, read before anything long happens,
/// so a machine without one hears about it at once and not after a
/// develop it is going to throw away.
fn lens_database(lens: &greycard_edit::Lens) -> Result<Option<greycard_lens::Database>> {
    if !lens.wants_profile() {
        return Ok(None);
    }
    // An Adobe profile picked by hand wants no database; one there
    // gives it the body's sensor size.
    if let greycard_edit::LensChoice::Lcp(file) = &lens.chosen {
        let path = lcp_path(file, greycard_edit_io::profiles::store_dir().as_deref())?;
        greycard_lens::Lcp::read(&path)
            .with_context(|| format!("reading {} as a lens profile", path.display()))?;
        return Ok(greycard_lens::Store::user()
            .ok()
            .and_then(|s| s.load())
            .map(|(db, _)| db));
    }
    let store = greycard_lens::Store::user().context("finding the lens database")?;
    let (db, from) = store.load().with_context(|| {
        format!(
            "no lens database in {} or lensfun's own places; run `greycard lenses --fetch` to get it",
            store.dir().display()
        )
    })?;
    tracing::info!(
        "lens database from {} ({} lenses, {} cameras)",
        from.display(),
        db.lenses.len(),
        db.cameras.len()
    );
    Ok(Some(db))
}

/// `--lens-pick`'s value as the edit holds a lens picked by hand: an
/// Adobe profile by its file (`.lcp`), else a lens of the database's
/// by its name.
fn picked_lens(value: &str) -> greycard_edit::LensChoice {
    if value.to_lowercase().ends_with(".lcp") {
        greycard_edit::LensChoice::Lcp(value.to_string())
    } else {
        greycard_edit::LensChoice::Database(value.to_string())
    }
}

/// Where the Adobe profile `--lens-pick` names is, as `profile_path`
/// finds a camera profile: the value as typed, a file named by its
/// path when one is there, else a name in the profile directory `dir`,
/// its folders joined by `/` as an edit names it (or by `\` on
/// Windows, as a path is typed there). Only a value typed on the
/// command line comes here: the develop reads no sidecar, so no
/// edit's name is ever read against the working directory. A value
/// that is neither says which it failed to be.
fn lcp_path(typed: &str, dir: Option<&std::path::Path>) -> Result<PathBuf> {
    let as_path = std::path::Path::new(typed);
    if as_path.is_file() {
        return Ok(as_path.to_path_buf());
    }
    #[cfg(windows)]
    let name = typed.replace('\\', "/");
    #[cfg(not(windows))]
    let name = typed.to_string();
    // A path that is not there, not a name: said once, here.
    if !greycard_core::profile_folder::is_name(&name) {
        anyhow::bail!("{typed}: no such file");
    }
    let Some(dir) = dir else {
        anyhow::bail!("{typed}: no such file, and no profile directory on this machine");
    };
    match greycard_lens::lcp::path_in(dir, &name) {
        Some(path) if path.is_file() => Ok(path),
        Some(_) => anyhow::bail!(
            "{typed}: no such file, and no lens profile of that name in {}",
            dir.display()
        ),
        None => anyhow::bail!("{typed}: no such file, and not a lens profile's name (FILE.lcp)"),
    }
}

/// The lens's corrections on the developed picture, standing at
/// `orientation` from the sensor: the profile through
/// `greycard_lens::picked_correction`, as the editor's engine has it,
/// then the edit's own.
fn correct_lens(
    image: &mut WorkingImage,
    (make, model, shot, raw): (&str, &str, &greycard_core::raw::Shot, bool),
    orientation: Orientation,
    lens: &greycard_edit::Lens,
    db: Option<&greycard_lens::Database>,
) -> Result<()> {
    // What the database makes of the file, for the log.
    let _ = db.filter(|_| lens.chosen.is_from_file()).and_then(|db| {
        let l = db.lookup_shot(make, model, shot, raw);
        match (l.lens, l.camera) {
            (Some(lens), camera) => {
                tracing::info!(
                    "lens profile {}{}",
                    lens.name(),
                    if l.from_body {
                        ", the fixed lens, taken from the body"
                    } else {
                        ""
                    }
                );
                let p = greycard_lens::Profile {
                    lens,
                    camera,
                    from_body: l.from_body,
                };
                if p.measured_on_smaller_sensor() {
                    tracing::info!(
                        "{}: measured on a smaller sensor, the corners reach r={:.2}; the vignetting is held at its edge past r=1",
                        lens.name(),
                        p.reach()
                    );
                }
                if camera.is_none() {
                    tracing::warn!(
                        "{}: body not in the lens database, the lens's own format assumed",
                        lens.name()
                    );
                }
                Some(greycard_lens::Profile {
                    lens,
                    camera,
                    from_body: l.from_body,
                })
            }
            (None, _) => {
                tracing::warn!(
                    "no lens profile for {}",
                    shot.lens_model
                        .as_deref()
                        .unwrap_or("a file that names no lens")
                );
                None
            }
        }
    });
    let path;
    let pick = match &lens.chosen {
        greycard_edit::LensChoice::FromFile => greycard_lens::Pick::FromFile,
        greycard_edit::LensChoice::Database(name) => greycard_lens::Pick::Named(name),
        greycard_edit::LensChoice::Lcp(file) => {
            path = lcp_path(file, greycard_edit_io::profiles::store_dir().as_deref())?;
            greycard_lens::Pick::Adobe(&path)
        }
    };
    let correction = lens
        .wants_profile()
        .then(|| {
            greycard_lens::picked_correction(
                db,
                (make, model, shot, raw),
                pick,
                (image.width, image.height),
                orientation,
            )
        })
        .flatten();
    if let (
        greycard_edit::LensChoice::Database(name) | greycard_edit::LensChoice::Lcp(name),
        true,
    ) = (&lens.chosen, lens.wants_profile())
    {
        anyhow::ensure!(
            correction.is_some(),
            "--lens-pick {name}: no profile for it here for {make} {model}"
        );
        tracing::info!("lens profile picked by hand: {name}");
    }
    for c in lens.corrections(correction) {
        let start = std::time::Instant::now();
        let (corrected, stats) = greycard_core::develop::lens::correct(image, &c);
        *image = corrected;
        tracing::info!(
            "lens corrected in {:.2} s: scale {:.4}{}{}{}{}",
            start.elapsed().as_secs_f32(),
            stats.scale,
            if c.distortion.is_some() {
                ", distortion"
            } else {
                ""
            },
            if c.chromatic_aberration.is_some() {
                ", chromatic aberration"
            } else {
                ""
            },
            match stats.corner_gain {
                Some(g) => format!(", vignetting (corner gain {g:.3})"),
                None => String::new(),
            },
            if stats.resampled { "" } else { ", no resample" },
        );
    }
    // After the geometry, so the resample does not smear a chroma the
    // defringe has just neutralized, and before the sharpen.
    // The radius is in the sensor's pixels, as in the editor.
    if let Some(options) = lens
        .defringe()
        .map(|o| o.at_pixels_per_site(shot.pixels_per_site()))
    {
        let start = std::time::Instant::now();
        let stats = defringe::defringe(image, &options);
        tracing::info!(
            "defringed in {:.2} s: radius {:.1}, threshold {:.0}, {:.3}% of the frame replaced, of the {:.3}% over the threshold; mean Oklab chroma there {:.4} to {:.4}",
            start.elapsed().as_secs_f32(),
            stats.radius,
            options.threshold,
            stats.fraction * 100.0,
            stats.over_threshold * 100.0,
            stats.chroma_before,
            stats.chroma_after,
        );
    }
    Ok(())
}

/// Everything after the engine's develop, in the order the editor's
/// worker runs it: the lens correction, the defringe that follows it,
/// the local contrast, the dehaze, then the capture sharpening.
/// Hands back what the sharpen did; the local contrast and the
/// dehaze log what they did, and the dehaze's transmission is
/// written to `dehaze_map` when a path is given.
///
/// The sharpen is last because the correction resamples. Sharpening
/// first would leave the resample to blur what had just been
/// sharpened, and the point spread the deconvolution assumes, measured
/// on the mosaic, would no longer be the picture's. So it runs here,
/// where the worker has it.
///
/// `db` is the lens database [`lens_database`] read before the decode,
/// or none when no profile is asked for.
// The picture, its camera, the lens, each op's options, and what was measured.
#[allow(clippy::too_many_arguments)]
fn correct_and_sharpen(
    image: &mut WorkingImage,
    identity: (&str, &str, &greycard_core::raw::Shot, bool),
    orientation: Orientation,
    lens: &greycard_edit::Lens,
    db: Option<&greycard_lens::Database>,
    detail: Option<LocalContrastOptions>,
    dehazing: Option<DehazeOptions>,
    dehaze_map: Option<&std::path::Path>,
    sharpening: Option<sharpen::SharpenOptions>,
    measured_radius: Option<f32>,
    clip_level: f32,
) -> Result<Option<sharpen::SharpenStats>> {
    correct_lens(image, identity, orientation, lens, db)?;
    // Before the sharpen, as the worker has it. The sharpen reads what
    // is flat from the picture before it (its guide, dehazed with the
    // picture), so that the grain the local contrast lifts is not
    // taken for detail.
    let mut guide = (detail.is_some() && sharpening.is_some()).then(|| image.clone());
    if let Some(options) = detail {
        let start = std::time::Instant::now();
        let stats = local_contrast(image, &options, clip_level);
        tracing::info!(
            "local contrast in {:.2} s: texture {:+.2} at {} px, clarity {:+.2} at {} px, \
             structure {:+.2} at {} px",
            start.elapsed().as_secs_f32(),
            options.texture,
            stats.texture_radius,
            options.clarity,
            stats.clarity_radius,
            options.structure,
            stats.structure_radius,
        );
    }
    // After the local contrast and before the sharpen, whose contrast
    // threshold is measured on the picture it gets.
    if let Some(options) = dehazing {
        let start = std::time::Instant::now();
        let d = match (dehaze_map, guide.as_mut()) {
            (Some(path), guide) => {
                // The guide dehazed by the model fitted on the picture
                // before the dehaze, the picture's own.
                if let Some(g) = guide {
                    dehaze::dehaze_also(&mut image.clone(), g, &options);
                }
                let (d, map) = dehaze::dehaze_with_map(image, &options);
                write_transmission(&map, image.width, image.height, path)?;
                d
            }
            (None, Some(g)) => dehaze::dehaze_also(image, g, &options),
            (None, None) => dehaze::dehaze(image, &options),
        };
        tracing::info!(
            "dehazed {:+.0} (strength {:.2}) in {:.2} s: airlight R {:.3} G {:.3} B {:.3}, map at 1/{}, transmission mean {:.2} least {:.2}",
            d.amount * 100.0,
            d.strength,
            start.elapsed().as_secs_f32(),
            d.airlight[0],
            d.airlight[1],
            d.airlight[2],
            d.factor,
            d.transmission_mean,
            d.transmission_min,
        );
    }
    // A fixed radius is in the sensor's pixels, as in the editor.
    let per_site = identity.2.pixels_per_site();
    Ok(sharpening.map(|options| {
        let options = options.at_pixels_per_site(per_site);
        sharpen::sharpen_with_mask(image, guide.as_ref(), &options, measured_radius, clip_level).0
    }))
}

/// The dehaze's transmission as an 8-bit grey PNG: 0 to 1 onto
/// black to white, so the floor shows as dark grey and a negative
/// amount, whose transmission is over one, as white throughout.
fn write_transmission(
    map: &[f32],
    width: usize,
    height: usize,
    path: &std::path::Path,
) -> Result<()> {
    let data: Vec<u8> = map
        .iter()
        .map(|&t| (t.clamp(0.0, 1.0) * 255.0).round() as u8)
        .collect();
    let grey = image::GrayImage::from_raw(width as u32, height as u32, data)
        .context("the transmission map's size")?;
    grey.save(path)
        .with_context(|| format!("writing {}", path.display()))?;
    eprintln!("wrote the transmission map to {}", path.display());
    Ok(())
}

struct Outputs<'a> {
    dng: Option<&'a std::path::Path>,
    compression: Compression,
    tiff: Option<&'a std::path::Path>,
    preview: Option<&'a std::path::Path>,
    /// The dehaze's transmission map, a grey PNG.
    dehaze_map: Option<&'a std::path::Path>,
    on_exists: OnExists,
}

impl Outputs<'_> {
    /// Where a wanted output goes with the policy applied, warning
    /// what it made of a file being there already; none when the
    /// output was not asked for, or when the policy leaves what is
    /// there. An error when it would be written over `source`, the
    /// file being developed.
    fn target(
        &self,
        source: &std::path::Path,
        wanted: Option<&std::path::Path>,
    ) -> Result<Option<PathBuf>> {
        let Some(wanted) = wanted else {
            return Ok(None);
        };
        let resolved = self.on_exists.resolve(wanted);
        match &resolved {
            Resolved::Replaced(path) if same_file(path, source) => anyhow::bail!(
                "{} is the file being developed: a develop is never written over its source",
                path.display()
            ),
            Resolved::Free(_) => {}
            Resolved::Renamed { path, asked } => tracing::warn!(
                "{} is there already: writing {} instead",
                asked.display(),
                path.display()
            ),
            Resolved::Replaced(path) => {
                tracing::warn!("{} is there already: writing over it", path.display())
            }
            Resolved::Skipped(path) => {
                tracing::warn!("skipped {}: it is there already", path.display())
            }
        }
        Ok(resolved.path().map(std::path::Path::to_path_buf))
    }

    /// Every output asked for of `source`, with the policy applied.
    /// None at all left to write is not a failure, but it is worth a
    /// warning.
    fn targets(&self, source: &std::path::Path) -> Result<Targets> {
        let targets = Targets {
            dng: self.target(source, self.dng)?,
            tiff: self.target(source, self.tiff)?,
            preview: self.target(source, self.preview)?,
            dehaze_map: self.target(source, self.dehaze_map)?,
        };
        if targets.nothing() {
            tracing::warn!("nothing left to write");
        }
        Ok(targets)
    }
}

/// Whether two paths name one file: by their canonical forms where both
/// have one, else as written; and on Unix by the file itself, so a hard
/// link is seen too.
fn same_file(a: &std::path::Path, b: &std::path::Path) -> bool {
    let one_path = match (a.canonicalize(), b.canonicalize()) {
        (Ok(a), Ok(b)) => a == b,
        _ => a == b,
    };
    one_path || one_inode(a, b)
}

/// Whether two paths lead to one file on one device.
#[cfg(unix)]
fn one_inode(a: &std::path::Path, b: &std::path::Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    match (a.metadata(), b.metadata()) {
        (Ok(a), Ok(b)) => (a.dev(), a.ino()) == (b.dev(), b.ino()),
        _ => false,
    }
}

/// Windows has no stable call for it in the standard library.
#[cfg(not(unix))]
fn one_inode(_: &std::path::Path, _: &std::path::Path) -> bool {
    false
}

/// The paths the outputs actually go to.
struct Targets {
    dng: Option<PathBuf>,
    tiff: Option<PathBuf>,
    preview: Option<PathBuf>,
    dehaze_map: Option<PathBuf>,
}

impl Targets {
    fn nothing(&self) -> bool {
        self.dng.is_none()
            && self.tiff.is_none()
            && self.preview.is_none()
            && self.dehaze_map.is_none()
    }
}

/// What a dual demosaic decided, as the log says it: the threshold,
/// where it came from, and the share the method's soft half gave.
fn dual_line(stats: &DualStats, method: Option<DemosaicMethod>) -> String {
    let soft = match method {
        Some(DemosaicMethod::Markesteijn3Bilinear | DemosaicMethod::MimizanBilinear) => "bilinear",
        _ => "VNG4",
    };
    format!(
        "dual demosaic contrast threshold {:.0}{}; {:.1}% of the frame from {soft}",
        stats.threshold * 100.0,
        match stats.source {
            ThresholdSource::Noise => " at mid grey, from the noise model",
            ThresholdSource::Tiles => " from the flattest tile",
            ThresholdSource::Fixed => "",
        },
        stats.flat_fraction * 100.0
    )
}

/// The demosaic for a raw of `layout`: the one asked when its mosaic
/// takes it, refused in words when it does not; the mosaic's default
/// when none was asked.
fn demosaic_for(layout: &SensorLayout, asked: Option<DemosaicMethod>) -> Result<DemosaicMethod> {
    let SensorLayout::Cfa(pattern) = layout else {
        return Ok(asked.unwrap_or_default());
    };
    match asked {
        None => Ok(DemosaicMethod::default_for(pattern)),
        Some(m) if m.takes(pattern) => Ok(m),
        Some(m) => {
            let takes: Vec<&str> = DemosaicMethod::for_pattern(pattern)
                .iter()
                .map(|m| m.name())
                .collect();
            anyhow::bail!(
                "--demosaic {} is not a demosaic for this raw's {pattern} mosaic; it takes {}",
                m.name(),
                takes.join(", ")
            )
        }
    }
}

/// What the CLI runs after the engine's develop and its lens: the
/// dehaze, then the sharpen.
struct After {
    dehaze: Option<greycard_core::develop::dehaze::DehazeOptions>,
    sharpen: Option<sharpen::SharpenOptions>,
}

// The file, its outputs, and each flag group the command line parsed apart.
#[allow(clippy::too_many_arguments)]
fn run_develop(
    file: &std::path::Path,
    outputs: &Outputs<'_>,
    settings: &DevelopSettings,
    after: After,
    demosaic_asked: Option<DemosaicMethod>,
    exposure: f64,
    ai_denoise: Option<&(PathBuf, Option<&'static greycard_ai::Model>)>,
    lens: &greycard_edit::Lens,
    detail: Option<LocalContrastOptions>,
) -> Result<()> {
    if greycard_core::picture::is_picture_path(file) {
        if ai_denoise.is_some() {
            tracing::warn!(
                "--ai-denoise needs a mosaic; {} is a picture already rendered, so it is ignored",
                file.display()
            );
        }
        return run_develop_picture(
            file,
            outputs,
            lens,
            detail,
            settings.denoise,
            after,
            exposure,
        );
    }
    // What is already there decides the names before the developing,
    // so a run that would write nothing does nothing.
    let targets = outputs.targets(file)?;
    if targets.nothing() {
        return Ok(());
    }
    let db = lens_database(lens)?;
    let (frame, mut metadata) = RawlerDecoder
        .decode_path_with_metadata(file)
        .with_context(|| format!("decoding {}", file.display()))?;
    // The outputs name the body as the camera wrote it, and the lens
    // where the file names none.
    greycard_core::exif::name_camera(&mut metadata, frame.shot.camera.as_ref());
    let identity = (frame.make.as_str(), frame.model.as_str(), &frame.shot, true);
    if let Some(name) = greycard_engine::lens::named(identity, lens, db.as_ref()) {
        greycard_core::exif::name_lens(&mut metadata, &name);
    }
    greycard_core::exif::name_lens_from_spec(&mut metadata);
    let settings = &DevelopSettings {
        demosaic: demosaic_for(&frame.layout, demosaic_asked)?,
        // A DCP's look table is read where the editor's default
        // develop of this body reads it, its capture's lift and all.
        look_baseline: greycard_edit::Edit {
            lift: greycard_edit::baseline::FrameStart::of_frame(&frame).lift,
            ..Default::default()
        }
        .look_baseline(
            &frame.make,
            &frame.model,
            greycard_edit::baseline::headroom(&frame),
        ),
        ..settings.clone()
    };
    let (mut developed, camera) = match ai_denoise {
        Some(model) => develop_learned(&frame, settings, model, targets.dng.is_some()),
        None => develop(&frame, settings)
            .map(|d| (d, None))
            .map_err(anyhow::Error::from),
    }
    .with_context(|| format!("developing {}", file.display()))?;
    // A DNG that corrects its own lens has the last word on it, and
    // the aberration measured on the mosaic over the profile's, as in
    // the editor.
    let lens = &lens
        .over_file(greycard_edit::lens::FileCorrects::of(
            &frame.dng.post,
            frame.dng.has_gain_maps(),
        ))
        .over_measured_ca(developed.chromatic_aberration.is_some());
    let headroom = greycard_edit::baseline::shown(greycard_edit::baseline::headroom(&frame));
    let sharpened = correct_and_sharpen(
        &mut developed.image,
        (&frame.make, &frame.model, &frame.shot, true),
        // The develop stands the picture as its tag says.
        frame.orientation,
        lens,
        db.as_ref(),
        // A merge's levels read as its reference frame's.
        detail.map(|o| o.at_headroom(headroom)),
        after.dehaze.map(|o| o.at_headroom(headroom)),
        targets.dehaze_map.as_deref(),
        after.sharpen.map(|o| o.at_headroom(headroom)),
        developed.sharpen_radius,
        developed.clip_level,
    )?;
    let wb = &developed.white_balance;
    let g = wb.coefficients_f32();
    tracing::info!(
        "white {:.0} K, Duv {:+.4}; gains R {:.4} G {:.4} B {:.4}; {}x{}",
        wb.temp_tint.cct,
        wb.temp_tint.duv,
        g[0],
        g[1],
        g[2],
        developed.image.width,
        developed.image.height
    );
    if let Some(ca) = &developed.chromatic_aberration {
        if ca.corrected {
            tracing::info!(
                "chromatic aberration up to {:.2} px red, {:.2} px blue; fitted to {} tiles",
                ca.max_shift[0],
                ca.max_shift[1],
                ca.blocks
            );
        } else {
            tracing::warn!(
                "chromatic aberration not corrected ({} usable tiles)",
                ca.blocks
            );
        }
    }
    if let Some(d) = &developed.dual {
        tracing::info!("{}", dual_line(d, developed.demosaic));
    }
    if let Some(n) = &developed.noise {
        let m = &n.model;
        tracing::info!(
            "noise at mid grey: sigma R {:.5} G {:.5} B {:.5} (a {:.2e} {:.2e} {:.2e}, b {:.2e} {:.2e} {:.2e}) from {:?} blocks",
            m.sigma(0, MID_GREY),
            m.sigma(1, MID_GREY),
            m.sigma(2, MID_GREY),
            m.a[0],
            m.a[1],
            m.a[2],
            m.b[0],
            m.b[1],
            m.b[2],
            n.blocks
        );
        if n.raised != [1.0; 3] {
            tracing::info!(
                "its noise comes in clumps: that level is raised, R {:.2} G {:.2} B {:.2} times the variance measured",
                n.raised[0],
                n.raised[1],
                n.raised[2]
            );
        }
    }
    if let Some(h) = &developed.hot_pixels {
        tracing::info!(
            "hot pixels: {} hot and {} dead photosites replaced",
            h.hot,
            h.dead
        );
    }
    if let Some(s) = &sharpened {
        tracing::info!(
            "sharpened: radius {:.2} (the mosaic says {}), {} iterations, contrast threshold {:.0}%, {:.0}% of the picture, {:.2}% clipped",
            s.radius,
            developed
                .sharpen_radius
                .map(|r| format!("{r:.2}"))
                .unwrap_or_else(|| "nothing".into()),
            s.iterations,
            s.threshold * 100.0,
            s.blend_mean * 100.0,
            s.clipped * 100.0
        );
    }
    if let Some(d) = &developed.denoise {
        if let Some(n) = &d.nlm {
            tracing::info!(
                "denoised by non-local means at strength {:.2}: patch radius {}, center weight {:.2}, {} offsets scattered {:.2} up to {} px",
                n.strength,
                n.patch_radius,
                n.center_weight,
                n.patches,
                n.scattering,
                n.max_shift
            );
        }
        if d.scales > 0 {
            tracing::info!(
                "denoised over {} wavelet scales at strength {:.2}",
                d.scales,
                d.strength
            );
        }
    }
    if let Some(h) = &developed.highlights {
        tracing::info!(
            "highlights {} clipped photosites; chrominance R {:+.4} G {:+.4} B {:+.4} from {:?} votes",
            h.clipped,
            h.chrominance[0],
            h.chrominance[1],
            h.chrominance[2],
            h.votes
        );
    }
    if let Some(s) = &developed.segments {
        tracing::info!(
            "segments {:?} per channel, {:?} with a candidate; {} photosites refined",
            s.segments,
            s.candidates,
            s.replaced
        );
    }

    if let Some(path) = &targets.dng {
        // The camera-space picture the develop itself made: the learned
        // denoiser's answer when there is one, else the demosaic's — not
        // a second demosaic, which would leave --ai-denoise out of the
        // DNG the preview and the TIFF carry.
        let camera_denoised = camera.is_some();
        let image = match camera {
            Some(image) => image,
            None => {
                demosaic(&frame, settings)
                    .with_context(|| format!("demosaicing {}", file.display()))?
                    .image
            }
        };
        // The embedded preview is what a browser or a culling tool shows
        // before it decodes anything, so it gets the same rendering as
        // --preview, at as-shot exposure, and at reduced size since it is
        // stored as an 8-bit JPEG.
        let preview = srgb_preview(&developed.image, 0.0)?;
        let preview = image::imageops::resize(
            &preview,
            preview.width().min(1024),
            (preview.height() * preview.width().min(1024) / preview.width()).max(1),
            image::imageops::FilterType::Triangle,
        );
        // The developed image is in display orientation; the DNG stores
        // everything in sensor orientation and says how to turn it.
        let preview = unorient(preview, frame.orientation);
        let options = LinearDngOptions {
            compression: outputs.compression,
            metadata: Some(&metadata),
            preview: Some(&preview),
            software: None,
            headroom: None,
            // The learned denoiser's answer is the DNG's samples.
            noise_reduced: camera_denoised,
        };
        let file =
            std::fs::File::create(path).with_context(|| format!("creating {}", path.display()))?;
        let mut writer = std::io::BufWriter::new(file);
        write_linear_dng(
            &mut writer,
            &frame,
            &image,
            developed.white_balance.coefficients_f32(),
            &options,
        )
        .with_context(|| format!("writing {}", path.display()))?;
        std::io::Write::flush(&mut writer)?;
        eprintln!("wrote {}", path.display());
    }
    // The developed picture is in sensor orientation; the EXIF says so
    // for the TIFF and the preview alike, as the DNG's does.
    let source_name = file.file_name().map(|n| n.to_string_lossy().into_owned());
    let focal_length_35mm = greycard_core::decode::focal_length_35mm(file);
    let provenance = |width: u32, height: u32, srgb: bool| greycard_core::exif::Provenance {
        metadata: &metadata,
        software: SOFTWARE,
        width,
        height,
        srgb,
        written: Some(std::time::SystemTime::now()),
        source_name: source_name.as_deref(),
        output: None,
        edit: None,
        rights: &greycard_core::exif::NO_RIGHTS,
        focal_length_35mm,
    };
    if let Some(path) = &targets.tiff {
        let (w, h) = (developed.image.width as u32, developed.image.height as u32);
        write_linear_tiff(&developed.image, path, &provenance(w, h, false))?;
        eprintln!("wrote {}", path.display());
    }
    if let Some(path) = &targets.preview {
        let preview = srgb_preview(&developed.image, exposure)?;
        save_preview(
            &preview,
            path,
            &provenance(preview.width(), preview.height(), true),
        )?;
        eprintln!("wrote {}", path.display());
    }
    Ok(())
}

/// A picture that is not a raw: nothing to develop, so only the
/// profiled denoise (`denoising`, by the noise measured on the
/// picture, first of all), the lens correction, the dehaze, the
/// capture sharpening and the outputs apply; a DNG is
/// refused, since there is no camera space to write. `exposure`
/// reaches `--preview` the way it does on the raw path; `--ai-denoise`
/// is the caller's to reject before this is called, since the learned
/// denoiser wants a Bayer mosaic a picture does not have.
///
/// The sharpen runs where [`correct_and_sharpen`] puts it for a raw:
/// after the lens correction, on the same reasoning (notes §88). A
/// picture has no mosaic to measure a point spread from, so the
/// radius is always what the options themselves say (`Auto` falling
/// back to [`sharpen::DEFAULT_RADIUS`]); the clip level is the
/// picture's own, the same [`greycard_core::picture::Picture::clip_level`]
/// the editor's worker reads off its `Picture` for this path.
fn run_develop_picture(
    file: &std::path::Path,
    outputs: &Outputs<'_>,
    lens: &greycard_edit::Lens,
    detail: Option<LocalContrastOptions>,
    denoising: Option<DenoiseOptions>,
    after: After,
    exposure: f64,
) -> Result<()> {
    anyhow::ensure!(
        outputs.dng.is_none(),
        "a linear DNG wants a raw; {} is a picture already rendered",
        file.display()
    );
    let targets = outputs.targets(file)?;
    if targets.nothing() {
        return Ok(());
    }
    let db = lens_database(lens)?;
    let mut p = greycard_core::picture::decode_picture_path_for(
        file,
        greycard_core::picture::Opened::ByHand,
    )
    .with_context(|| format!("decoding {}", file.display()))?;
    tracing::info!(
        "{}-bit picture taken as {}; {}x{}",
        p.bits,
        p.space,
        p.image.width,
        p.image.height
    );
    let identity = (p.make.as_str(), p.model.as_str(), &p.shot, false);
    if let Some(name) = greycard_engine::lens::named(identity, lens, db.as_ref()) {
        greycard_core::exif::name_lens(&mut p.metadata, &name);
    }
    greycard_core::exif::name_lens_from_spec(&mut p.metadata);
    let clip_level = p.clip_level();
    if let Some(options) = &denoising {
        let (w, h) = (p.image.width, p.image.height);
        let stats = denoise_rendered(&mut p.image.data, w, h, options)?;
        tracing::info!(
            "denoised by the picture's own noise at strength {:.2}",
            stats.nlm.map_or(stats.strength, |n| n.strength)
        );
    }
    let stats = correct_and_sharpen(
        &mut p.image,
        (&p.make, &p.model, &p.shot, false),
        // Turned by its tag at decode, which is not kept.
        Orientation::Normal,
        lens,
        db.as_ref(),
        detail,
        after.dehaze,
        targets.dehaze_map.as_deref(),
        after.sharpen,
        None,
        clip_level,
    )?;
    if let Some(s) = &stats {
        tracing::info!(
            "sharpened: radius {:.2} (no mosaic to measure), {} iterations, contrast threshold {:.0}%, {:.0}% of the picture, {:.2}% clipped",
            s.radius,
            s.iterations,
            s.threshold * 100.0,
            s.blend_mean * 100.0,
            s.clipped * 100.0
        );
    }
    let source_name = file.file_name().map(|n| n.to_string_lossy().into_owned());
    let focal_length_35mm = greycard_core::decode::focal_length_35mm(file);
    let provenance = |width: u32, height: u32, srgb: bool| greycard_core::exif::Provenance {
        metadata: &p.metadata,
        software: SOFTWARE,
        width,
        height,
        srgb,
        written: Some(std::time::SystemTime::now()),
        source_name: source_name.as_deref(),
        output: None,
        edit: None,
        rights: &greycard_core::exif::NO_RIGHTS,
        focal_length_35mm,
    };
    if let Some(path) = &targets.tiff {
        let (w, h) = (p.image.width as u32, p.image.height as u32);
        write_linear_tiff(&p.image, path, &provenance(w, h, false))?;
        eprintln!("wrote {}", path.display());
    }
    if let Some(path) = &targets.preview {
        let preview = srgb_preview(&p.image, exposure)?;
        save_preview(
            &preview,
            path,
            &provenance(preview.width(), preview.height(), true),
        )?;
        eprintln!("wrote {}", path.display());
    }
    Ok(())
}

/// Save an sRGB preview by its extension, with the EXIF where the
/// format has a place for it (JPEG and PNG).
/// The preview with its EXIF and XMP, as a JPEG or a PNG by the
/// path's extension.
fn save_preview(
    preview: &image::RgbImage,
    path: &std::path::Path,
    provenance: &greycard_core::exif::Provenance<'_>,
) -> Result<()> {
    use image::codecs::{
        jpeg::{JpegEncoder, PixelDensity},
        png::PngEncoder,
    };
    use image::{ExtendedColorType, ImageEncoder};
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase)
        .unwrap_or_default();
    let (w, h) = (preview.width(), preview.height());
    let exif = greycard_core::exif::payload(provenance)?;
    let mut bytes = Vec::new();
    match ext.as_str() {
        "jpg" | "jpeg" => {
            let mut enc = JpegEncoder::new_with_quality(&mut bytes, 92);
            enc.set_pixel_density(PixelDensity::dpi(greycard_core::exif::EXPORT_PPI));
            enc.set_exif_metadata(exif)?;
            enc.write_image(preview.as_raw(), w, h, ExtendedColorType::Rgb8)?;
        }
        "png" => {
            let mut enc = PngEncoder::new(&mut bytes);
            enc.set_exif_metadata(exif)?;
            enc.write_image(preview.as_raw(), w, h, ExtendedColorType::Rgb8)?;
            bytes = greycard_core::exif::with_png_resolution(bytes);
        }
        _ => {
            return preview
                .save(path)
                .with_context(|| format!("writing {}", path.display()));
        }
    }
    let bytes = greycard_core::exif::with_xmp(bytes, provenance);
    std::fs::write(path, bytes).with_context(|| format!("writing {}", path.display()))
}

/// Undo a display orientation, taking an image back to how the sensor saw it.
fn unorient(image: image::RgbImage, orientation: Orientation) -> image::RgbImage {
    use image::imageops::{flip_horizontal, flip_vertical, rotate90, rotate180, rotate270};
    match orientation {
        Orientation::Normal => image,
        Orientation::FlipHorizontal => flip_horizontal(&image),
        Orientation::Rotate180 => rotate180(&image),
        Orientation::FlipVertical => flip_vertical(&image),
        // Transpose and transverse are their own inverses.
        Orientation::Transpose => flip_horizontal(&rotate90(&image)),
        Orientation::Transverse => flip_vertical(&rotate90(&image)),
        Orientation::Rotate90 => rotate270(&image),
        Orientation::Rotate270 => rotate90(&image),
    }
}

/// A number or `auto`.
#[derive(Debug, Clone, Copy)]
struct AutoUsize(Option<usize>);

impl std::str::FromStr for AutoUsize {
    type Err = String;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        if s == "auto" {
            return Ok(Self(None));
        }
        s.parse()
            .map(Some)
            .map(Self)
            .map_err(|_| format!("{s}: want auto or a number"))
    }
}

/// A number or `auto`.
#[derive(Debug, Clone, Copy)]
struct AutoF32(Option<f32>);

impl std::str::FromStr for AutoF32 {
    type Err = String;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        if s == "auto" {
            return Ok(Self(None));
        }
        s.parse()
            .map(Some)
            .map(Self)
            .map_err(|_| format!("{s}: want auto or a number"))
    }
}

#[cfg(test)]
mod tests {
    /// `--camera-profile` takes a path to a file, or a name in the
    /// profile directory; a value that is neither says why.
    #[test]
    fn a_camera_profile_is_a_path_or_a_name_in_the_directory() {
        let dir = std::env::temp_dir().join(format!("greycard-cli-dcp-{}", std::process::id()));
        greycard_core::testing::remove_dir_retry(&dir);
        let store = dir.join("profiles");
        std::fs::create_dir_all(store.join("Camera").join("Body")).unwrap();
        let file = dir.join("loose profile");
        std::fs::write(&file, b"x").unwrap();
        let named = store.join("Camera").join("Body").join("Standard.dcp");
        std::fs::write(&named, b"x").unwrap();
        // A path, whatever its extension, and one ending in .dcp as
        // given (its reading says if it is not there).
        let path = file.to_str().unwrap();
        assert_eq!(profile_path(path, Some(&store)).unwrap(), file);
        assert_eq!(profile_path("x.dcp", None).unwrap(), PathBuf::from("x.dcp"));
        // A name in the directory, folders and all.
        assert_eq!(
            profile_path("Camera/Body/Standard", Some(&store)).unwrap(),
            named
        );
        // A path that is not there, and a name the directory has not.
        let missing = dir.join("x");
        for value in ["./x", missing.to_str().unwrap()] {
            let said = profile_path(value, Some(&store)).unwrap_err().to_string();
            assert!(said.contains("no such file"), "{said}");
            assert!(!said.contains("finding the profile directory"), "{said}");
        }
        let said = profile_path("Camera/Body/Vivid", Some(&store))
            .unwrap_err()
            .to_string();
        assert!(said.contains("no profile of that name"), "{said}");
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// `--lens-pick`'s profile is a file named by its path when one is
    /// there, else a name in the profile directory, folders and all; a
    /// value that is neither names both in its error.
    #[test]
    fn a_lens_profile_is_a_path_or_a_name_in_the_directory() {
        let dir =
            std::env::temp_dir().join(format!("greycard-cli-lcp-path-{}", std::process::id()));
        greycard_core::testing::remove_dir_retry(&dir);
        let store = dir.join("profiles");
        std::fs::create_dir_all(store.join("Canon")).unwrap();
        let loose = dir.join("loose.lcp");
        std::fs::write(&loose, b"x").unwrap();
        let named = store.join("Canon").join("EF 50mm.lcp");
        std::fs::write(&named, b"x").unwrap();
        // A path that is there, as given.
        let path = loose.to_str().unwrap();
        assert_eq!(lcp_path(path, Some(&store)).unwrap(), loose);
        // A name in the directory, at the top or in a maker's folder.
        std::fs::write(store.join("Top.LCP"), b"x").unwrap();
        assert_eq!(
            lcp_path("Top.LCP", Some(&store)).unwrap(),
            store.join("Top.LCP")
        );
        assert_eq!(lcp_path("Canon/EF 50mm.lcp", Some(&store)).unwrap(), named);
        // Typed as Windows separates its folders: a name there, and on
        // other systems a file name with a `\` in it, which no
        // directory's name is.
        let typed = lcp_path("Canon\\EF 50mm.lcp", Some(&store));
        #[cfg(windows)]
        assert_eq!(typed.unwrap(), named);
        #[cfg(not(windows))]
        assert!(typed.unwrap_err().to_string().ends_with("no such file"));
        // Neither a file nor a profile in the directory: both named.
        let said = lcp_path("Canon/EF 85mm.lcp", Some(&store))
            .unwrap_err()
            .to_string();
        assert!(
            said.contains("no such file") && said.contains("no lens profile of that name"),
            "{said}"
        );
        let said = lcp_path("Canon/EF 85mm.lcp", None).unwrap_err().to_string();
        assert!(said.contains("no profile directory"), "{said}");
        let said = lcp_path("Canon/EF 50mm.txt", Some(&store))
            .unwrap_err()
            .to_string();
        assert!(said.contains("not a lens profile's name"), "{said}");
        let missing = dir.join("gone.lcp");
        let said = lcp_path(missing.to_str().unwrap(), Some(&store))
            .unwrap_err()
            .to_string();
        assert!(said.ends_with("no such file"), "{said}");
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// A negative value after a space parses for every signed flag,
    /// as `--tint=-4` always did.
    #[test]
    fn a_signed_flag_takes_a_negative_value_after_a_space() {
        use clap::Parser;
        #[derive(Parser)]
        struct Cli {
            #[command(flatten)]
            args: DevelopArgs,
        }
        let cli = Cli::try_parse_from([
            "greycard",
            "a.CR3",
            "--temp",
            "5000",
            "--tint",
            "-4",
            "--exposure",
            "-0.5",
        ])
        .unwrap();
        assert_eq!(cli.args.tint, -4.0);
        assert_eq!(cli.args.exposure, -0.5);
    }

    /// Left out, the demosaic is the mosaic's default; asked, it is
    /// taken where the mosaic takes it and refused where it does not.
    #[test]
    fn the_demosaic_flag_follows_the_raw_s_mosaic() {
        use greycard_core::raw::CfaPattern;
        let xtrans = SensorLayout::Cfa(CfaPattern::xtrans());
        let bayer = SensorLayout::Cfa(CfaPattern::rggb());
        assert_eq!(
            demosaic_for(&xtrans, None).unwrap(),
            DemosaicMethod::Markesteijn3Bilinear
        );
        assert_eq!(
            demosaic_for(&bayer, None).unwrap(),
            DemosaicMethod::AmazeVng4
        );
        assert_eq!(
            demosaic_for(&xtrans, Some(DemosaicMethod::Markesteijn1)).unwrap(),
            DemosaicMethod::Markesteijn1
        );
        let refused = demosaic_for(&xtrans, Some(DemosaicMethod::Amaze))
            .unwrap_err()
            .to_string();
        assert_eq!(
            refused,
            "--demosaic amaze is not a demosaic for this raw's 6x6 (X-Trans) mosaic; \
             it takes markesteijn-3-bilinear, markesteijn-3, markesteijn-1, mimizan-bilinear, \
             mimizan, bilinear"
        );
        assert!(demosaic_for(&bayer, Some(DemosaicMethod::Markesteijn3)).is_err());
    }

    /// The log names the soft half that ran: VNG4 on Bayer, bilinear on
    /// X-Trans.
    #[test]
    fn a_dual_demosaics_log_names_its_soft_half() {
        let stats = DualStats {
            threshold: 0.12,
            source: ThresholdSource::Noise,
            flat_fraction: 0.725,
        };
        for (method, soft) in [
            (DemosaicMethod::AmazeVng4, "VNG4"),
            (DemosaicMethod::RcdVng4, "VNG4"),
            (DemosaicMethod::Markesteijn3Bilinear, "bilinear"),
            (DemosaicMethod::MimizanBilinear, "bilinear"),
        ] {
            assert_eq!(
                dual_line(&stats, Some(method)),
                format!(
                    "dual demosaic contrast threshold 12 at mid grey, from the noise model; \
                     72.5% of the frame from {soft}"
                ),
                "{method:?}"
            );
        }
    }

    use super::*;
    use greycard_core::develop::lens;
    use greycard_core::raw::Shot;

    /// A profile written by hand: one sample, with tangential terms,
    /// so a turned frame tells a turned correction from one that is
    /// not.
    const HAND_LCP: &str = r#"<x:xmpmeta xmlns:x="adobe:ns:meta/">
 <rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#"
   xmlns:stCamera="http://ns.adobe.com/photoshop/1.0/camera-profile"
   xmlns:photoshop="http://ns.adobe.com/photoshop/1.0/">
  <rdf:Description rdf:about="">
   <photoshop:CameraProfiles><rdf:Seq>
    <rdf:li><rdf:Description stCamera:LensPrettyName="Hand 35mm"
      stCamera:Make="Testmaker" stCamera:Model="Testmaker One"
      stCamera:ImageWidth="90" stCamera:ImageLength="60"
      stCamera:FocalLength="35" stCamera:ApertureValue="4">
     <stCamera:PerspectiveModel><rdf:Description stCamera:FocalLengthX="0.8"
       stCamera:RadialDistortParam1="-0.2"
       stCamera:TangentialDistortParam1="0.01"
       stCamera:TangentialDistortParam2="-0.02"/></stCamera:PerspectiveModel>
    </rdf:Description></rdf:li>
   </rdf:Seq></photoshop:CameraProfiles>
  </rdf:Description>
 </rdf:RDF>
</x:xmpmeta>"#;

    /// `--lens-pick` takes an Adobe profile by its file and anything
    /// else as the database's name, and implies `--lens`; the picked
    /// profile corrects a turned frame as the editor's engine does,
    /// through the one `picked_correction`, and one not to be had is
    /// an error, not a picture without it.
    #[test]
    fn a_picked_lens_corrects_as_the_engine_does() {
        use clap::Parser;
        #[derive(Parser)]
        struct Cli {
            #[command(flatten)]
            args: DevelopArgs,
        }
        let cli = Cli::try_parse_from(["greycard", "a.NEF", "--lens-pick", "x.LCP"]).unwrap();
        assert_eq!(
            picked_lens(cli.args.lens_pick.as_deref().unwrap()),
            greycard_edit::LensChoice::Lcp("x.LCP".into())
        );
        assert_eq!(
            picked_lens("Canon RF 50mm F1.8 STM"),
            greycard_edit::LensChoice::Database("Canon RF 50mm F1.8 STM".into())
        );

        let dir = std::env::temp_dir().join(format!("greycard-cli-lcp-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("hand.lcp");
        std::fs::write(&path, HAND_LCP).unwrap();
        let lens = greycard_edit::Lens {
            chosen: greycard_edit::LensChoice::Lcp(path.to_string_lossy().into_owned()),
            ..Default::default()
        };
        let shot = Shot {
            focal_length: Some(35.0),
            ..Default::default()
        };
        let id = ("Testmaker", "Testmaker One", &shot, true);
        // A portrait frame of a landscape sensor.
        let source = test_frame(60, 90);
        let mut got = source.clone();
        correct_lens(&mut got, id, Orientation::Rotate90, &lens, None).unwrap();
        let c = greycard_lens::picked_correction(
            None,
            id,
            greycard_lens::Pick::Adobe(&path),
            (60, 90),
            Orientation::Rotate90,
        )
        .unwrap();
        let unturned = greycard_lens::picked_correction(
            None,
            id,
            greycard_lens::Pick::Adobe(&path),
            (60, 90),
            Orientation::Normal,
        )
        .unwrap();
        assert_ne!(c, unturned, "the tangential terms turn with the frame");
        let mut want = source.clone();
        for c in lens.corrections(Some(c)) {
            want = lens::correct(&want, &c).0;
        }
        assert_eq!(got.data, want.data);
        assert!(max_diff(&got, &source) > 1e-3, "the profile moved nothing");

        let away = greycard_edit::Lens {
            chosen: greycard_edit::LensChoice::Lcp(
                dir.join("gone.lcp").to_string_lossy().into_owned(),
            ),
            ..Default::default()
        };
        let mut untouched = source.clone();
        assert!(correct_lens(&mut untouched, id, Orientation::Normal, &away, None).is_err());
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// A frame with hard edges for the sharpen to bite on and a ramp
    /// under them, so a resample has something to move and a sharpen
    /// something to do.
    fn test_frame(w: usize, h: usize) -> WorkingImage {
        let mut image = WorkingImage::new(w, h);
        for y in 0..h {
            for x in 0..w {
                let block = if (x / 7 + y / 5) % 2 == 0 { 0.70 } else { 0.25 };
                let ramp = 0.10 * (x as f32 / w as f32) + 0.05 * (y as f32 / h as f32);
                let px = &mut image.data[(y * w + x) * 3..][..3];
                px[0] = block + ramp;
                px[1] = block + 0.5 * ramp;
                px[2] = 0.9 * block + ramp;
            }
        }
        image
    }

    fn max_diff(a: &WorkingImage, b: &WorkingImage) -> f32 {
        a.data
            .iter()
            .zip(&b.data)
            .map(|(x, y)| (x - y).abs())
            .fold(0.0, f32::max)
    }

    /// The CLI's order after the develop is the editor's: the lens
    /// correction first, the capture sharpening on what it made. The
    /// two do not commute when the correction moves pixels, and
    /// sharpening first is the wrong one (notes §74).
    #[test]
    fn the_sharpen_comes_after_the_lens_correction() {
        const CLIP: f32 = 10.0;
        let source = test_frame(128, 128);
        // A distortion by hand, no profile: nothing is looked up, so
        // the test needs no database.
        let edit = greycard_edit::Lens {
            profile: false,
            manual: -0.12,
            auto_scale: false,
            scale: 1.0,
            ..Default::default()
        };
        let corrections = edit.corrections(None);
        assert_eq!(corrections.len(), 1);
        assert!(corrections[0].moves(), "the test wants pixels moved");
        let options = sharpen::SharpenOptions {
            radius: sharpen::Radius::Fixed(1.0),
            iterations: sharpen::DEFAULT_ITERATIONS,
            // Everything unclipped, so the blend does not depend on
            // what the flattest patch of a synthetic frame measures.
            contrast: sharpen::Threshold::Fixed(0.0),
            stop_early: true,
            part: None,
            level_scale: 1.0,
            pixels_per_site: 1.0,
        };

        let mut got = source.clone();
        let shot = Shot::default();
        let stats = correct_and_sharpen(
            &mut got,
            ("Greycard", "Test", &shot, true),
            Orientation::Normal,
            &edit,
            // No profile is asked for, so no database is wanted.
            None,
            None,
            None,
            None,
            Some(options),
            None,
            CLIP,
        )
        .unwrap()
        .expect("the sharpen ran");
        assert_eq!(stats.radius, 1.0);
        assert!(stats.blend_mean > 0.9, "blend {}", stats.blend_mean);

        // sharpen(lens(x)): what the editor's worker makes.
        let mut want = lens::correct(&source, &corrections[0]).0;
        sharpen::sharpen(&mut want, &options, None, CLIP);
        // lens(sharpen(x)): what `develop`'s finish used to leave.
        let mut wrong = source.clone();
        sharpen::sharpen(&mut wrong, &options, None, CLIP);
        let wrong = lens::correct(&wrong, &corrections[0]).0;

        assert!(
            max_diff(&got, &want) < 1e-6,
            "the CLI sharpens after the lens: {}",
            max_diff(&got, &want)
        );
        assert!(
            max_diff(&got, &wrong) > 1e-3,
            "the two orders must differ, else the test pins nothing: {}",
            max_diff(&got, &wrong)
        );
    }

    /// The dehaze goes after the lens correction and before the
    /// sharpen, the editor's order: `sharpen(dehaze(lens(x)))`.
    #[test]
    fn the_dehaze_comes_after_the_lens_and_before_the_sharpen() {
        const CLIP: f32 = 10.0;
        // A veil over the test frame, so the dehaze has haze to find.
        let mut source = test_frame(128, 128);
        for v in source.data.iter_mut() {
            *v = *v * 0.5 + 0.45;
        }
        let edit = greycard_edit::Lens {
            profile: false,
            manual: -0.12,
            auto_scale: false,
            scale: 1.0,
            ..Default::default()
        };
        let corrections = edit.corrections(None);
        let options = sharpen::SharpenOptions {
            radius: sharpen::Radius::Fixed(1.0),
            iterations: sharpen::DEFAULT_ITERATIONS,
            contrast: sharpen::Threshold::Fixed(0.0),
            stop_early: true,
            part: None,
            level_scale: 1.0,
            pixels_per_site: 1.0,
        };
        let dehazing = DehazeOptions::new(0.6);
        let mut got = source.clone();
        let shot = Shot::default();
        correct_and_sharpen(
            &mut got,
            ("Greycard", "Test", &shot, true),
            Orientation::Normal,
            &edit,
            None,
            None,
            Some(dehazing),
            None,
            Some(options),
            None,
            CLIP,
        )
        .unwrap()
        .expect("the sharpen ran");
        let mut want = lens::correct(&source, &corrections[0]).0;
        dehaze::dehaze(&mut want, &dehazing);
        sharpen::sharpen(&mut want, &options, None, CLIP);
        assert!(
            max_diff(&got, &want) < 1e-5,
            "the CLI dehazes after the lens and before the sharpen: {}",
            max_diff(&got, &want)
        );
        // And it did something: the veil is thinner than it was.
        let mut lens_only = lens::correct(&source, &corrections[0]).0;
        sharpen::sharpen(&mut lens_only, &options, None, CLIP);
        assert!(max_diff(&got, &lens_only) > 1e-2, "the dehaze did nothing");
    }

    /// And with no lens correction asked for, the sharpen still runs:
    /// moving it out of the engine's settings must not lose it.
    #[test]
    fn the_sharpen_runs_with_no_lens_correction() {
        const CLIP: f32 = 10.0;
        let source = test_frame(96, 96);
        let edit = greycard_edit::Lens {
            profile: false,
            ..Default::default()
        };
        assert!(edit.corrections(None).is_empty());
        let options = sharpen::SharpenOptions {
            radius: sharpen::Radius::Fixed(1.0),
            iterations: sharpen::DEFAULT_ITERATIONS,
            contrast: sharpen::Threshold::Fixed(0.0),
            stop_early: true,
            part: None,
            level_scale: 1.0,
            pixels_per_site: 1.0,
        };
        let mut got = source.clone();
        let shot = Shot::default();
        correct_and_sharpen(
            &mut got,
            ("Greycard", "Test", &shot, true),
            Orientation::Normal,
            &edit,
            None,
            None,
            None,
            None,
            Some(options),
            None,
            CLIP,
        )
        .unwrap()
        .expect("the sharpen ran");
        let mut want = source.clone();
        sharpen::sharpen(&mut want, &options, None, CLIP);
        assert_eq!(got.data, want.data);
        assert!(max_diff(&got, &source) > 1e-3, "the sharpen did nothing");
    }

    /// `--denoise` runs on a picture too, by the noise measured on it:
    /// the output is the reference's on the decoded picture.
    #[test]
    fn the_picture_path_denoises() {
        let dir = std::env::temp_dir().join(format!(
            "greycard-cli-picture-denoise-{}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let input = dir.join("in.png");
        let mut seed = 1u32;
        image::RgbImage::from_fn(160, 160, |x, _| {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            image::Rgb([(60 + x / 2 + (seed >> 24) % 24) as u8; 3])
        })
        .save(&input)
        .unwrap();
        let path = dir.join("out.tiff");
        let outputs = Outputs {
            dng: None,
            compression: Compression::Lossless,
            tiff: Some(path.as_path()),
            preview: None,
            dehaze_map: None,
            on_exists: OnExists::Overwrite,
        };
        let lens = greycard_edit::Lens {
            enabled: false,
            ..Default::default()
        };
        let options = DenoiseOptions::default();
        let after = sharpen_alone(None);
        run_develop_picture(&input, &outputs, &lens, None, Some(options), after, 0.0)
            .expect("develop the picture");
        let p = greycard_core::picture::decode_picture_path(&input).expect("decode the picture");
        let mut want = p.image.clone();
        denoise_rendered(&mut want.data, 160, 160, &options).unwrap();
        assert!(max_diff(&want, &p.image) > 1e-3, "the denoise did nothing");
        let want: Vec<u16> = want
            .data
            .iter()
            .map(|v| (v.clamp(0.0, 1.0) * 65535.0).round() as u16)
            .collect();
        let got = image::open(&path).unwrap().into_rgb16();
        assert_eq!(got.as_raw(), &want);
        greycard_core::testing::remove_dir_retry(&dir);
    }

    fn sharpen_alone(sharpen: Option<sharpen::SharpenOptions>) -> After {
        After {
            dehaze: None,
            sharpen,
        }
    }

    /// `run_develop_picture` used to take no develop settings at all,
    /// so `--sharpen` on a JPEG, PNG or TIFF did nothing (notes §88).
    /// This pins the fix on the picture path itself, the way the two
    /// tests above pin it on the raw path: the lens correction first,
    /// the capture sharpening on what it made, at the picture's own
    /// clip level and no measured radius, since a picture has no
    /// mosaic to measure one from.
    #[test]
    fn the_picture_path_sharpens_after_the_lens_correction() {
        let dir = std::env::temp_dir().join(format!(
            "greycard-cli-picture-sharpen-{}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let input = dir.join("in.png");

        // A checkerboard for the sharpen to bite on and for a
        // resample to have something to move.
        let (w, h) = (96u32, 96u32);
        let mut picture = image::RgbImage::new(w, h);
        for y in 0..h {
            for x in 0..w {
                let block = if (x / 7 + y / 5) % 2 == 0 {
                    200u8
                } else {
                    60u8
                };
                picture.put_pixel(x, y, image::Rgb([block, block, block]));
            }
        }
        picture.save(&input).expect("writing the test picture");

        let lens = greycard_edit::Lens {
            profile: false,
            manual: -0.12,
            auto_scale: false,
            scale: 1.0,
            ..Default::default()
        };
        assert!(
            !lens.wants_profile(),
            "the test must not need the lens database"
        );
        let corrections = lens.corrections(None);
        assert_eq!(corrections.len(), 1);
        assert!(corrections[0].moves(), "the test wants pixels moved");
        let options = sharpen::SharpenOptions {
            radius: sharpen::Radius::Fixed(1.0),
            iterations: sharpen::DEFAULT_ITERATIONS,
            contrast: sharpen::Threshold::Fixed(0.0),
            stop_early: true,
            part: None,
            level_scale: 1.0,
            pixels_per_site: 1.0,
        };

        let sharpened = dir.join("sharpened.tiff");
        let outputs = Outputs {
            dng: None,
            compression: Compression::Lossless,
            tiff: Some(sharpened.as_path()),
            preview: None,
            dehaze_map: None,
            on_exists: OnExists::Overwrite,
        };
        run_develop_picture(
            &input,
            &outputs,
            &lens,
            None,
            None,
            sharpen_alone(Some(options)),
            0.0,
        )
        .expect("develop the picture");

        // What the picture path should have made: decode, correct the
        // lens, then sharpen at the picture's own clip level with no
        // measured radius. Same decode the CLI itself runs, so the
        // color transform is not reimplemented here.
        let p = greycard_core::picture::decode_picture_path(&input).expect("decode the picture");
        let mut want = lens::correct(&p.image, &corrections[0]).0;
        sharpen::sharpen(&mut want, &options, None, p.clip_level());
        let want_u16: Vec<u16> = want
            .data
            .iter()
            .map(|v| (v.clamp(0.0, 1.0) * 65535.0).round() as u16)
            .collect();
        let got = image::open(&sharpened)
            .expect("reading the sharpened tiff")
            .into_rgb16();
        assert_eq!(
            got.as_raw(),
            &want_u16,
            "sharpen(lens(x)) on the picture path"
        );

        // lens(sharpen(x)): the order the picture path must not use,
        // the same guard the raw-path test above pins itself with, so
        // this test proves the order rather than only the equality.
        let mut wrong = p.image.clone();
        sharpen::sharpen(&mut wrong, &options, None, p.clip_level());
        let wrong = lens::correct(&wrong, &corrections[0]).0;
        assert!(
            max_diff(&want, &wrong) > 1e-3,
            "the two orders must differ, else the test pins nothing: {}",
            max_diff(&want, &wrong)
        );

        // With --sharpen off, the picture path must still correct the
        // lens and must differ from the sharpened output, else the
        // test above pins nothing.
        let unsharpened = dir.join("unsharpened.tiff");
        let outputs = Outputs {
            dng: None,
            compression: Compression::Lossless,
            tiff: Some(unsharpened.as_path()),
            preview: None,
            dehaze_map: None,
            on_exists: OnExists::Overwrite,
        };
        run_develop_picture(
            &input,
            &outputs,
            &lens,
            None,
            None,
            sharpen_alone(None),
            0.0,
        )
        .expect("develop the picture");
        let got_unsharpened = image::open(&unsharpened)
            .expect("reading the unsharpened tiff")
            .into_rgb16();
        assert_ne!(
            got.as_raw(),
            got_unsharpened.as_raw(),
            "--sharpen must change a picture's output"
        );
        let want_lens_only = lens::correct(&p.image, &corrections[0]).0;
        let want_lens_only_u16: Vec<u16> = want_lens_only
            .data
            .iter()
            .map(|v| (v.clamp(0.0, 1.0) * 65535.0).round() as u16)
            .collect();
        assert_eq!(
            got_unsharpened.as_raw(),
            &want_lens_only_u16,
            "with no --sharpen the picture path still corrects the lens"
        );

        greycard_core::testing::remove_dir_retry(&dir);
    }

    #[test]
    fn a_mistyped_denoiser_tier_names_the_tiers() {
        let complaint = denoiser_for("turbo").unwrap_err().to_string();
        assert!(complaint.contains("fast, balanced, best"), "{complaint}");
        assert!(complaint.contains("turbo"), "{complaint}");
        // The way out of a missing tier is the CLI's own, not a panel.
        let store = greycard_ai::Store::at(std::env::temp_dir().join("greycard-no-models"));
        let missing = missing_tier_complaint(&store, &greycard_ai::DENOISE_FAST);
        assert!(
            missing.contains("greycard models --fetch fast"),
            "{missing}"
        );
        assert!(!missing.contains("panel"), "{missing}");
        // An X-Trans tier is fetched by the tier's name too, which
        // brings both its networks.
        let x = &greycard_ai::DENOISE_XTRANS_FAST;
        let missing = missing_tier_complaint(&store, x);
        assert!(
            missing.contains("greycard models --fetch fast"),
            "{missing}"
        );
        assert!(missing.contains(x.name), "{missing}");
        // A file that is there is taken as a model of its own.
        let file = std::env::temp_dir().join(format!("greycard-cli-{}.onnx", std::process::id()));
        std::fs::write(&file, b"stands in for a model").unwrap();
        let (path, model) = denoiser_for(file.to_str().unwrap()).unwrap();
        assert_eq!(path, file);
        assert!(model.is_none());
        std::fs::remove_file(&file).unwrap();
    }

    /// `--ai-denoise <path>` is refused on a card the record says lost
    /// the learned denoiser, with the same error as a tier; with nothing
    /// on record, neither is refused (each fails at its own load here:
    /// the store holds no files, and the path names none).
    #[test]
    fn a_model_named_by_path_is_refused_as_a_tier_is_on_a_lost_card() {
        use greycard_ai::{DENOISE_FAST, runtime};
        runtime::off_card_for_tests();
        let (adapter, build) = ("Test GPU|Vulkan|1.2.3", "b");
        runtime::set_test_here(Some((adapter, build)));
        let root = std::env::temp_dir().join(format!(
            "greycard-cli-off-card-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        greycard_core::testing::remove_dir_retry(&root);
        let store = greycard_ai::Store::at(&root);
        let file = root.join("named.onnx");
        let providers = [greycard_ai::Provider::Cpu];
        let off_card = |e: &anyhow::Error| {
            e.chain().any(|c| {
                matches!(
                    c.downcast_ref::<runtime::Error>(),
                    Some(runtime::Error::OffCard)
                )
            })
        };
        let tier = || {
            load_learned(
                (&file, Some(&DENOISE_FAST)),
                Some(&store),
                &providers,
                ON_CARD,
            )
        };
        let path = || load_learned((&file, None), Some(&store), &providers, ON_CARD);
        let (t, p) = (tier().err().unwrap(), path().err().unwrap());
        assert!(!off_card(&t), "nothing on record: {t:#}");
        assert!(!off_card(&p), "nothing on record: {p:#}");
        // A tier on record for this card, as a loss writes it.
        runtime::Held::new().put_off(&[runtime::OnCard::new(
            &root,
            DENOISE_FAST.id,
            DENOISE_FAST.files[0].sha256,
            adapter,
            build,
        )]);
        let (t, p) = (tier().err().unwrap(), path().err().unwrap());
        assert!(off_card(&t), "{t:#}");
        assert!(off_card(&p), "{p:#}");
        assert_eq!(format!("{t:#}"), format!("{p:#}"), "the same error");
        runtime::forget_off_card(&root, &[]);
        runtime::set_test_here(None);
        greycard_core::testing::remove_dir_retry(&root);
    }

    /// The network runs at its own tile where the card has the room, or
    /// does not say, or is not what runs it; where it is short, at the
    /// largest smaller tile with the room, by each network's own need;
    /// and not at all where it is short of every one.
    #[test]
    fn a_card_short_of_the_denoiser_runs_a_smaller_tile() {
        use greycard_ai::{DENOISE_BEST, DENOISE_XTRANS_BEST, Provider};
        use greycard_engine::ai::{denoise_needs_of, set_free_by_test};
        let held = Tiling {
            tile: 1024,
            ..Tiling::default()
        };
        let tile = |model, provider, free: Option<u64>| {
            set_free_by_test(Some(vec![free]));
            let mut card = Ai::for_test(greycard_ai::Store::at("no-store"), vec![provider]);
            let on = tiling_in_room(&mut card, model, provider, held);
            set_free_by_test(None);
            assert!(on.is_none_or(|t| t.margin == held.margin));
            on.map(|t| t.tile)
        };
        for model in [&DENOISE_BEST, &DENOISE_XTRANS_BEST] {
            let at = |free| tile(model, Provider::WebGpu, Some(free));
            for (own, under) in [
                (1024, Some(512)),
                (512, Some(384)),
                (384, Some(256)),
                (256, None),
            ] {
                let need = denoise_needs_of(model, own);
                assert_eq!(at(need), Some(own), "to the byte");
                assert_eq!(at(need - 1), under, "short of {own} by a byte");
            }
            assert_eq!(tile(model, Provider::WebGpu, None), Some(1024), "not known");
            assert_eq!(tile(model, Provider::Cpu, Some(0)), Some(1024), "the CPU");
        }
    }

    /// A stand-in for the network, on `provider` at `tile`, that writes
    /// down the tile of each run.
    struct StandIn<'a> {
        provider: greycard_ai::Provider,
        tile: usize,
        ran: &'a std::cell::RefCell<Vec<usize>>,
    }

    impl Network for StandIn<'_> {
        fn provider(&self) -> greycard_ai::Provider {
            self.provider
        }

        fn tiling(&self) -> Tiling {
            Tiling {
                tile: self.tile,
                ..Tiling::default()
            }
        }

        fn runs(&self) -> greycard_ai::denoise::Runs {
            greycard_ai::denoise::Runs::new(false)
        }

        fn answer(
            &mut self,
            prepared: &greycard_core::develop::Prepared,
            tiling: Tiling,
        ) -> Result<Vec<f32>> {
            self.ran.borrow_mut().push(tiling.tile);
            bilinear(prepared)
        }
    }

    /// What the learned path took ([`learned_with_dng`]).
    #[derive(Debug, PartialEq)]
    struct Took {
        /// Where the network was loaded, each time.
        loads: Vec<LoadOn>,
        /// The tile of each run.
        ran: Vec<usize>,
        /// How many times the card was said short.
        said: usize,
    }

    /// The learned path of `frame` with `--dng`, on `provider`, the card's
    /// free memory read as `free` in turn, its answers kept in `cache`:
    /// a card of the size to run at 1024.
    fn learned_with_dng(
        frame: &RawFrame,
        provider: greycard_ai::Provider,
        free: &[Option<u64>],
        cache: &greycard_ai::DenoiseCache,
    ) -> Took {
        learned_at(1024, frame, provider, free, cache)
    }

    /// [`learned_with_dng`] on a card whose network runs at `tile`; the
    /// CPU's own is 1024.
    fn learned_at(
        tile: usize,
        frame: &RawFrame,
        provider: greycard_ai::Provider,
        free: &[Option<u64>],
        cache: &greycard_ai::DenoiseCache,
    ) -> Took {
        use greycard_engine::ai::set_free_by_test;
        // A machine with no NPU, no runtime asked for it.
        greycard_ai::denoise::load_by_test(false);
        let (loads, ran) = (
            std::cell::RefCell::new(vec![]),
            std::cell::RefCell::default(),
        );
        let load = |on| {
            loads.borrow_mut().push(on);
            let (provider, tile) = match on {
                LoadOn::Card(_) => (provider, tile),
                LoadOn::Cpu => (greycard_ai::Provider::Cpu, 1024),
            };
            Ok(StandIn {
                provider,
                tile,
                ran: &ran,
            })
        };
        let said = std::cell::Cell::new(0);
        let model = &greycard_ai::DENOISE_BEST;
        let mut learned = Learned {
            model: Some(model),
            asks: model,
            cache: Some(cache),
            card: Ai::for_test(greycard_ai::Store::at("no-store"), vec![provider]),
            held: None,
            load: &load,
            tile_on_card: &|| tile,
            stands_in: None,
            short: Some(&|| said.set(said.get() + 1)),
            settled: &|| None,
        };
        let settings = DevelopSettings {
            chromatic_aberration: None,
            ..DevelopSettings::default()
        };
        set_free_by_test(Some(free.to_vec()));
        develop_learned_with_answer(frame, &settings, true, &mut |p: &_| {
            learned.answer(frame, p)
        })
        .unwrap();
        set_free_by_test(None);
        drop(learned);
        Took {
            loads: loads.into_inner(),
            ran: ran.into_inner(),
            said: said.get(),
        }
    }

    const ON_CARD: LoadOn = LoadOn::Card(CardLoad::AsGiven);

    /// A frame whose highlights clip runs the network twice with `--dng`.
    /// On a card that says what it has free the session goes after each
    /// run, so the next ask does not count what it took; on one that does
    /// not say, and off the card, the one session makes both.
    #[test]
    fn the_session_goes_after_a_run_only_where_the_card_is_asked() {
        use greycard_ai::Provider;
        let dir = greycard_engine::testing::scratch_dir("cli-learned-session");
        let blown = blown_frame();
        let took = |what: &str, provider, free| {
            let cache = greycard_ai::DenoiseCache::at(dir.join(what));
            learned_with_dng(&blown, provider, &[free], &cache)
        };
        let twice = |loads: &[LoadOn]| Took {
            loads: loads.to_vec(),
            ran: vec![1024, 1024],
            said: 0,
        };
        let on = |free| took(&format!("{free:?}"), Provider::WebGpu, free);
        assert_eq!(on(Some(16 << 30)), twice(&[ON_CARD, ON_CARD]), "asked");
        assert_eq!(on(None), twice(&[ON_CARD]), "not known");
        let cpu = took("cpu", Provider::Cpu, Some(16 << 30));
        assert_eq!(cpu, twice(&[ON_CARD]));
    }

    /// An answer made at a smaller tile, the card being short, is read
    /// back by a run that would choose the larger one: no network runs.
    #[test]
    fn an_answer_made_at_a_smaller_tile_is_read_back() {
        use greycard_ai::Provider;
        let dir = greycard_engine::testing::scratch_dir("cli-learned-smaller");
        let cache = greycard_ai::DenoiseCache::at(dir.join("denoise"));
        let frame = flat_frame();
        let short = greycard_engine::ai::denoise_needs_of(&greycard_ai::DENOISE_BEST, 512) - 1;
        let run = |free| learned_with_dng(&frame, Provider::WebGpu, &[Some(free)], &cache);
        let first = run(short);
        assert_eq!((first.loads, first.ran), (vec![ON_CARD], vec![384]));
        let again = run(16 << 30);
        assert_eq!(again.loads, [ON_CARD], "loaded for its key alone");
        assert!(again.ran.is_empty());
    }

    /// Short of every tile, the network is loaded on the CPU and makes
    /// the rest of the frame's answers there, said once: short of the
    /// load, of the first run, or of the DNG's run after it. The CPU's
    /// answer is read back on a card with the room.
    #[test]
    fn a_card_short_at_every_tile_runs_on_the_cpu_and_says_so_once() {
        use greycard_ai::{DENOISE_BEST, Provider};
        let dir = greycard_engine::testing::scratch_dir("cli-learned-cpu");
        let blown = blown_frame();
        let least = greycard_engine::ai::denoise_needs_of(&DENOISE_BEST, 256);
        let took = |what: &str, free: &[u64]| {
            let cache = greycard_ai::DenoiseCache::at(dir.join(what));
            let free: Vec<_> = free.iter().copied().map(Some).collect();
            learned_with_dng(&blown, Provider::WebGpu, &free, &cache)
        };
        let made = |loads: &[LoadOn]| Took {
            loads: loads.to_vec(),
            ran: vec![1024, 1024],
            said: 1,
        };
        assert_eq!(took("load", &[0]), made(&[LoadOn::Cpu]));
        let run = made(&[ON_CARD, LoadOn::Cpu]);
        assert_eq!(took("run", &[least - 1]), run);
        // The load's read, the run's, and the one that keeps or drops the
        // session have the room; the next load has not.
        let room = 16 << 30;
        assert_eq!(took("dng", &[room, room, room, 0]), run);
        let after = took("load", &[room]);
        assert!(after.ran.is_empty() && after.said == 0, "read back");
    }

    /// The CPU runs at the card's tile where that is not its own, so the
    /// next run finds its answers, short again or not: short of every
    /// tile, or of the load. That run says nothing, though it may load
    /// the CPU's network for its key, as nothing is denoised.
    #[test]
    fn the_cpus_answer_is_found_by_the_next_run_on_a_small_card() {
        use greycard_ai::{DENOISE_BEST, Provider};
        let dir = greycard_engine::testing::scratch_dir("cli-learned-small-card");
        let blown = blown_frame();
        let least = greycard_engine::ai::denoise_needs_of(&DENOISE_BEST, 256);
        let took = |what: &str, free: u64| {
            let cache = greycard_ai::DenoiseCache::at(dir.join(what));
            learned_at(512, &blown, Provider::WebGpu, &[Some(free)], &cache)
        };
        let made = |loads: &[LoadOn], ran: &[usize], said| Took {
            loads: loads.to_vec(),
            ran: ran.to_vec(),
            said,
        };
        let short = [ON_CARD, LoadOn::Cpu];
        assert_eq!(took("run", least - 1), made(&short, &[512, 512], 1));
        assert_eq!(took("run", least - 1), made(&[ON_CARD], &[], 0));
        assert_eq!(took("load", 0), made(&[LoadOn::Cpu], &[512, 512], 1));
        assert_eq!(took("load", 0), made(&[LoadOn::Cpu], &[], 0));
        assert_eq!(took("load", 16 << 30), made(&[ON_CARD], &[], 0));
    }

    /// A `size` x `size` RGGB frame: black 100, white 1100, each
    /// photosite the raw level `level` gives its color, the camera
    /// Rec.2020 itself so the matrix is the identity's near neighbor,
    /// as-shot gains (2, 1, 4).
    fn raw_frame(size: usize, level: impl Fn(usize, usize, usize) -> u16) -> RawFrame {
        use greycard_core::color::WORKING_SPACE;
        use greycard_core::raw::{Calibration, CfaPattern, LevelPattern, Levels, Samples};
        let pattern = CfaPattern::rggb();
        let mut samples = Vec::new();
        for y in 0..size {
            for x in 0..size {
                let c = pattern.color_at(y, x).rgb_index().unwrap();
                samples.push(level(y, x, c));
            }
        }
        let matrix = {
            let m = WORKING_SPACE.from_xyz_matrix().expect("Rec.2020 from XYZ");
            let mut flat = Vec::with_capacity(9);
            for row in m.rows {
                for v in row {
                    flat.push(v as f32);
                }
            }
            flat
        };
        RawFrame {
            make: "Test".into(),
            model: "Cam".into(),
            other_names: Vec::new(),
            width: size,
            height: size,
            channels: 1,
            layout: SensorLayout::Cfa(pattern),
            samples: Samples::U16(samples),
            levels: Levels {
                black: LevelPattern::uniform(100.0, 1),
                white: LevelPattern::uniform(1100.0, 1),
                black_deltas: None,
                saturation: None,
            },
            as_shot_coefficients: Some([2.0, 1.0, 4.0]),
            calibrations: vec![Calibration {
                illuminant: 21,
                color_matrix: matrix,
                forward_matrix: None,
            }],
            crop: None,
            orientation: Orientation::Normal,
            shot: Default::default(),
            dng: Default::default(),
        }
    }

    /// A 16x16 frame with every photosite mid-range, each channel under
    /// one after its gain.
    fn flat_frame() -> RawFrame {
        raw_frame(16, |_, _, c| [550, 700, 300][c])
    }

    /// A frame with a blown patch, a sky's, in the middle.
    fn blown_frame() -> RawFrame {
        raw_frame(48, |y, x, c| {
            if (16..32).contains(&y) && (16..32).contains(&x) {
                1100
            } else {
                [550, 700, 300][c]
            }
        })
    }

    /// The network's stand-in: a bilinear demosaic of what it is given,
    /// so its answer follows its input as the network's does.
    fn bilinear(prepared: &greycard_core::develop::Prepared) -> Result<Vec<f32>> {
        Ok(greycard_core::develop::demosaic_bilinear(
            &prepared.samples,
            prepared.width,
            prepared.height,
            prepared.pattern.as_ref().unwrap(),
        ))
    }

    /// The learned path with `--dng` and the bilinear stand-in: the
    /// display develop, the DNG's picture, and how many runs it took.
    fn develop_with_dng(
        frame: &RawFrame,
        settings: &DevelopSettings,
    ) -> (greycard_core::develop::Developed, CameraImage, usize) {
        let mut runs = 0;
        let mut answer = |prepared: &greycard_core::develop::Prepared| {
            runs += 1;
            bilinear(prepared)
        };
        let (developed, camera) =
            develop_learned_with_answer(frame, settings, true, &mut answer).unwrap();
        (developed, camera.unwrap(), runs)
    }

    /// The display develop as `--preview` makes it without a DNG.
    fn develop_alone(frame: &RawFrame, settings: &DevelopSettings) -> WorkingImage {
        let mut answer = |prepared: &greycard_core::develop::Prepared| bilinear(prepared);
        let (developed, camera) =
            develop_learned_with_answer(frame, settings, false, &mut answer).unwrap();
        assert!(camera.is_none());
        developed.image
    }

    /// The DNG's embedded preview is rendered from the display develop,
    /// which must be `--preview`'s to the bit. A frame whose display
    /// mosaic is the DNG's runs the network once; one whose highlights
    /// clip, rebuilt or cut, takes a second run, so the reconstruction's
    /// mosaic is denoised and not the DNG's unreconstructed one.
    #[test]
    fn the_dng_runs_the_network_again_only_when_highlights_clip() {
        let no_ca = DevelopSettings {
            chromatic_aberration: None,
            ..DevelopSettings::default()
        };
        let clip = DevelopSettings {
            highlights: HighlightMode::Clip,
            ..no_ca.clone()
        };
        // Nothing near the white: one run, whatever the highlight mode.
        let flat = flat_frame();
        for settings in [&no_ca, &clip] {
            let (developed, _, runs) = develop_with_dng(&flat, settings);
            assert_eq!(runs, 1, "{:?}: nothing clips", settings.highlights);
            assert_eq!(developed.image.data, develop_alone(&flat, settings).data);
        }
        // A blown patch, a sky's: rebuilt by the reconstruction to the
        // white, cut at one under Clip. Either way the display mosaic is
        // not the DNG's.
        let blown = blown_frame();
        for settings in [&no_ca, &clip] {
            let (developed, _, runs) = develop_with_dng(&blown, settings);
            assert_eq!(runs, 2, "{:?}: the red clips", settings.highlights);
            assert_eq!(
                developed.image.data,
                develop_alone(&blown, settings).data,
                "{:?}: the preview is --preview's",
                settings.highlights
            );
        }
        // Without a DNG, the display develop's run alone.
        let mut runs = 0;
        let mut answer = |prepared: &greycard_core::develop::Prepared| {
            runs += 1;
            bilinear(prepared)
        };
        develop_learned_with_answer(&blown, &no_ca, false, &mut answer).unwrap();
        assert_eq!(runs, 1);
    }

    /// A grey texture of edges, mosaicked with lateral CA: red
    /// magnified about the center by 0.5%, blue shrunk by 0.4%, each
    /// photosite's level its color's balanced value over its gain, none
    /// near the white.
    fn aberrated_frame(size: usize) -> RawFrame {
        let texture = |x: f32, y: f32| {
            let v = (x * 0.11).sin() * (y * 0.07).cos()
                + (x * 0.031 + y * 0.052).sin()
                + ((x * 0.9 + y * 0.37) * 0.23).sin() * 0.5
                + ((x - y) * 0.017).cos() * 0.7;
            0.5 + 0.3 * v / 3.2
        };
        let center = (size - 1) as f32 / 2.0;
        raw_frame(size, |y, x, c| {
            let scale = [1.005, 1.0, 0.996][c];
            let at = |v: usize| center + (v as f32 - center) / scale;
            let balanced = texture(at(x), at(y));
            let gain = [2.0, 1.0, 4.0][c];
            (100.0 + balanced / gain * 1000.0).round() as u16
        })
    }

    /// The CA correction moves the display mosaic off the DNG's, which
    /// it leaves out: a run of its own, so the preview is still
    /// `--preview`'s. A frame too small for the correction to measure is
    /// left as it was, and runs once.
    #[test]
    fn the_dng_runs_the_network_again_when_the_ca_correction_moves_the_mosaic() {
        let settings = DevelopSettings {
            highlights: HighlightMode::Clip,
            ..DevelopSettings::default()
        };
        assert!(settings.chromatic_aberration.is_some());
        let frame = aberrated_frame(400);
        let (developed, _, runs) = develop_with_dng(&frame, &settings);
        assert!(
            developed.chromatic_aberration.is_some_and(|s| s.corrected),
            "{:?}",
            developed.chromatic_aberration
        );
        assert_eq!(runs, 2, "the CA moved the mosaic");
        assert_eq!(developed.image.data, develop_alone(&frame, &settings).data);
        let flat = flat_frame();
        let (developed, _, runs) = develop_with_dng(&flat, &settings);
        assert_eq!(runs, 1, "nothing for the CA to move");
        assert_eq!(developed.image.data, develop_alone(&flat, &settings).data);
    }

    /// The DNG carries the camera's levels, unclipped: a red photosite
    /// at three quarters of its range is 1.5 under its gain of two, and
    /// comes out of the DNG at 0.75, not at the 0.5 a cut at one would
    /// leave; a saturated one at 1.0, not cut to the green's 0.5. The
    /// stand-in network passes its input through, so a prepare that
    /// clipped shows here.
    #[test]
    fn the_dngs_samples_are_unclipped() {
        let levels = [[850u16, 400, 300], [1100, 400, 300]];
        for highlights in [HighlightMode::Clip, HighlightMode::default()] {
            for raw in levels {
                let frame = raw_frame(16, |_, _, c| raw[c]);
                let settings = DevelopSettings {
                    highlights,
                    chromatic_aberration: None,
                    ..DevelopSettings::default()
                };
                let (_, camera, _) = develop_with_dng(&frame, &settings);
                let want = raw.map(|r| (r as f32 - 100.0) / 1000.0);
                for (i, px) in camera.data.chunks(3).enumerate() {
                    for c in 0..3 {
                        assert!(
                            (px[c] - want[c]).abs() < 1e-5,
                            "{highlights:?}, raw {raw:?}: pixel {i} channel {c} is {} for {}",
                            px[c],
                            want[c]
                        );
                    }
                }
            }
        }
    }

    /// A sample the network pushes over the clip comes out of the DNG at
    /// 1.0 in its own channel: the file's warps in, the white balance's
    /// gains back out, then the clamp, as [`demosaic`] ends.
    #[test]
    fn an_answer_over_the_clip_is_one_in_the_dng() {
        let frame = flat_frame();
        let settings = DevelopSettings::default();
        let mut answer = |prepared: &greycard_core::develop::Prepared| {
            let mut rgb = bilinear(prepared)?;
            rgb[..3].copy_from_slice(&[8.0, 8.0, 8.0]);
            Ok(rgb)
        };
        let (_, camera) =
            develop_learned_with_answer(&frame, &settings, true, &mut answer).unwrap();
        assert_eq!(&camera.unwrap().data[..3], &[1.0, 1.0, 1.0]);
    }

    /// The learned path runs the file's gain maps on the network's
    /// answer, as core's develop does on its demosaic: the profile's
    /// vignetting stands down for such a file, so leaving them out
    /// corrects the shading nowhere. A map of one and a half over the
    /// whole frame lifts every sample by it, with a DNG or without.
    #[test]
    fn the_learned_path_runs_the_files_gain_maps() {
        use greycard_core::opcodes::{GainMap, PostOp};
        let plain = flat_frame();
        let mut shaded = plain.clone();
        shaded.dng.post = vec![PostOp::GainMap(GainMap {
            top: 0,
            left: 0,
            bottom: 16,
            right: 16,
            plane: 0,
            planes: 3,
            row_pitch: 1,
            col_pitch: 1,
            points_v: 1,
            points_h: 1,
            spacing_v: 1.0,
            spacing_h: 1.0,
            origin_v: 0.0,
            origin_h: 0.0,
            map_planes: 1,
            gains: vec![1.5],
        })];
        let settings = DevelopSettings {
            chromatic_aberration: None,
            ..DevelopSettings::default()
        };
        let lifted = |got: &[f32], want: &[f32], how: &str| {
            assert_eq!(got.len(), want.len());
            for (i, (g, w)) in got.iter().zip(want).enumerate() {
                assert!(
                    (g - 1.5 * w).abs() <= 1e-4 * w.abs().max(1.0),
                    "{how}: sample {i} is {g}, want {}",
                    1.5 * w
                );
            }
        };
        let base = develop_alone(&plain, &settings);
        assert!(base.data.iter().any(|v| *v > 0.01), "a picture to lift");
        lifted(&develop_alone(&shaded, &settings).data, &base.data, "alone");
        let (with_dng, _, _) = develop_with_dng(&shaded, &settings);
        lifted(&with_dng.image.data, &base.data, "with a DNG");
    }
}
