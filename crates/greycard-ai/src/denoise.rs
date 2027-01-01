//! The learned denoiser: greycard's own network, which replaces the
//! demosaic and the profiled denoiser together. Design and training in
//! the notes, §37; the training code is `tools/denoise`.
//!
//! Two contracts, one for each mosaic, told apart by the input's name
//! ([`Takes`]). A Bayer network's input `packed` is `[1, 4, h, w]`
//! float32, the mosaic in the variance-stabilized space of the frame's
//! noise model (`greycard_core::develop::denoise::Vst`), packed as the
//! four Bayer positions R, G1, G2, B at half resolution; its output
//! `rgb` is `[1, 3, 2h, 2w]` float32, RGB in the same stabilized space,
//! per channel, at the mosaic's resolution. Height and width are free.
//!
//! An X-Trans network's input `mosaic` is `[1, 1, h, w]` float32, the
//! mosaic at full resolution, each sample stabilized by its own color's
//! model, sample (0, 0) at the canonical phase (the layout of
//! `CfaPattern::xtrans()` from its top left); `h` and `w` are multiples
//! of [`XTRANS_STEP`]. Its output `rgb` is `[1, 3, h, w]` as above. The
//! network packs the plane itself (unshuffled by 2, the color masks
//! beside it), so the 6x6 period is the graph's business, not ours.
//!
//! A frame is run in tiles with a margin, mirrored at the edges in a way
//! that keeps the pattern's phase, and presented to the network at its
//! canonical phase by starting the tiles there: a 2x2 pattern where it
//! reads RGGB (a reflection about a sample, not about an edge), X-Trans
//! where it reads `CfaPattern::xtrans()` (a reflection about a sample
//! whose canonical coordinate is 1 mod 3, the pattern's axes).

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use greycard_core::develop::denoise::Vst;
use greycard_core::develop::noise::NoiseModel;
use greycard_core::raw::CfaPattern;
use ort::session::builder::GraphOptimizationLevel;
use ort::value::Tensor;
use rayon::prelude::*;

use crate::registry::Model;
use crate::runtime::{self, Error, Loaded, Provider, Result};
use crate::store::Store;

/// Mosaic samples on a tile's side, before the margin. The network's
/// working memory is the tile's area times its width: at 1536 (864 x
/// 864 packed) the 64-wide model took 6.4 GB of VRAM and the 96-wide
/// one more than an 8 GB card has beside a browser, and the WebGPU
/// provider answers an allocation it cannot make with garbage on one
/// device and a crash on another, never an error. At 1024 the three
/// shipped models take 2 to 5 GB; the price is 11 percent more margin
/// to compute.
pub const DEFAULT_TILE: usize = 1024;

/// The tile a WebGPU adapter with less memory is given: with the
/// margin, 704 samples a side against the default's 1216, about a
/// third of its working memory, at the price of more margin to
/// compute.
pub const SMALL_TILE: usize = 512;

/// The tile the NPU's session is compiled for, its graph taking one
/// shape only: the one every tier compiles at, and soonest. On the NPU
/// of the Core Ultra X7 358H it was measured on, a 6-megapixel frame of
/// the fast tier took 15 to 20 percent less time at 1024, for a first
/// compile two and a half times as long, and the best tier was quickest
/// at 512 and would not compile at 1024.
pub const NPU_TILE: usize = SMALL_TILE;

/// The bytes a discrete card needs for [`DEFAULT_TILE`]: 6 GiB, less
/// the little a 6 GB card reports under its sticker. The best tier
/// peaks at 4.2 GB at 1024 and a card has other tenants.
const CARD_FROM: u64 = 11 << 29;

/// The bytes a machine on unified memory needs for [`DEFAULT_TILE`]:
/// 16 GB, which a system can report a GiB under, as the remove's
/// bounds allow for; under that the tile's working memory takes the
/// machine into swap.
const UNIFIED_FROM: u64 = 15 << 30;

/// What one tile of a tier's network costs the GPU, for the tile an
/// integrated GPU is given ([`Tier::integrated_tile`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tier {
    Fast,
    Balanced,
    Best,
}

impl Tier {
    /// The tier `model` is, Bayer or X-Trans; a model that is no tier
    /// (a file named by path) is taken for the costliest.
    pub fn of(model: &Model) -> Self {
        match crate::registry::tier_of(model) {
            Some("fast") => Tier::Fast,
            Some("balanced") => Tier::Balanced,
            _ => Tier::Best,
        }
    }

    fn name(self) -> &'static str {
        match self {
            Tier::Fast => "fast",
            Tier::Balanced => "balanced",
            Tier::Best => "best",
        }
    }

    /// The largest tile an integrated GPU runs this tier at. Its
    /// driver resets the device when one piece of work runs past its
    /// watchdog (two seconds on Windows), and ONNX Runtime sends a
    /// tile's network in pieces that grow with the tile's area: on an
    /// AMD Radeon 860M the fast tier ran at 1024 and the balanced one,
    /// about twice the work a tile, lost the device. A tile's work goes
    /// as its side with the margin squared times the tier's cost (fast
    /// 1, balanced 2, best 3, the registry's seconds a frame), so 512
    /// for fast and balanced and 384 for best keep each tier at a third
    /// to two thirds of fast's tile at 1024 there, the one known to
    /// pass on the weakest card seen. Best at 512 would be all of it.
    pub fn integrated_tile(self) -> usize {
        match self {
            Tier::Fast | Tier::Balanced => SMALL_TILE,
            Tier::Best => 384,
        }
    }
}

/// A tile's answer is checked against its input: in the stabilized
/// space the noise is unit variance, so a denoised sample sits within a
/// unit or so of the noisy one (measured: 0.2 to 0.7 on average over a
/// tile, at every noise level), and an answer this far off on average,
/// plus a twentieth of the tile's own range for what a demosaic
/// legitimately moves between neighbors, is not a picture. What a
/// failed allocation returned measured 5.6.
const PLAUSIBLE: f32 = 3.0;
const PLAUSIBLE_RANGE: f32 = 0.05;

/// How far past its tile's input a value of the answer may lie, in
/// stabilized units, before an fp16 answer is refused: the bound is the
/// least and greatest input over the whole tile, margins in (what the
/// core's answer is drawn from), and over every channel, widened by
/// this plus [`RANGE_SHARE`] of their span. A mean cannot see a few bad
/// runs; a bound on every value does.
///
/// Every channel, not each its own, and a wide share: on real answers
/// at fp32 (the `denoise_limits` test, 23 runs over 16 frames) the
/// network rebuilds a channel well past its own samples where it is
/// clipped or seen at a few sites only (a highlight, a bright sky,
/// candle flames), following the other channels, by up to a fifth of
/// its range; and it rebuilds a clipped highlight past every sample of
/// the tile, the brightest channel's clip included, by up to 33 units,
/// 16 percent of the tile's span. Why the bound never refuses a right
/// answer:
///
/// - The noise is unit variance in the stabilized space, so a tile's
///   noisy extremes already sit beyond its clean ones by the noise's
///   own tail (over the million samples of a tile, some 5 units). The
///   clean value at a feature only a sample or two wide can lie above
///   every noisy sample of it by at most that tail, about 5; 6 covers
///   it.
/// - A black frame: the input is cut at zero before the transform,
///   whose zero is zero, so the input's least is 0 and a right answer
///   (about 0, a fraction of a unit either side) is within 6 of it.
/// - A clipped highlight: what the network rebuilds past the clip, and
///   what a demosaic overshoots at an edge, is a share of the span,
///   which [`RANGE_SHARE`] covers twice over.
const RANGE_OVER: f32 = 6.0;
/// The share of the tile's input span an answer may pass it by: more
/// than twice the most measured (16 percent, a rebuilt highlight), so
/// the worst right answer sits under half its limit. In linear light
/// it lets the brightest value pass the tile's by about 1.8 times;
/// garbage read as white (thousands of units) is far past it.
const RANGE_SHARE: f32 = 0.35;
/// A sample of the core is far from its input when its own channel of
/// the answer is this many units off, plus [`PLAUSIBLE_RANGE`] of the
/// channel's span: ten times the noise. A right answer moves a sample
/// that far only at a hot or dead photosite, or at fine detail it
/// smoothed; a noise model three times too low still moves under a
/// tenth of a percent that far.
const FAR: f32 = 10.0;
/// The share of the core's samples that may be far before the tile is
/// refused, though the mean passes: a hundredth, ten times what even a
/// noise model three times too low gives.
const FAR_SHARE: f64 = 0.01;
/// Far samples one after another along a row, or a column, that refuse
/// an fp16 tile: what
/// a bad run of a session looks like (the short runs of black and
/// white a picture breaks into), and what noise, hot photosites, and
/// smoothed detail never give, each far sample on its own.
const FAR_RUN: usize = 32;
/// The side of the windows the block test reads, in samples: a block
/// of garbage too short in rows and columns for [`FAR_RUN`] and too
/// small a share of the core for [`FAR_SHARE`] (a strip, a checkered
/// patch) still fills a window.
const BLOCK: usize = 32;
/// Windows of [`BLOCK`] are read at steps of this, so any square of
/// garbage of `BLOCK + CELL` a side fills one of them whole.
const CELL: usize = BLOCK / 2;
/// The share of a window's samples that may be far before an fp16 tile
/// is refused: a quarter, so a checkered patch (half far) is refused.
/// On real answers (the `denoise_limits` test, 23 runs) every window
/// stayed under a hundredth of this, as every row and column run did of
/// [`FAR_RUN`].
const BLOCK_SHARE: f32 = 0.25;
/// The least span the range's share is taken of, as a share of the
/// tile's brightest input: a tile clipped all the way across has a span
/// of the gaps between its channels' clips only, a few units, while
/// the network rebuilds past a clip by a share of the level (33 units
/// at a clip of 205). Three quarters keeps a pure white answer to a
/// mid-grey tile (1.4 times its stabilized level) out of range.
const SPAN_FLOOR: f32 = 0.75;

/// Tiles refused at fp16 in one run after which fp16 is off for the
/// rest of the process: one bad tile is run again at fp32 and the run
/// goes on; a few say the chip's fp16 cannot be trusted.
const FP16_REFUSALS: usize = 3;

/// Set once fp16 has been refused [`FP16_REFUSALS`] times in one run:
/// every later tile, run, and load is fp32.
static FP16_OFF: AtomicBool = AtomicBool::new(false);

/// Whether fp16 has been turned off for this process, its answers
/// refused too often ([`FP16_REFUSALS`]).
pub fn fp16_off() -> bool {
    FP16_OFF.load(Ordering::Relaxed)
}
/// Mosaic samples of margin on every side of a tile: more than the
/// network's effective reach, so seams do not show.
pub const DEFAULT_MARGIN: usize = 96;

/// The read-noise variance a silent model is given: a sigma of 1e-4,
/// well under any sensor's.
const SILENT_B: f32 = 1e-8;

/// An X-Trans tile's side, margins in, is a whole number of these: the
/// pattern's period of 6 times the network's 16 (its packing halves the
/// side, and its three levels down halve it three times more). Tiles
/// and margins are cut to it ([`Tiling::xtrans`]).
pub const XTRANS_STEP: usize = 48;

/// The smallest tile a Bayer frame is cut at ([`Tiling::even`]).
const SMALLEST_TILE: usize = 32;

/// A Bayer tile made smaller ([`Tiling::fitted`]) loses a whole number of
/// these: the network's 16, as in [`XTRANS_STEP`].
const BAYER_STEP: usize = 16;

/// Which mosaic a network takes, told by its input's name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Takes {
    /// A 2x2 Bayer mosaic, packed to four planes at half resolution.
    Bayer,
    /// Fujifilm's 6x6 X-Trans mosaic, one plane at full resolution.
    XTrans,
}

impl Takes {
    /// The name of the network's input.
    pub(crate) fn input(self) -> &'static str {
        match self {
            Takes::Bayer => "packed",
            Takes::XTrans => "mosaic",
        }
    }

    /// The mosaic, in words, for a message a person may read.
    fn mosaic(self) -> &'static str {
        match self {
            Takes::Bayer => "a 2x2 Bayer mosaic",
            Takes::XTrans => "an X-Trans mosaic",
        }
    }

    fn of_input(name: &str) -> Option<Self> {
        [Takes::Bayer, Takes::XTrans]
            .into_iter()
            .find(|t| t.input() == name)
    }

    /// What a registered tier takes.
    pub fn of(model: &Model) -> Self {
        if crate::registry::takes_xtrans(model) {
            Takes::XTrans
        } else {
            Takes::Bayer
        }
    }
}

/// How to cut a frame for the network.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Tiling {
    pub tile: usize,
    pub margin: usize,
}

impl Default for Tiling {
    fn default() -> Self {
        Self {
            tile: DEFAULT_TILE,
            margin: DEFAULT_MARGIN,
        }
    }
}

/// The packed side of every tile at the default tiling, margins and
/// edge tiles included (the mirror fills those to size): what the
/// model's free `h` and `w` are fixed to on Core ML.
pub const FIXED_SIDE: usize = (DEFAULT_TILE + 2 * DEFAULT_MARGIN) / 2;

impl Tiling {
    /// The tile and margin `run` uses: even, and not below 32 and 2.
    fn even(self) -> (usize, usize) {
        (self.tile.max(SMALLEST_TILE) & !1, self.margin.max(2) & !1)
    }

    /// The packed side of every tile this tiling cuts.
    pub fn packed_side(self) -> usize {
        let (tile, margin) = self.even();
        (tile + 2 * margin) / 2
    }

    /// The tile and margin `run` cuts an X-Trans frame at: the tile to
    /// the nearest whole number of [`XTRANS_STEP`]s, one at least, and
    /// the margin up to a whole number of half steps, so every tile's
    /// side is whole steps and starts at the pattern's phase. The
    /// default's 1024 and 96 are 1008 and 96, 1200 a side; the small
    /// tile's 512 is 528, 720 a side.
    pub fn xtrans(self) -> (usize, usize) {
        let half = XTRANS_STEP / 2;
        let tile = (self.tile + half) / XTRANS_STEP;
        (
            tile.max(1) * XTRANS_STEP,
            self.margin.max(1).div_ceil(half) * half,
        )
    }

    /// This tiling with its tile made smaller, down to half, where
    /// that covers a frame of `width` by `height` (as far as its tiles
    /// reach, from the first one's start) with less for the network to
    /// do: every tile is run whole, the last row and column too, and a
    /// frame a little over so many tiles pays for a row that is mostly
    /// mirrored. At 1008, 7728 by 5152 is 48 tiles, the last row 112
    /// samples of picture; at 864 it is 54 with 13 percent less in them.
    /// The margin stays, so the answer does. Never a larger tile, which
    /// the card may not have the memory for, and the tile is left as it
    /// is for less than a twentieth of the work: a card runs some sizes
    /// quicker than others by more than that.
    fn fitted(self, takes: Takes, width: usize, height: usize) -> Self {
        let ((tile, margin), step) = match takes {
            Takes::Bayer => (self.even(), BAYER_STEP),
            Takes::XTrans => (self.xtrans(), XTRANS_STEP),
        };
        let work = |tile: usize| {
            let side = tile + 2 * margin;
            width.div_ceil(tile) * height.div_ceil(tile) * side * side
        };
        let best = (1..)
            .map_while(|n| tile.checked_sub(n * step))
            .take_while(|&t| t >= step.max(SMALLEST_TILE) && 2 * t >= tile)
            .fold(tile, |best, t| if work(t) < work(best) { t } else { best });
        let worth = 20 * work(best) <= 19 * work(tile);
        Self {
            tile: if worth { best } else { tile },
            margin,
        }
    }

    /// The side of every tile this tiling cuts, as a network that
    /// takes `takes` is handed it: packed for Bayer, in samples for
    /// X-Trans. What Core ML's session is fixed to.
    pub fn input_side(self, takes: Takes) -> usize {
        match takes {
            Takes::Bayer => self.packed_side(),
            Takes::XTrans => {
                let (tile, margin) = self.xtrans();
                tile + 2 * margin
            }
        }
    }
}

/// The tile the denoiser runs at on `provider`, and why, for the log:
/// what [`Denoiser::load`] and [`Denoiser::from_store`] choose, from
/// what this machine says ([`crate::ram::physical`] and the WebGPU
/// probe); [`Denoiser::load_tiled`] runs the tiling it is handed.
/// Only WebGPU's is chosen: from the card's own memory (`card`) on a
/// discrete adapter, from the machine's (`machine`) on unified memory
/// ([`runtime::webgpu_adapter_kind`]), [`DEFAULT_TILE`] where the
/// memory is not known, as before there was a choice. An integrated
/// GPU that is not Apple silicon runs no larger than its `tier`'s
/// [`Tier::integrated_tile`], so no one tile outlasts its driver's
/// watchdog. `env` is `GREYCARD_DENOISE_TILE`, a tile in mosaic
/// samples, over the choice on any provider but Core ML, whose session
/// takes the default's shape only. The NPU's session takes
/// [`NPU_TILE`]'s only ([`session_tiling`]).
pub fn choose_tile(
    provider: Provider,
    adapter: Option<runtime::AdapterKind>,
    tier: Tier,
    card: Option<u64>,
    machine: Option<u64>,
    env: Option<&str>,
) -> (usize, String) {
    let unified = adapter.map(runtime::AdapterKind::unified);
    const GIB: f64 = (1u64 << 30) as f64;
    if provider == Provider::CoreMl {
        return (
            DEFAULT_TILE,
            "Core ML, whose session takes this tile only".to_string(),
        );
    }
    if provider == Provider::Npu {
        return (
            NPU_TILE,
            "the NPU, whose session takes this tile only".to_string(),
        );
    }
    let asked = env.map(|v| (v, v.trim().parse::<usize>().ok().filter(|&t| t > 0)));
    if let Some((v, Some(tile))) = asked {
        return (tile, format!("GREYCARD_DENOISE_TILE={v}"));
    }
    let (tile, why) = if provider != Provider::WebGpu {
        (DEFAULT_TILE, format!("on {}", provider.label()))
    } else {
        match (unified, card, machine) {
            (Some(true), _, Some(m)) => {
                let tile = if m >= UNIFIED_FROM {
                    DEFAULT_TILE
                } else {
                    SMALL_TILE
                };
                // To the nearest GiB, as a machine's memory is sold.
                (tile, format!("{} GiB unified", (m + (1 << 29)) >> 30))
            }
            (Some(true), _, None) => (DEFAULT_TILE, "unified, its memory not known".to_string()),
            (_, Some(c), _) => {
                let tile = if c >= CARD_FROM {
                    DEFAULT_TILE
                } else {
                    SMALL_TILE
                };
                (tile, format!("the card's {:.1} GiB", c as f64 / GIB))
            }
            (_, None, _) => (DEFAULT_TILE, "the card's memory not known".to_string()),
        }
    };
    // Past the memory's choice, an integrated GPU's watchdog.
    let watchdog = tier.integrated_tile();
    let integrated =
        provider == Provider::WebGpu && adapter == Some(runtime::AdapterKind::Integrated);
    let (tile, mut why) = if integrated && tile > watchdog {
        let why = format!("{why}, integrated: the {} tier's tile", tier.name());
        (watchdog, why)
    } else {
        (tile, why)
    };
    if let Some((v, None)) = asked {
        why.push_str(&format!(", GREYCARD_DENOISE_TILE={v} not a tile"));
    }
    (tile, why)
}

pub struct Denoiser {
    loaded: Loaded,
    version: String,
    /// The mosaic its network takes.
    takes: Takes,
    /// The tiling chosen for the provider the model settled on.
    tiling: Tiling,
    /// The model's tier, [`Tier::Best`] for a file named by path: what
    /// a tile is chosen for again should the NPU be let go of.
    tier: Tier,
    /// The packed side the session takes, where it takes one only
    /// (Core ML, the NPU).
    fixed: Option<usize>,
    /// Whether its answers are computed at fp16: from the tier's fp16
    /// file, which Core ML was handed ([`Denoiser::from_store`]) and
    /// kept, or on the NPU, whatever the file.
    fp16: bool,
    /// The tier's own file, which a tile the fp16 file's answer was
    /// refused for is run again on.
    own: PathBuf,
    /// The providers it was loaded from without the NPU, which every
    /// tile runs on once the NPU is let go of
    /// ([`Denoiser::leave_npu`]).
    rest: Vec<Provider>,
    /// Whether the NPU was on offer at the load, won or not: a load
    /// without it is made again once Intel's provider arrives.
    npu_offered: bool,
    /// Loaded on the NPU, what holds its runs on the card should it be
    /// let go of onto WebGPU ([`Denoiser::let_fp16_go`]), as a load
    /// there would have held them.
    rest_on_card: Option<runtime::OnCard>,
    /// The session on `own`, opened at the first tile refused at fp16:
    /// on the CPU for the NPU's ([`Denoiser::fp32_session`]).
    fp32: Option<Loaded>,
    /// Each tile's [`Assessment`], kept while measuring
    /// ([`Denoiser::measure`]).
    measured: Option<Vec<TileMeasure>>,
    /// The session on the card, as the provider record names it: a
    /// device lost while it runs puts it off the card
    /// ([`runtime::HELD`]).
    on_card: Option<runtime::OnCard>,
    /// A test's failure, and the tiles before it
    /// ([`Denoiser::fail_after`]).
    #[cfg(any(test, feature = "testing"))]
    fails_by_test: Option<(usize, String)>,
}

/// What a run's answer is made on, which the disk cache keys it by
/// ([`crate::DenoiseCache::key`]): whether it is computed at fp16,
/// from the tier's fp16 file on Core ML or on the NPU. Not the
/// provider: their answers stand in for each other, as they always
/// have.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Runs {
    fp16: bool,
}

impl Runs {
    pub fn new(fp16: bool) -> Self {
        Self { fp16 }
    }

    /// Whether it computes at fp16: as loaded, unless fp16 has been
    /// turned off since ([`fp16_off`]), when every tile runs at fp32.
    pub fn fp16(self) -> bool {
        self.fp16 && !fp16_off()
    }
}

/// The variable that keeps the denoiser at fp32 when set to anything
/// but `0` or empty: Core ML on a tier's own fp32 file, and the
/// denoiser off the NPU, which computes at fp16. For comparing the two
/// on one machine, or a frame fp16 is suspected on.
pub const FP32_VAR: &str = "GREYCARD_DENOISE_FP32";

fn fp32_wanted(value: Option<&str>) -> bool {
    value.is_some_and(|v| !v.is_empty() && v != "0")
}

/// Whether [`FP32_VAR`] keeps Core ML on the tier's own file, and the
/// denoiser off the NPU, this run.
pub fn fp32_refused() -> bool {
    fp32_wanted(std::env::var(FP32_VAR).ok().as_deref())
}

/// The file Core ML opens for a tier and the hash its load is
/// remembered under: the tier's fp16 file, here as `fp16`, where Core
/// ML is `offered` and has not `failed` that file on record, under
/// both files' hashes; otherwise the tier's own file, under its own.
/// So a Mac whose Core ML cannot run the fp16 file opens the fp32 one
/// there again from the next load, as it did before the fp16 file was
/// published, rather than leaving Core ML for good.
pub(crate) fn core_ml_plan(
    own: &str,
    fp16: Option<(&crate::registry::File, PathBuf)>,
    offered: bool,
    failed: impl FnOnce(&str) -> bool,
) -> (Option<PathBuf>, String) {
    if let Some((file, path)) = fp16.filter(|_| offered) {
        let both = format!("{own}+{}", file.sha256);
        if !failed(&both) {
            return (Some(path), both);
        }
        log::info!(
            "Core ML failed {} at an earlier load; it opens the tier's own file",
            file.name
        );
    }
    (None, own.to_string())
}

/// What [`Denoiser::from_store`] gives Core ML for `model` on
/// `providers`: the tier's fp16 file, where it is here, Core ML is
/// offered, fp16 is refused neither by [`FP32_VAR`] nor in this process
/// ([`fp16_off`]), and Core ML has not failed the file on record; and
/// the hash the load is remembered under. Also what the disk cache's
/// key is made from before a load ([`crate::DenoiseCache::kept_runs`]),
/// so the two cannot settle apart. The record is read, and ONNX Runtime
/// started for it, only where the fp16 file is here and offered.
pub(crate) fn core_ml_choice(
    store: &Store,
    model: &Model,
    providers: &[Provider],
) -> (Option<PathBuf>, String) {
    let fp16 = crate::registry::core_ml_file(model).zip(store.core_ml_path(model));
    core_ml_plan(
        model.files[0].sha256,
        fp16,
        providers.contains(&Provider::CoreMl) && !fp32_refused() && !fp16_off(),
        |both| runtime::remembered_failure(store.root(), both, Provider::CoreMl, providers),
    )
}

/// Whether the denoiser would be offered the NPU on `given`, the store
/// aside: the NPU can be used this run ([`crate::npu::usable`]), fp16,
/// which the NPU computes at, is refused neither by [`FP32_VAR`] nor in
/// this process ([`fp16_off`]), and `given` runs the models off the CPU
/// ([`crate::runtime::MODELS_CPU`]). What Intel's provider is fetched
/// for, so it is fetched only where it would be used.
pub fn npu_on_offer(given: &[Provider]) -> bool {
    crate::npu::usable()
        && !fp32_refused()
        && !fp16_off()
        && given.iter().any(|&p| p != Provider::Cpu)
}

/// Whether a load from `store` on `given` would be offered the NPU now
/// ([`npu_on_offer`], with Intel's provider in `store`): for a caller
/// holding a denoiser loaded without it, loaded again once the provider
/// has arrived.
pub fn npu_offered_from(store: &Store, given: &[Provider]) -> bool {
    npu_on_offer(given) && crate::npu::offered(store).is_some()
}

/// `given` with the NPU first where the denoiser is offered it
/// ([`npu_offered_from`]). What a tier is loaded on
/// ([`Denoiser::from_store`]), and what the disk cache's key is made
/// from before a load ([`crate::DenoiseCache::kept_runs`]), so the two
/// cannot settle apart.
pub(crate) fn offered_on(store: &Store, given: &[Provider]) -> Vec<Provider> {
    crate::npu::first(given, npu_offered_from(store, given))
}

/// What a load has WebGPU warm up on ([`card_warm_up`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CardWarmUp {
    /// Nothing: no session is opened there.
    Nothing,
    /// A small input.
    Small,
    /// A tile whole: the load needs a run's room. `spare`: the provider
    /// it is to be raced against, the NPU, could run the denoiser alone
    /// ([`CardLoad::Without`]).
    Whole { tile: usize, spare: bool },
}

/// How a load treats WebGPU ([`Denoiser::from_store_on`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CardLoad {
    /// As [`card_warm_up`] has it.
    #[default]
    AsGiven,
    /// Warmed up on a small input and raced against nothing, on a card
    /// short of a whole tile.
    Small,
    /// Not opened, nor the CPU after it: the provider it is to be raced
    /// against alone, the race left for a load the card has the room for.
    Without,
}

impl CardLoad {
    /// Those of `providers` the load leaves unopened.
    fn skips(self, providers: &[Provider]) -> Vec<Provider> {
        let skipped = |p: &Provider| match self {
            Self::AsGiven => false,
            Self::Small => p.takes_fixed(),
            Self::Without => !p.takes_fixed(),
        };
        providers.iter().copied().filter(skipped).collect()
    }
}

/// What loading `model` from `store` on `given`
/// ([`Denoiser::from_store`]) has WebGPU warm up on, as the record of
/// earlier loads has it: a tile whole where it is raced against the NPU
/// or won that race, nothing where the NPU won it or WebGPU is on
/// record as failing the model, and a small input elsewhere.
pub fn card_warm_up(store: &Store, model: &Model, given: &[Provider]) -> CardWarmUp {
    let providers = offered_and_registered(store, model, given);
    let (_, hash) = core_ml_choice(store, model, &providers);
    let tiling = session_tiling(&providers);
    let fixed = fixed_sides(tiling, Takes::of(model));
    let spare = match runtime::on_webgpu(store.root(), &hash, &providers, &fixed) {
        runtime::OnWebGpu::Nothing => return CardWarmUp::Nothing,
        runtime::OnWebGpu::Opened { spare } => spare,
    };
    if providers.contains(&Provider::Npu) {
        let tile = webgpu_tile(model);
        CardWarmUp::Whole { tile, spare }
    } else if providers.iter().any(|&p| p.takes_fixed()) {
        let tile = tiling.tile;
        CardWarmUp::Whole { tile, spare }
    } else {
        CardWarmUp::Small
    }
}

/// The free dimensions of a network taking `takes` and their sizes at
/// `tiling`, which Core ML and the NPU are compiled for, and a race is
/// on record under.
fn fixed_sides(tiling: Tiling, takes: Takes) -> [(&'static str, i64); 2] {
    let side = tiling.input_side(takes) as i64;
    [("h", side), ("w", side)]
}

/// [`offered_on`], Intel's provider registered with ONNX Runtime where
/// the NPU is offered, or the NPU left out where it would not register.
fn offered_and_registered(store: &Store, model: &Model, given: &[Provider]) -> Vec<Provider> {
    let providers = offered_on(store, given);
    if providers.contains(&Provider::Npu)
        && let Err(why) = crate::npu::offered(store)
            .ok_or_else(|| "it is not in the model store".to_string())
            .and_then(|library| crate::npu::register(&library))
    {
        log::warn!(
            "{model}: Intel's provider would not register ({why}); loaded without the NPU",
            model = model.name
        );
        return crate::npu::without(&providers);
    }
    providers
}

/// The tile `model` runs at on WebGPU here ([`choose_tile`]), told
/// without loading it.
pub fn webgpu_tile(model: &Model) -> usize {
    #[cfg(any(test, feature = "testing"))]
    if crate::npu::by_test().is_some() {
        return DEFAULT_TILE;
    }
    tile_on(Provider::WebGpu, Tier::of(model)).0
}

#[cfg(any(test, feature = "testing"))]
thread_local! {
    /// The loads from a store a test's thread has asked for, once it
    /// loads no model ([`load_by_test`]).
    static LOADS_BY_TEST: std::cell::RefCell<Option<Vec<CardLoad>>> =
        const { std::cell::RefCell::new(None) };
}

/// From here on [`Denoiser::from_store_on`] on this thread loads no
/// model and fails, written down, on a machine with an NPU or without
/// (`npu`), whose record is what the store holds ([`record_by_test`]):
/// for a test of which loads are reached.
#[cfg(any(test, feature = "testing"))]
pub fn load_by_test(npu: bool) {
    LOADS_BY_TEST.with(|l| *l.borrow_mut() = Some(Vec::new()));
    crate::npu::set_by_test(Some(npu));
}

/// The loads asked for since [`load_by_test`], or none where this
/// thread loads models.
#[cfg(any(test, feature = "testing"))]
pub fn loads_by_test() -> Option<Vec<CardLoad>> {
    LOADS_BY_TEST.with(|l| l.borrow().clone())
}

/// Put on record in `store`, for a test's machine ([`load_by_test`]),
/// that `provider` ran `model` in `run_us` in its race on `given`, or
/// failed it.
#[cfg(any(test, feature = "testing"))]
pub fn record_by_test(
    store: &Store,
    model: &Model,
    given: &[Provider],
    provider: Provider,
    run_us: Option<u64>,
) {
    let providers = offered_on(store, given);
    let (_, hash) = core_ml_choice(store, model, &providers);
    let fixed = fixed_sides(session_tiling(&providers), Takes::of(model));
    runtime::record_by_test(store.root(), &hash, &providers, &fixed, provider, run_us);
}

/// The tiling a load on `providers` opens its session at: [`NPU_TILE`]
/// where the NPU is on offer, the one its session is compiled for, and
/// the default, Core ML's, elsewhere.
fn session_tiling(providers: &[Provider]) -> Tiling {
    if providers.contains(&Provider::Npu) {
        Tiling {
            tile: NPU_TILE,
            ..Tiling::default()
        }
    } else {
        Tiling::default()
    }
}

/// The tile a load that settles on `provider` runs `tier` at, and why:
/// [`choose_tile`] with what this machine says. Also what the disk
/// cache's key is made from before a load
/// ([`crate::DenoiseCache::kept_runs`]), so a record made on another
/// card keys by this one's tile.
pub(crate) fn tile_on(provider: Provider, tier: Tier) -> (usize, String) {
    let webgpu = provider == Provider::WebGpu;
    let adapter = webgpu.then(runtime::webgpu_adapter_kind).flatten();
    let env = std::env::var("GREYCARD_DENOISE_TILE").ok();
    choose_tile(
        provider,
        adapter,
        tier,
        webgpu.then(runtime::webgpu_memory).flatten(),
        adapter
            .is_some_and(runtime::AdapterKind::unified)
            .then(crate::ram::physical)
            .flatten(),
        env.as_deref(),
    )
}

/// The off-card gate every learned denoiser's load passes: refused
/// ([`Error::OffCard`]), and said in the log with the record's path,
/// where `off` finds a denoiser on the record under `store_root` for
/// this card. `name` is the tier's, or the file's for one named by path.
fn refuse_off_card(store_root: &Path, name: &str, off: impl FnOnce(&Path) -> bool) -> Result<()> {
    if off(store_root) {
        log::info!(
            "{name}: a learned denoiser is on record as off this card; not loaded ({})",
            runtime::off_card_path(store_root).display()
        );
        return Err(Error::OffCard);
    }
    Ok(())
}

impl Denoiser {
    /// Load the model at `path` on the first provider that runs it,
    /// its [`Denoiser::tiling`] chosen for that provider
    /// ([`choose_tile`]) and logged. Nothing here is registered, so no
    /// provider's answer for it is remembered; use
    /// [`Denoiser::from_store`] for that.
    pub fn load(path: &Path, providers: &[Provider]) -> Result<Self> {
        let tiling = session_tiling(providers);
        Self::load_inner(
            path,
            None,
            providers,
            None,
            tiling,
            None,
            Tier::Best,
            CardLoad::AsGiven,
        )
        .map(|d| d.choose(Tier::Best))
    }

    /// [`Denoiser::load`] for a model file the user named by path (the
    /// CLI's `--ai-denoise <path>`), refused as a tier is
    /// ([`Error::OffCard`]) while any learned denoiser is on the
    /// off-card record in `store` for the card this launch runs on: a
    /// card that lost under one is not trusted with another, and a file
    /// named by hand is one more. No store, no record to read.
    pub fn from_path(store: Option<&Store>, path: &Path, providers: &[Provider]) -> Result<Self> {
        if let Some(store) = store {
            refuse_off_card(store.root(), &path.display().to_string(), |root| {
                runtime::denoisers_off_here(root, providers)
            })?;
        }
        Self::load(path, providers)
    }

    /// [`Denoiser::load`] for runs at `tiling`, as given: nothing is
    /// chosen, and on Core ML or the NPU the session takes that
    /// tiling's tile only. For a caller measuring one tiling against
    /// another.
    pub fn load_tiled(path: &Path, providers: &[Provider], tiling: Tiling) -> Result<Self> {
        Self::load_inner(
            path,
            None,
            providers,
            None,
            tiling,
            None,
            Tier::Best,
            CardLoad::AsGiven,
        )
    }

    /// What the network in the file at `path` takes, read off a session
    /// opened on the CPU: for a file named by path where Core ML or the
    /// NPU is on offer, whose session is fixed to the tile's side before
    /// it opens.
    pub fn peek(path: &Path) -> Result<Takes> {
        let loaded = runtime::open_fixed(
            path,
            None,
            GraphOptimizationLevel::Level1,
            &[Provider::Cpu],
            None,
            &[],
            |_| Ok(()),
        )?;
        takes_of(&loaded)
    }

    /// `takes` is what the network is known to take, a registered
    /// tier's; for a file named by path it is read off the session,
    /// before the session is opened where Core ML or the NPU is on
    /// offer ([`Denoiser::peek`]). `tier` is the model's, for the tile
    /// a GPU raced against the NPU warms up on, and `card` how WebGPU is
    /// opened.
    #[allow(clippy::too_many_arguments)]
    fn load_inner(
        path: &Path,
        core_ml: Option<&Path>,
        providers: &[Provider],
        remember: Option<runtime::Remembered<'_>>,
        tiling: Tiling,
        takes: Option<Takes>,
        tier: Tier,
        card: CardLoad,
    ) -> Result<Self> {
        let fixed_on_offer = providers.iter().any(|&p| p.takes_fixed());
        let takes = match takes {
            None if fixed_on_offer => Some(Self::peek(path)?),
            known => known,
        };
        let input = takes.unwrap_or(Takes::Bayer);
        let side = tiling.input_side(input);
        // With Core ML or the NPU on offer every provider warms up on a
        // whole tile, so the timing `open` makes between them is a
        // tile's. With the NPU, each warms up on the tile it would run
        // at, a GPU on its own ([`tile_on`]) and the NPU on its
        // session's, and the race weighs each run by its tile's area,
        // so what is compared is a frame's time and not a tile's: the
        // NPU's smaller tile is not taken for speed, and an integrated
        // GPU is not held to a tile its watchdog would not let it run
        // ([`Tier::integrated_tile`]). The GPU warms up on that tile
        // whole, not a smaller one scaled up: the race's two times are
        // measured, not modelled, and a GPU that wins has compiled its
        // shaders for the tile it runs.
        let npu = providers.contains(&Provider::Npu);
        let own = |p: Provider| {
            if npu && !p.takes_fixed() {
                Tiling {
                    tile: tile_on(p, tier).0,
                    ..tiling
                }
            } else {
                tiling
            }
        };
        let area = |t: Tiling| {
            let core = match input {
                Takes::Bayer => t.even().0,
                Takes::XTrans => t.xtrans().0,
            };
            (core * core) as f64
        };
        let loaded = runtime::open_raced(
            path,
            core_ml,
            GraphOptimizationLevel::Level3,
            providers,
            remember,
            &fixed_sides(tiling, input),
            &card.skips(providers),
            |s, p| {
                let whole = fixed_on_offer && card != CardLoad::Small;
                warm(s, own(p).input_side(input), whole)
            },
            |p| {
                if npu {
                    area(own(p)) / area(Tiling::default())
                } else {
                    1.0
                }
            },
        )?;
        let found = takes_of(&loaded)?;
        if let Some(asked) = takes.filter(|&t| t != found) {
            return Err(Error::Shape(format!(
                "a network for {} where one for {} was asked",
                found.mosaic(),
                asked.mosaic()
            )));
        }
        let fixed = loaded.provider.takes_fixed().then_some(side);
        let fp16 = loaded.provider == Provider::Npu
            || (core_ml.is_some() && loaded.provider == Provider::CoreMl);
        // The off-card record keys a card by the providers without the
        // NPU, which no card holds: `denoisers_off_here` is asked with
        // the list the NPU was put in front of.
        let rest = crate::npu::without(providers);
        let on_card = runtime::OnCard::of(remember, loaded.provider, &rest);
        let rest_on_card = if loaded.provider == Provider::Npu {
            runtime::OnCard::of(remember, Provider::WebGpu, &rest)
        } else {
            None
        };
        let version = loaded
            .session
            .metadata()
            .ok()
            .and_then(|m| m.custom("greycard.version"))
            .unwrap_or_default();
        Ok(Self {
            loaded,
            version,
            takes: found,
            fixed,
            tiling,
            tier,
            fp16,
            own: path.to_path_buf(),
            rest,
            npu_offered: npu,
            rest_on_card,
            fp32: None,
            measured: None,
            on_card,
            #[cfg(any(test, feature = "testing"))]
            fails_by_test: None,
        })
    }

    /// The session on the tier's own file, opened the first time a tile
    /// answered at fp16 is refused: on the provider the fp16 file runs
    /// on, at its fixed side, the CPU after it should that fail. For the
    /// NPU, which computes at fp16 whatever it is handed, on the CPU: a
    /// few tiles a frame at most are refused before the NPU is let go
    /// of ([`FP16_REFUSALS`]), not worth a GPU's session beside the
    /// NPU's, and the CPU's takes any tile, so it warms up on a small
    /// one. Nothing about it is remembered in the provider record.
    fn fp32_session(&mut self) -> Result<&mut Loaded> {
        if self.fp32.is_none() {
            let provider = self.provider();
            let providers = match provider {
                Provider::Cpu | Provider::Npu => vec![Provider::Cpu],
                p => vec![p, Provider::Cpu],
            };
            let first = providers[0];
            let whole = provider != Provider::Npu;
            let side = self
                .fixed
                .unwrap_or_else(|| self.tiling.input_side(self.takes));
            log::info!(
                "denoiser opens {} at fp32 for the tiles refused at fp16",
                self.own.display()
            );
            let loaded = runtime::open_fixed(
                &self.own,
                None,
                GraphOptimizationLevel::Level3,
                &providers,
                None,
                &[("h", side as i64), ("w", side as i64)],
                |s| warm(s, side, whole),
            )?;
            if loaded.provider == first {
                log::info!("denoiser's fp32 file runs on {}", loaded.provider.label());
            } else {
                log::warn!(
                    "denoiser's fp32 file would not open on {}; it runs on {} at the full tile, \
                     slower",
                    first.label(),
                    loaded.provider.label()
                );
            }
            self.fp32 = Some(loaded);
        }
        Ok(self.fp32.as_mut().expect("opened above"))
    }

    /// Once fp16 is off for the process ([`fp16_off`]), hold the fp32
    /// session only: the fp16 one is let go of, not kept idle beside it
    /// (on an 8 to 16 GB Mac the two together are a model's memory
    /// twice), and the fp32 one takes its place, opened now if no tile
    /// opened it. What a later load opens is the fp32 file
    /// ([`Denoiser::from_store`]).
    fn settle_fp16(&mut self) -> Result<()> {
        if !(self.fp16 && fp16_off()) {
            return Ok(());
        }
        self.let_fp16_go()
    }

    /// Hold the fp32 session only, opened now if no tile opened it,
    /// and let the fp16 one go ([`Denoiser::settle_fp16`]). On the NPU,
    /// which computes at fp16 whatever it is handed, the NPU is let go
    /// of instead ([`Denoiser::leave_npu`]).
    fn let_fp16_go(&mut self) -> Result<()> {
        if self.provider() == Provider::Npu {
            return self.leave_npu();
        }
        self.fp32_session()?;
        let fp32 = self.fp32.take().expect("opened above");
        log::info!(
            "denoiser lets go of its fp16 session on {}; its fp32 file runs on {}",
            self.provider().label(),
            fp32.provider.label()
        );
        self.loaded = fp32;
        self.fp16 = false;
        Ok(())
    }

    /// Let the NPU go: fp16 is off for the process, or the NPU failed a
    /// tile. The tier's own file opens on the providers after it
    /// (`rest`), as a load without the NPU would have, and the tile is
    /// chosen again for the one it opens on ([`tile_on`]): its session
    /// takes any tile, so it warms up on a small one, and on WebGPU its
    /// runs are held on the card, as that load's would have been. The
    /// CPU's session for refused tiles, if one was opened, goes with the
    /// NPU's.
    fn leave_npu(&mut self) -> Result<()> {
        let loaded = runtime::open_fixed(
            &self.own,
            None,
            GraphOptimizationLevel::Level3,
            &self.rest,
            None,
            &[],
            |s| warm(s, 0, false),
        )?;
        let (tile, why) = tile_on(loaded.provider, self.tier);
        log::info!(
            "denoiser lets go of the NPU; it runs on {}, tile {tile}: {why}",
            loaded.provider.label()
        );
        if loaded.provider == Provider::WebGpu {
            self.on_card = self.rest_on_card.take();
        }
        self.loaded = loaded;
        self.fp32 = None;
        self.fixed = None;
        self.fp16 = false;
        self.tiling.tile = tile;
        Ok(())
    }

    /// Keep each tile's [`Assessment`] from now on, the strict tests
    /// refusing nothing, or stop keeping them: for measuring the limits
    /// on real answers. Taken with [`Denoiser::measured`].
    #[doc(hidden)]
    pub fn measure(&mut self, on: bool) {
        self.measured = on.then(Vec::new);
    }

    /// The tiles' assessments kept since [`Denoiser::measure`] or the
    /// last call, the keeping going on.
    #[doc(hidden)]
    pub fn measured(&mut self) -> Vec<TileMeasure> {
        self.measured
            .as_mut()
            .map(std::mem::take)
            .unwrap_or_default()
    }

    /// What its answers are made on, for the disk cache's key.
    pub fn runs(&self) -> Runs {
        Runs::new(self.fp16)
    }

    /// A registered tier from the store; [`Error::Missing`] when it
    /// has not been fetched. Its tiling is chosen as
    /// [`Denoiser::load`]'s is. Core ML opens the tier's fp16 file
    /// where the store has it ([`Store::core_ml_path`]), and the tier's
    /// own file where it does not; the other providers always open the
    /// tier's own. What is remembered of a load is kept under both
    /// files' hashes when the fp16 file is in it, so neither load
    /// settles on the other's record.
    ///
    /// Any tier is refused ([`Error::OffCard`]) while any learned
    /// denoiser is on the off-card record for the card this launch runs
    /// on ([`runtime::denoisers_off_here`]): not loaded there, and not on
    /// the CPU after it (§646 cut that rung). Every caller passes here:
    /// the window's develop, an export, a merge, and the CLI.
    ///
    /// Where the NPU is offered ([`npu_offered_from`]), the load
    /// registers Intel's provider from `store` with ONNX Runtime, once a
    /// process ([`crate::npu::register`]), and races the NPU against the
    /// first provider in `providers`; it is loaded without the NPU if
    /// the provider would not register. A process that registered it
    /// ends through [`runtime::end`], or a test lets it go first
    /// ([`crate::npu::unregister`]).
    pub fn from_store(store: &Store, model: &Model, providers: &[Provider]) -> Result<Self> {
        Self::from_store_on(store, model, providers, CardLoad::AsGiven)
    }

    /// [`Denoiser::from_store`], WebGPU opened as `card` has it: for a
    /// caller that has asked the card for the load's memory
    /// ([`card_warm_up`]).
    pub fn from_store_on(
        store: &Store,
        model: &Model,
        providers: &[Provider],
        card: CardLoad,
    ) -> Result<Self> {
        Self::from_store_gated(store, model, providers, card, |root| {
            runtime::denoisers_off_here(root, providers)
        })
    }

    /// [`Denoiser::from_store`] with the off-card gate's answer for the
    /// store's root given (`off`), so a test names the card.
    fn from_store_gated(
        store: &Store,
        model: &Model,
        providers: &[Provider],
        card: CardLoad,
        off: impl FnOnce(&Path) -> bool,
    ) -> Result<Self> {
        refuse_off_card(store.root(), model.name, off)?;
        if !store.have(model) {
            return Err(Error::Missing(model.name));
        }
        #[cfg(any(test, feature = "testing"))]
        if LOADS_BY_TEST.with(|l| l.borrow_mut().as_mut().map(|l| l.push(card)).is_some()) {
            return Err(Error::Shape("a test loads no model".into()));
        }
        let fp32 = fp32_refused();
        if fp32 {
            log::info!("{FP32_VAR} is set: Core ML opens the tier's fp32 file, and no NPU is used");
        }
        let off = fp16_off();
        if off && !fp32 {
            log::info!(
                "fp16 was refused earlier this session: Core ML opens the tier's fp32 file, and \
                 no NPU is used"
            );
        }
        let providers = &offered_and_registered(store, model, providers);
        let (core_ml, hash) = core_ml_choice(store, model, providers);
        let remember = runtime::Remembered {
            store_root: store.root(),
            model: model.id,
            hash: &hash,
        };
        Self::load_inner(
            &store.path(model, &model.files[0]),
            core_ml.as_deref(),
            providers,
            Some(remember),
            session_tiling(providers),
            Some(Takes::of(model)),
            Tier::of(model),
            card,
        )
        .map(|d| d.choose(Tier::of(model)))
    }

    /// The tile chosen for the provider the session settled on, and
    /// logged. The session was opened at its tiling
    /// ([`session_tiling`]), the shape Core ML or the NPU is fixed to;
    /// another provider runs whatever tile it is handed. `tier` is the
    /// model's, [`Tier::Best`] for a file named by path.
    fn choose(mut self, tier: Tier) -> Self {
        let (tile, why) = tile_on(self.provider(), tier);
        log::info!("denoiser tile {tile}: {why}");
        self.tiling.tile = tile;
        self
    }

    pub fn provider(&self) -> Provider {
        self.loaded.provider
    }

    /// Where it runs, for a person: the provider's label, and on Core
    /// ML whether the tier's fp16 file is what runs.
    pub fn label(&self) -> &'static str {
        if self.provider() == Provider::CoreMl && self.runs().fp16() {
            "CoreML (fp16)"
        } else {
            self.provider().label()
        }
    }

    /// Whether the NPU was on offer at its load, whether or not it won
    /// the race: one loaded without it is loaded again once Intel's
    /// provider has arrived ([`offered_on`]).
    pub fn npu_offered(&self) -> bool {
        self.npu_offered
    }

    /// Hold its runs as under way on the card `on` names, whatever it
    /// was loaded on: for a test of the hold, which has no card.
    #[doc(hidden)]
    pub fn hold_on_card(&mut self, on: runtime::OnCard) {
        self.on_card = Some(on);
    }

    /// The provider it says it runs on, whatever it was loaded on: for a
    /// test of what is asked of one on the card.
    #[cfg(any(test, feature = "testing"))]
    pub fn say_on(&mut self, provider: Provider) {
        self.loaded.provider = provider;
    }

    /// Every run after `tiles` of its tiles fails with `why`: for a test
    /// of a card lost in one.
    #[cfg(any(test, feature = "testing"))]
    pub fn fail_after(&mut self, tiles: usize, why: &str) {
        self.fails_by_test = Some((tiles, why.to_string()));
    }

    /// How many tiles [`Denoiser::run_until`] makes of a `width` by
    /// `height` mosaic of `pattern` at `tiling`, before each of which it
    /// asks whether to stop.
    pub fn tiles(
        &self,
        width: usize,
        height: usize,
        pattern: &CfaPattern,
        tiling: Tiling,
    ) -> usize {
        // As the tiles are walked: from this far before the first sample.
        let (tile, before) = match self.takes {
            Takes::Bayer => (
                tiling.even().0,
                rggb_offset(pattern).map(|(dx, dy)| (2 * dx, 2 * dy)),
            ),
            Takes::XTrans => {
                let first = |d: usize| if d == 0 { 0 } else { 6 - d };
                (
                    tiling.xtrans().0,
                    xtrans_offset(pattern).map(|(dx, dy)| (first(dx), first(dy))),
                )
            }
        };
        let (x, y) = before.unwrap_or_default();
        (width + x).div_ceil(tile) * (height + y).div_ceil(tile)
    }

    /// Whether it computes at fp16, on the tier's fp16 file or the
    /// NPU: loaded so, and fp16 not turned off since ([`fp16_off`]).
    pub fn fp16(&self) -> bool {
        self.runs().fp16()
    }

    /// The mosaic its network takes.
    pub fn takes(&self) -> Takes {
        self.takes
    }

    /// The tiling to [`Denoiser::run`] at: chosen for its provider, or
    /// the one [`Denoiser::load_tiled`] was handed.
    pub fn tiling(&self) -> Tiling {
        self.tiling
    }

    /// The version the model file declares, for the edit's record.
    pub fn version(&self) -> &str {
        &self.version
    }

    /// Demosaic and denoise a mosaic of the kind its network takes
    /// ([`Denoiser::takes`]): a 2x2 Bayer one, or an X-Trans one.
    /// `samples` are one per pixel with the white balance applied, as
    /// the engine's demosaic takes them; `model` is the frame's noise
    /// model transformed for those gains. Returns interleaved RGB, one
    /// triple per pixel, in the samples' units. Samples below zero are
    /// read as zero.
    pub fn run(
        &mut self,
        samples: &[f32],
        width: usize,
        height: usize,
        pattern: &CfaPattern,
        model: &NoiseModel,
        tiling: Tiling,
    ) -> Result<Vec<f32>> {
        self.run_until(samples, width, height, pattern, model, tiling, &|| false)
    }

    /// [`Denoiser::run`], asking `stop` before each tile whether the
    /// answer is still wanted: [`Error::Stopped`] when it is not, with
    /// nothing kept of the tiles run.
    #[allow(clippy::too_many_arguments)]
    pub fn run_until(
        &mut self,
        samples: &[f32],
        width: usize,
        height: usize,
        pattern: &CfaPattern,
        model: &NoiseModel,
        tiling: Tiling,
        stop: &dyn Fn() -> bool,
    ) -> Result<Vec<f32>> {
        if samples.len() != width * height {
            return Err(Error::Shape(format!(
                "{width}x{height} mosaic with {} samples",
                samples.len()
            )));
        }
        self.settle_fp16()?;
        // A silent channel (a = b = 0) has no transform; give it the
        // faintest read noise so the network sees a finite picture.
        let vst: [Vst; 3] = std::array::from_fn(|c| {
            if model.a[c] <= 0.0 && model.b[c] <= 0.0 {
                Vst::new(0.0, SILENT_B)
            } else {
                Vst::of(model, c)
            }
        });
        match self.takes {
            Takes::Bayer => self.run_bayer(samples, width, height, pattern, &vst, tiling, stop),
            Takes::XTrans => self.run_xtrans(samples, width, height, pattern, &vst, tiling, stop),
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn run_bayer(
        &mut self,
        samples: &[f32],
        width: usize,
        height: usize,
        pattern: &CfaPattern,
        vst: &[Vst; 3],
        tiling: Tiling,
        stop: &dyn Fn() -> bool,
    ) -> Result<Vec<f32>> {
        let offset = rggb_offset(pattern)
            .ok_or_else(|| Error::Shape(format!("not a 2x2 Bayer pattern: {pattern}")))?;
        if width < 4 || height < 4 {
            return Err(Error::Shape(format!("{width}x{height} is too small")));
        }
        let tiling = if self.fixed.is_none() {
            tiling.fitted(Takes::Bayer, width + 2 * offset.0, height + 2 * offset.1)
        } else {
            tiling
        };
        let (tile, margin) = tiling.even();
        let half = (tile + 2 * margin) / 2;
        if let Some(fixed) = self.fixed.filter(|&f| f != half) {
            return Err(Error::Shape(format!(
                "a {half}x{half} tile on {}, whose session takes {fixed}x{fixed} only",
                self.loaded.provider.name()
            )));
        }
        // The tile it runs at, which the card's free memory or the
        // frame's size may have made smaller than the one chosen at the
        // load.
        log::info!(
            "denoiser runs {width}x{height} at a tile of {tile} on {}",
            self.label()
        );
        // Held as under way on the card while it runs, so a device lost
        // meanwhile, or the run failing on one, puts this model off it.
        let on_card = self.on_card.clone();
        let mut measured = self.measured.take();
        let out = runtime::HELD.run(on_card.as_ref(), || {
            bayer_tiles(
                self,
                &FP16_OFF,
                samples,
                (width, height),
                offset,
                vst,
                (tile, margin),
                stop,
                measured.as_mut(),
            )
        });
        self.measured = measured;
        out
    }

    #[allow(clippy::too_many_arguments)]
    fn run_xtrans(
        &mut self,
        samples: &[f32],
        width: usize,
        height: usize,
        pattern: &CfaPattern,
        vst: &[Vst; 3],
        tiling: Tiling,
        stop: &dyn Fn() -> bool,
    ) -> Result<Vec<f32>> {
        let offset = xtrans_offset(pattern)
            .ok_or_else(|| Error::Shape(format!("not an X-Trans pattern: {pattern}")))?;
        if width < 6 || height < 6 {
            return Err(Error::Shape(format!("{width}x{height} is too small")));
        }
        let tiling = if self.fixed.is_none() {
            let reach = |n: usize, d: usize| if d == 0 { n } else { n + 6 - d };
            tiling.fitted(
                Takes::XTrans,
                reach(width, offset.0),
                reach(height, offset.1),
            )
        } else {
            tiling
        };
        let (tile, margin) = tiling.xtrans();
        let side = tile + 2 * margin;
        if let Some(fixed) = self.fixed.filter(|&f| f != side) {
            return Err(Error::Shape(format!(
                "a {side}x{side} tile on {}, whose session takes {fixed}x{fixed} only",
                self.loaded.provider.name()
            )));
        }
        log::info!(
            "denoiser runs {width}x{height} at a tile of {tile} on {}",
            self.label()
        );
        let on_card = self.on_card.clone();
        let mut measured = self.measured.take();
        let out = runtime::HELD.run(on_card.as_ref(), || {
            xtrans_tiles(
                self,
                &FP16_OFF,
                samples,
                (width, height),
                offset,
                vst,
                (tile, margin),
                stop,
                measured.as_mut(),
            )
        });
        self.measured = measured;
        out
    }
}

/// What answers a tile: a [`Denoiser`]'s session, or a test's
/// stand-in.
trait Answer {
    /// The answer to one tile's `input`, shaped `shape`: three planes of
    /// the tile's side, from the session's own file, or from the tier's
    /// own fp32 file when `fp32` is asked of a session on the fp16 one.
    fn answer(&mut self, input: &[f32], shape: [usize; 4], fp32: bool) -> Result<Vec<f32>>;

    /// Whether the session answers at fp16: from the tier's fp16 file,
    /// or on the NPU.
    fn on_fp16(&self) -> bool;

    /// fp16 has been turned off for the process: let go of the fp16
    /// session.
    fn fp16_turned_off(&mut self) -> Result<()> {
        Ok(())
    }
}

impl Answer for Denoiser {
    fn answer(&mut self, input: &[f32], shape: [usize; 4], fp32: bool) -> Result<Vec<f32>> {
        #[cfg(any(test, feature = "testing"))]
        if let Some((left, why)) = self.fails_by_test.as_mut() {
            if *left == 0 {
                return Err(Error::Shape(why.clone()));
            }
            *left -= 1;
        }
        let name = self.takes.input();
        let run = |session: &mut runtime::Gated| -> Result<Vec<f32>> {
            let tensor = Tensor::from_array((shape, input.to_vec()))?;
            let outputs = session.run(ort::inputs![name => tensor])?;
            let (_, rgb) = outputs["rgb"].try_extract_tensor::<f32>()?;
            Ok(rgb.to_vec())
        };
        if fp32 && self.fp16 {
            return run(&mut self.fp32_session()?.session);
        }
        match run(&mut self.loaded.session) {
            // The NPU failing a tile is let go of, for this load and
            // every later one this run ([`crate::npu::let_go`]), and the
            // tile and the rest are answered by the providers after it:
            // the frame is not lost to it.
            Err(e) if self.provider() == Provider::Npu => {
                log::warn!("denoiser: the NPU failed a tile ({e}); letting it go");
                crate::npu::let_go();
                self.leave_npu()?;
                run(&mut self.loaded.session)
            }
            answer => answer,
        }
    }

    fn on_fp16(&self) -> bool {
        self.fp16
    }

    fn fp16_turned_off(&mut self) -> Result<()> {
        self.settle_fp16()
    }
}

/// A run's check on each tile's answer ([`Assessment`]), and what it
/// does with one refused. An fp16 answer is refused by either verdict
/// and the tile run again at fp32; an fp32 answer, first or again, by
/// the old one only ([`Assessment::broken`]), what the strict tests
/// would have said of it logged at debug, since a false refusal there
/// would fail the learned denoiser for everyone. Refused at fp32, the
/// run fails as it always did. [`FP16_REFUSALS`] tiles refused at fp16
/// in one run turn fp16 off (`off`) for every later tile, run, and
/// load. Each refusal is said in the log only. With `measured`, each
/// tile's first answer is kept there and the strict tests refuse
/// nothing.
struct Guard<'a> {
    off: &'a AtomicBool,
    /// Tiles refused at fp16 this run.
    refused: usize,
    measured: Option<&'a mut Vec<TileMeasure>>,
}

impl<'a> Guard<'a> {
    fn new(off: &'a AtomicBool, measured: Option<&'a mut Vec<TileMeasure>>) -> Self {
        Self {
            off,
            refused: 0,
            measured,
        }
    }

    /// `net`'s answer to a tile's `input`, of `shape`, `side` samples a
    /// side and `margin` of them margin, the core starting at `at` in
    /// the frame's samples, as `check` finds it.
    #[allow(clippy::too_many_arguments)]
    fn answer(
        &mut self,
        net: &mut dyn Answer,
        input: &[f32],
        shape: [usize; 4],
        (side, margin): (usize, usize),
        at: (isize, isize),
        check: impl Fn(&[f32]) -> Assessment,
    ) -> Result<Vec<f32>> {
        let fp16 = net.on_fp16() && !self.off.load(Ordering::Relaxed);
        let rgb = sized(net.answer(input, shape, !fp16)?, side)?;
        let assessment = check(&rgb);
        let strict = fp16 && self.measured.is_none();
        let why = assessment.refuses(&rgb, side, margin, strict);
        if let Some(measured) = self.measured.as_deref_mut() {
            measured.push(TileMeasure {
                at,
                fp16,
                assessment: assessment.clone(),
            });
        }
        let (x, y) = at;
        if !fp16 {
            return fp32_verdict(&assessment, rgb, (side, margin), at);
        }
        let Some(why) = why else {
            return Ok(rgb);
        };
        self.refused += 1;
        log::warn!("denoiser tile at ({x}, {y}) refused at fp16: {why}; running it again at fp32");
        if self.refused >= FP16_REFUSALS && !self.off.swap(true, Ordering::Relaxed) {
            log::warn!(
                "denoiser: {} tiles refused at fp16 in one run; fp32 for the rest of this session",
                self.refused
            );
            net.fp16_turned_off()?;
        }
        let again = sized(net.answer(input, shape, true)?, side)?;
        let assessment = check(&again);
        fp32_verdict(&assessment, again, (side, margin), at).inspect(|_| {
            log::info!("denoiser tile at ({x}, {y}) passes at fp32");
        })
    }
}

/// An fp32 answer `rgb` as the check always judged it: refused only
/// when [`Assessment::broken`], what the strict tests would say logged
/// at debug.
fn fp32_verdict(
    assessment: &Assessment,
    rgb: Vec<f32>,
    (side, margin): (usize, usize),
    (x, y): (isize, isize),
) -> Result<Vec<f32>> {
    if let Some(why) = assessment.broken() {
        log::warn!("denoiser tile at ({x}, {y}) refused at fp32: {why}");
        return Err(Error::Implausible(why.to_string()));
    }
    if log::log_enabled!(log::Level::Debug)
        && let Some(why) = assessment.strict(&rgb, side, margin)
    {
        log::debug!("denoiser tile at ({x}, {y}) at fp32 would be refused at fp16: {why}");
    }
    Ok(rgb)
}

/// An answer of three planes of `side`, or why it is not one.
fn sized(rgb: Vec<f32>, side: usize) -> Result<Vec<f32>> {
    if rgb.len() != 3 * side * side {
        return Err(Error::Shape(format!(
            "{} values for a {side}x{side} tile",
            rgb.len()
        )));
    }
    Ok(rgb)
}

/// [`Denoiser::run`]'s tiles of a 2x2 Bayer mosaic that reads RGGB at
/// `(dx, dy)`, each answered by `net` and checked ([`Guard`]).
#[allow(clippy::too_many_arguments)]
fn bayer_tiles(
    net: &mut dyn Answer,
    off: &AtomicBool,
    samples: &[f32],
    (width, height): (usize, usize),
    (dx, dy): (usize, usize),
    vst: &[Vst; 3],
    (tile, margin): (usize, usize),
    stop: &dyn Fn() -> bool,
    measured: Option<&mut Vec<TileMeasure>>,
) -> Result<Vec<f32>> {
    let mirror = Mirror { width, height };
    let mut out = vec![0.0f32; width * height * 3];
    // Tile origins in the RGGB frame: even there, so they start at an
    // R; the frame's origin is `(dx, dy)` in sample coordinates, and the
    // first tile starts one block before it to cover the samples on the
    // near side of the origin.
    let side = tile + 2 * margin;
    let half = side / 2;
    let mut guard = Guard::new(off, measured);
    let mut packed = vec![0.0f32; 4 * half * half];
    let mut ty = -2 * dy as isize;
    while ty < height as isize {
        let mut tx = -2 * dx as isize;
        while tx < width as isize {
            if stop() {
                return Err(Error::Stopped);
            }
            // The tile's input window, in sample coordinates.
            let y_in = ty + dy as isize - margin as isize;
            let x_in = tx + dx as isize - margin as isize;
            // Four planes, R, G, G and B, a row of one at a time.
            packed
                .par_chunks_exact_mut(half)
                .enumerate()
                .for_each(|(i, row)| {
                    let (plane, y) = (i / half, i % half);
                    let vst = &vst[[0, 1, 1, 2][plane]];
                    let sy = mirror.y(y_in + (2 * y + plane / 2) as isize);
                    for (x, to) in row.iter_mut().enumerate() {
                        let sx = mirror.x(x_in + (2 * x + plane % 2) as isize);
                        // The training data is what `normalize_levels`
                        // makes: nothing below black. A consumer that puts
                        // on noise of its own must not hand the network
                        // what it never saw.
                        *to = vst.forward(samples[sy * width + sx].max(0.0));
                    }
                });
            let at = (x_in + margin as isize, y_in + margin as isize);
            let rgb = guard.answer(
                net,
                &packed,
                [1, 4, half, half],
                (side, margin),
                at,
                |rgb| assess(&packed, rgb, side, margin),
            )?;
            // Write the tile's core: samples the margin does not cover.
            write_core(&mut out, width, &rgb, (side, margin), (x_in, y_in), vst);
            tx += tile as isize;
        }
        ty += tile as isize;
    }
    Ok(out)
}

/// [`Denoiser::run`]'s tiles of an X-Trans mosaic that reads as the
/// canonical pattern at `(dx, dy)`, each answered by `net` and checked
/// ([`Guard`]).
#[allow(clippy::too_many_arguments)]
fn xtrans_tiles(
    net: &mut dyn Answer,
    off: &AtomicBool,
    samples: &[f32],
    (width, height): (usize, usize),
    (dx, dy): (usize, usize),
    vst: &[Vst; 3],
    (tile, margin): (usize, usize),
    stop: &dyn Fn() -> bool,
    measured: Option<&mut Vec<TileMeasure>>,
) -> Result<Vec<f32>> {
    let side = tile + 2 * margin;
    let colors = canonical_colors();
    let (mirror_x, mirror_y) = (XMirror::new(width, dx), XMirror::new(height, dy));
    // Tile origins sit at the canonical phase, `(dx, dy)` and whole
    // tiles from it (a tile and the margin are whole periods), the
    // first at or before the frame's first sample.
    let first = |d: usize| if d == 0 { 0 } else { d as isize - 6 };
    let mut out = vec![0.0f32; width * height * 3];
    let mut guard = Guard::new(off, measured);
    let mut mosaic = vec![0.0f32; side * side];
    let mut oy = first(dy);
    while oy < height as isize {
        let mut ox = first(dx);
        while ox < width as isize {
            if stop() {
                return Err(Error::Stopped);
            }
            // The tile's input window, in sample coordinates: its
            // (0, 0) reads as the canonical pattern's.
            let y_in = oy - margin as isize;
            let x_in = ox - margin as isize;
            mosaic
                .par_chunks_exact_mut(side)
                .enumerate()
                .for_each(|(yy, to)| {
                    let sy = mirror_y.at(y_in + yy as isize);
                    let row = &colors[yy % 6];
                    for (xx, to) in to.iter_mut().enumerate() {
                        let sx = mirror_x.at(x_in + xx as isize);
                        // Nothing below black, as the Bayer side.
                        let v = samples[sy * width + sx].max(0.0);
                        *to = vst[row[xx % 6]].forward(v);
                    }
                });
            let input_at = |xx: usize, yy: usize| (mosaic[yy * side + xx], colors[yy % 6][xx % 6]);
            let ranges = ranges_by(side, input_at);
            let rgb = guard.answer(
                net,
                &mosaic,
                [1, 1, side, side],
                (side, margin),
                (ox, oy),
                |rgb| assess_by(rgb, side, margin, ranges, input_at),
            )?;
            write_core(&mut out, width, &rgb, (side, margin), (x_in, y_in), vst);
            ox += tile as isize;
        }
        oy += tile as isize;
    }
    Ok(out)
}

/// Write a tile's core, the samples its margin does not cover, into the
/// frame `out` of `width`, back from the stabilized space. `rgb` is the
/// tile's answer, whose first sample is the frame's at `(x_in, y_in)`;
/// what falls outside the frame is dropped.
fn write_core(
    out: &mut [f32],
    width: usize,
    rgb: &[f32],
    (side, margin): (usize, usize),
    (x_in, y_in): (isize, isize),
    vst: &[Vst; 3],
) {
    let height = out.len() / (3 * width);
    // The core within the frame, along one axis, in the frame's samples.
    let within = |start: isize, n: usize| {
        let clamp = |i: isize| i.clamp(0, n as isize) as usize;
        clamp(start + margin as isize)..clamp(start + (side - margin) as isize)
    };
    let (xs, ys) = (within(x_in, width), within(y_in, height));
    out[ys.start * width * 3..ys.end * width * 3]
        .par_chunks_exact_mut(width * 3)
        .zip(ys)
        .for_each(|(row, sy)| {
            let yy = (sy as isize - y_in) as usize;
            let from = yy * side + (xs.start as isize - x_in) as usize;
            for (i, to) in row[xs.start * 3..xs.end * 3]
                .as_chunks_mut::<3>()
                .0
                .iter_mut()
                .enumerate()
            {
                for c in 0..3 {
                    to[c] = vst[c].inverse_clean(rgb[c * side * side + from + i]);
                }
            }
        });
}

/// Warm a denoiser's session `s` up on zeros: a whole tile of `side`
/// (in its input's units) where `whole`, else a small one.
fn warm(s: &mut ort::session::Session, side: usize, whole: bool) -> ort::Result<()> {
    let input = s.inputs().first().map(|i| i.name().to_string());
    if input.as_deref().and_then(Takes::of_input) == Some(Takes::XTrans) {
        let warm = if whole { side } else { XTRANS_STEP };
        let zeros = Tensor::from_array(([1usize, 1, warm, warm], vec![0.0f32; warm * warm]))?;
        s.run(ort::inputs!["mosaic" => zeros])?;
    } else {
        let warm = if whole { side } else { 32 };
        let zeros = Tensor::from_array(([1usize, 4, warm, warm], vec![0.0f32; 4 * warm * warm]))?;
        s.run(ort::inputs!["packed" => zeros])?;
    }
    Ok(())
}

/// What the checks find of a tile's answer ([`assess_by`]).
/// `packed` is the tile's input, four planes of `side / 2` square;
/// `rgb` its answer, three planes of `side`.
fn assess(packed: &[f32], rgb: &[f32], side: usize, margin: usize) -> Assessment {
    let half = side / 2;
    let plane = |p: usize| &packed[p * half * half..(p + 1) * half * half];
    let (r, g1, g2, b) = (
        range(plane(0)),
        range(plane(1)),
        range(plane(2)),
        range(plane(3)),
    );
    let ranges = [r, (g1.0.min(g2.0), g1.1.max(g2.1)), b];
    assess_by(rgb, side, margin, ranges, |xx, yy| {
        let (c, plane) = match (yy & 1, xx & 1) {
            (0, 0) => (0, 0),
            (0, _) => (1, 1),
            (_, 0) => (1, 2),
            _ => (2, 3),
        };
        (packed[plane * half * half + (yy / 2) * half + xx / 2], c)
    })
}

/// The least and greatest of `values`, `(inf, -inf)` for none.
fn range(values: &[f32]) -> (f32, f32) {
    let (lo, hi, _) = extremes(values);
    (lo, hi)
}

/// The least and greatest of `values`, and a sum that is zero only if
/// every one is finite (`0 v` is not for one that is not): in eight
/// lanes, so it runs at the speed of memory, not of one long chain of
/// dependent additions.
fn extremes(values: &[f32]) -> (f32, f32, f32) {
    let (mut lo, mut hi, mut finite) = ([f32::INFINITY; 8], [f32::NEG_INFINITY; 8], [0.0f32; 8]);
    let (chunks, rest) = values.as_chunks::<8>();
    for chunk in chunks {
        for i in 0..8 {
            lo[i] = lo[i].min(chunk[i]);
            hi[i] = hi[i].max(chunk[i]);
            finite[i] += 0.0 * chunk[i];
        }
    }
    for (i, &v) in rest.iter().enumerate() {
        lo[i] = lo[i].min(v);
        hi[i] = hi[i].max(v);
        finite[i] += 0.0 * v;
    }
    (
        lo.into_iter().fold(f32::INFINITY, f32::min),
        hi.into_iter().fold(f32::NEG_INFINITY, f32::max),
        finite.into_iter().sum(),
    )
}

/// Each channel's input over a whole tile of any layout, margins in:
/// `input_at(x, y)` as [`assess_by`] reads it.
fn ranges_by(side: usize, input_at: impl Fn(usize, usize) -> (f32, usize)) -> [(f32, f32); 3] {
    let mut ranges = [(f32::INFINITY, f32::NEG_INFINITY); 3];
    for yy in 0..side {
        for xx in 0..side {
            let (v, c) = input_at(xx, yy);
            ranges[c] = (ranges[c].0.min(v), ranges[c].1.max(v));
        }
    }
    ranges
}

/// What the checks find of one tile's answer, read over the core,
/// every channel ([`assess_by`]). Two verdicts:
///
/// - [`Assessment::broken`], at any precision, as the check always
///   was: a value that is not finite, or a core whose samples (each
///   against its own color's channel) sit further from the input on
///   average than any denoiser moves them ([`PLAUSIBLE`]);
/// - [`Assessment::strict`], for an fp16 answer only, where a refusal
///   costs one run at fp32 and a wrong answer shows as runs of black
///   and white: a value outside the tile's input range, widened by
///   [`RANGE_OVER`] and [`RANGE_SHARE`] of its span; more than
///   [`FAR_SHARE`] of the core's samples far ([`FAR`]) from their
///   input; [`FAR_RUN`] far in a row or in a column; or a window of
///   [`BLOCK`] square more than [`BLOCK_SHARE`] far.
///
/// The figures are each strict test's worst against its limit, 1 at
/// the limit, for the log and for measuring the limits on real answers
/// ([`Denoiser::measure`]).
#[derive(Debug, Clone, PartialEq)]
pub struct Assessment {
    broken: Option<String>,
    /// Each channel's furthest value past the tile's input range (every
    /// channel's), as a share of what [`RANGE_OVER`] and
    /// [`RANGE_SHARE`] allow; 0 within it.
    pub over: [f32; 3],
    /// Each channel's input over the whole tile, and how far its answer
    /// goes under the least and over the greatest of every channel's (0
    /// within).
    pub input: [(f32, f32); 3],
    pub under: [f32; 3],
    pub past: [f32; 3],
    /// Each channel's share of far samples (of its own color's) against
    /// [`FAR_SHARE`].
    pub far: [f32; 3],
    /// The whole core's share of far samples against [`FAR_SHARE`].
    pub far_all: f32,
    /// The longest run of far samples in a row against [`FAR_RUN`].
    pub run: f32,
    /// The longest run of far samples in a column against [`FAR_RUN`].
    pub column: f32,
    /// The most far share of any window of [`BLOCK`] square (at steps
    /// of half of it) against [`BLOCK_SHARE`].
    pub block: f32,
    bounds: [(f32, f32); 3],
    /// The longest run in a row and in a column: its length and where
    /// it starts; the window with the most far samples: its share and
    /// where it starts.
    longest: (usize, usize, usize),
    tallest: (usize, usize, usize),
    densest: (f32, usize, usize),
    far_n: usize,
    n: usize,
}

impl Assessment {
    fn of_broken(why: String) -> Self {
        Self {
            broken: Some(why),
            over: [0.0; 3],
            input: [(0.0, 0.0); 3],
            under: [0.0; 3],
            past: [0.0; 3],
            far: [0.0; 3],
            far_all: 0.0,
            run: 0.0,
            column: 0.0,
            block: 0.0,
            bounds: [(f32::NEG_INFINITY, f32::INFINITY); 3],
            longest: (0, 0, 0),
            tallest: (0, 0, 0),
            densest: (0.0, 0, 0),
            far_n: 0,
            n: 0,
        }
    }

    /// Why the answer cannot be right at any precision, if it cannot.
    pub fn broken(&self) -> Option<&str> {
        self.broken.as_deref()
    }

    /// Why an fp16 answer is refused by the strict tests, if it is; the
    /// answer `rgb` of `side` and `margin` is read again for what the
    /// log says of values out of range.
    fn strict(&self, rgb: &[f32], side: usize, margin: usize) -> Option<String> {
        if self.over.iter().any(|&o| o > 1.0) {
            return Some(out_of_range(rgb, side, margin, &self.bounds));
        }
        if self.far_all > 1.0 {
            return Some(format!(
                "{} of {} samples far from their input",
                self.far_n, self.n
            ));
        }
        if self.run >= 1.0 {
            let (len, xx, yy) = self.longest;
            return Some(format!(
                "{len} samples in a row far from their input from ({xx}, {yy})"
            ));
        }
        if self.column >= 1.0 {
            let (len, xx, yy) = self.tallest;
            return Some(format!(
                "{len} samples in a column far from their input from ({xx}, {yy})"
            ));
        }
        if self.block > 1.0 {
            let (share, xx, yy) = self.densest;
            return Some(format!(
                "{:.0} percent of the {BLOCK}x{BLOCK} samples from ({xx}, {yy}) far from their input",
                100.0 * share
            ));
        }
        None
    }

    /// Why an answer at fp16 (`fp16`) or fp32 is refused, if it is: the
    /// strict tests decide only an fp16 one.
    fn refuses(&self, rgb: &[f32], side: usize, margin: usize, fp16: bool) -> Option<String> {
        match &self.broken {
            Some(why) => Some(why.clone()),
            None if fp16 => self.strict(rgb, side, margin),
            None => None,
        }
    }
}

/// One tile's [`Assessment`] as [`Denoiser::measure`] keeps it: where
/// its core starts in the frame's samples, and whether the answer was
/// the session's fp16 one.
#[derive(Debug, Clone, PartialEq)]
pub struct TileMeasure {
    pub at: (isize, isize),
    pub fp16: bool,
    pub assessment: Assessment,
}

/// What the checks find of a tile's answer, for any layout:
/// `input_at(x, y)` is the tile's stabilized input at a sample and the
/// color it is, `ranges` each channel's least and greatest input over
/// the whole tile, margins in (what the core's answer is drawn from).
/// One pass over each plane of the core and one over the core's
/// samples; nothing allocated a sample, two counters a tile (a column's
/// run, a cell's far samples).
fn assess_by(
    rgb: &[f32],
    side: usize,
    margin: usize,
    ranges: [(f32, f32); 3],
    input_at: impl Fn(usize, usize) -> (f32, usize),
) -> Assessment {
    // The tile's input over every channel: a channel the network
    // rebuilds where it was not sampled, or past its clip, follows the
    // others, so its own samples do not bound it; the brightest channel
    // does ([`RANGE_OVER`]).
    let span: [f32; 3] = std::array::from_fn(|c| (ranges[c].1 - ranges[c].0).max(0.0));
    let (lo_all, hi_all) = ranges
        .iter()
        .fold((f32::INFINITY, f32::NEG_INFINITY), |(lo, hi), &(l, h)| {
            (lo.min(l), hi.max(h))
        });
    let allowed = RANGE_OVER + RANGE_SHARE * (hi_all - lo_all).max(SPAN_FLOOR * hi_all);
    let bounds = match lo_all <= hi_all {
        true => [(lo_all - allowed, hi_all + allowed); 3],
        false => [(f32::NEG_INFINITY, f32::INFINITY); 3],
    };
    let plane = side * side;
    let core = margin..side - margin;
    // Each plane's core: its least and greatest, and whether every value
    // is finite.
    let (mut over, mut under, mut past) = ([0.0f32; 3], [0.0f32; 3], [0.0f32; 3]);
    for k in 0..3 {
        let (mut lo, mut hi, mut finite) = (f32::INFINITY, f32::NEG_INFINITY, 0.0f32);
        for yy in core.clone() {
            let row = &rgb[k * plane + yy * side + margin..k * plane + yy * side + side - margin];
            let (l, h, f) = extremes(row);
            (lo, hi, finite) = (lo.min(l), hi.max(h), finite + f);
        }
        if finite != 0.0 {
            let mut at = core
                .clone()
                .flat_map(|yy| core.clone().map(move |xx| (xx, yy)));
            let (xx, yy) = at
                .find(|&(xx, yy)| !rgb[k * plane + yy * side + xx].is_finite())
                .expect("a value not finite");
            let v = rgb[k * plane + yy * side + xx];
            return Assessment::of_broken(format!("a value of {v} in channel {k} at ({xx}, {yy})"));
        }
        if lo_all <= hi_all {
            under[k] = (lo_all - lo).max(0.0);
            past[k] = (hi - hi_all).max(0.0);
            over[k] = under[k].max(past[k]) / allowed;
        }
    }
    let far: [f32; 3] = std::array::from_fn(|c| FAR + PLAUSIBLE_RANGE * span[c]);
    let mut sum = 0.0f64;
    let (mut n, mut n_c, mut far_c) = (0usize, [0usize; 3], [0usize; 3]);
    let (mut core_lo, mut core_hi) = (f32::INFINITY, f32::NEG_INFINITY);
    let (mut far_n, mut longest, mut tallest) = (0usize, (0usize, 0, 0), (0usize, 0, 0));
    // Far samples by cell of half a window, a window being four cells.
    let width = core.len();
    let cells = width.div_ceil(CELL);
    let mut column = vec![0u32; width];
    let mut cell_far = vec![0u32; cells * cells];
    for yy in core.clone() {
        let mut run = 0usize;
        let cell_row = (yy - margin) / CELL * cells;
        for xx in core.clone() {
            let i = xx - margin;
            let (input, c) = input_at(xx, yy);
            let d = (rgb[c * plane + yy * side + xx] - input).abs();
            sum += d as f64;
            n += 1;
            n_c[c] += 1;
            core_lo = core_lo.min(input);
            core_hi = core_hi.max(input);
            if d > far[c] {
                far_n += 1;
                far_c[c] += 1;
                run += 1;
                if run > longest.0 {
                    longest = (run, xx + 1 - run, yy);
                }
                column[i] += 1;
                if column[i] as usize > tallest.0 {
                    tallest = (column[i] as usize, xx, yy + 1 - column[i] as usize);
                }
                cell_far[cell_row + i / CELL] += 1;
            } else {
                run = 0;
                column[i] = 0;
            }
        }
    }
    // Each window of four cells, at steps of a cell, against its own
    // count of samples (a cell at the core's edge may be short).
    let cell_n = |c: usize| CELL.min(width - c * CELL) as f32;
    let windows = cells.saturating_sub(1).max(1);
    let mut densest = (0.0f32, 0usize, 0usize);
    for cy in 0..windows {
        let ys = cy..(cy + 2).min(cells);
        for cx in 0..windows {
            let xs = cx..(cx + 2).min(cells);
            let far: u32 = ys
                .clone()
                .flat_map(|y| xs.clone().map(move |x| y * cells + x))
                .map(|c| cell_far[c])
                .sum();
            let samples = xs.clone().map(cell_n).sum::<f32>() * ys.clone().map(cell_n).sum::<f32>();
            let share = far as f32 / samples;
            if share > densest.0 {
                densest = (share, margin + cx * CELL, margin + cy * CELL);
            }
        }
    }
    let mean = sum / n.max(1) as f64;
    let bound = PLAUSIBLE as f64 + PLAUSIBLE_RANGE as f64 * (core_hi - core_lo).max(0.0) as f64;
    let broken = (mean > bound).then(|| {
        format!("a tile whose answer sits {mean:.1} stabilized units from its input on average")
    });
    let share = |f: usize, n: usize| (f as f64 / (FAR_SHARE * n.max(1) as f64)) as f32;
    Assessment {
        broken,
        over,
        input: ranges,
        under,
        past,
        far: std::array::from_fn(|c| share(far_c[c], n_c[c])),
        far_all: share(far_n, n),
        run: longest.0 as f32 / FAR_RUN as f32,
        column: tallest.0 as f32 / FAR_RUN as f32,
        block: densest.0 / BLOCK_SHARE,
        bounds,
        longest,
        tallest,
        densest,
        far_n,
        n,
    }
}

/// What the log says of a core with values outside `bounds`: how many,
/// and the one furthest out, against its channel's bound.
fn out_of_range(rgb: &[f32], side: usize, margin: usize, bounds: &[(f32, f32); 3]) -> String {
    let plane = side * side;
    let core = margin..side - margin;
    let mut outside = 0usize;
    // By how much, the value, its channel and place.
    let mut worst = (0.0f32, 0.0f32, 0usize, 0usize, 0usize);
    for (k, &(floor, ceiling)) in bounds.iter().enumerate() {
        for yy in core.clone() {
            for xx in core.clone() {
                let v = rgb[k * plane + yy * side + xx];
                let past = (floor - v).max(v - ceiling);
                if past > 0.0 {
                    outside += 1;
                    if past > worst.0 {
                        worst = (past, v, k, xx, yy);
                    }
                }
            }
        }
    }
    let (_, v, k, xx, yy) = worst;
    let n = core.len() * core.len();
    format!(
        "{outside} of {} values out of range, the worst {v:.1} in channel {k} at ({xx}, {yy}) \
         against {:.1} to {:.1}",
        3 * n,
        bounds[k].0,
        bounds[k].1
    )
}

/// The offset within the 2x2 block at which `pattern` reads RGGB.
pub fn rggb_offset(pattern: &CfaPattern) -> Option<(usize, usize)> {
    let rggb = CfaPattern::rggb();
    (0..2)
        .flat_map(|dy| (0..2).map(move |dx| (dx, dy)))
        .find(|&(dx, dy)| pattern.shifted(dx, dy) == rggb)
}

/// What the network a session holds takes, by its input's name.
fn takes_of(loaded: &Loaded) -> Result<Takes> {
    let Some(input) = loaded.session.inputs().first().map(|i| i.name()) else {
        return Err(Error::Shape("a network with no input".to_string()));
    };
    Takes::of_input(input).ok_or_else(|| {
        Error::Shape(format!(
            "a network whose input is {input}, neither packed nor mosaic"
        ))
    })
}

/// The offset within the 6x6 period at which `pattern` reads as
/// `CfaPattern::xtrans()` from its top left: the first of the two (the
/// pattern is itself again three across and three down).
pub fn xtrans_offset(pattern: &CfaPattern) -> Option<(usize, usize)> {
    let canonical = CfaPattern::xtrans();
    (0..6)
        .flat_map(|dy| (0..6).map(move |dx| (dx, dy)))
        .find(|&(dx, dy)| pattern.shifted(dx, dy) == canonical)
}

/// The canonical X-Trans pattern's colors, R 0, G 1, B 2, by row.
fn canonical_colors() -> [[usize; 6]; 6] {
    let canonical = CfaPattern::xtrans();
    std::array::from_fn(|y| {
        std::array::from_fn(|x| {
            canonical
                .color_at(y, x)
                .rgb_index()
                .expect("X-Trans is red, green and blue")
        })
    })
}

/// Reflection that keeps the X-Trans phase along one axis of `n`
/// samples whose canonical origin is at `offset`: about the samples
/// nearest each edge whose canonical coordinate is 1 mod 3, the axes
/// the pattern is symmetric about (its columns and rows 1 and 4), so a
/// sample mirrored in reads the color the pattern has where it was
/// asked for. A frame narrower than the margin folds back and forth
/// between the two axes. Needs `n` of 6 at least.
struct XMirror {
    n: isize,
    lo: isize,
    hi: isize,
}

impl XMirror {
    fn new(n: usize, offset: usize) -> Self {
        let n = n as isize;
        let lo = ((offset + 1) % 3) as isize;
        let hi = n - 1 - (n - 1 - lo).rem_euclid(3);
        Self { n, lo, hi }
    }

    fn at(&self, i: isize) -> usize {
        if (0..self.n).contains(&i) {
            return i as usize;
        }
        let span = self.hi - self.lo;
        let mut j = (i - self.lo).rem_euclid(2 * span);
        if j > span {
            j = 2 * span - j;
        }
        (self.lo + j) as usize
    }
}

/// Reflection about the edge samples, which keeps the Bayer phase:
/// `-1` reads `1`, `n` reads `n - 2`.
struct Mirror {
    width: usize,
    height: usize,
}

impl Mirror {
    fn fold(i: isize, n: usize) -> usize {
        let period = 2 * (n as isize - 1);
        let mut i = i.rem_euclid(period);
        if i >= n as isize {
            i = period - i;
        }
        i as usize
    }

    fn x(&self, i: isize) -> usize {
        Self::fold(i, self.width)
    }

    fn y(&self, i: isize) -> usize {
        Self::fold(i, self.height)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use greycard_core::raw::CfaColor;

    /// Short of a whole tile, a load opens the NPU alone, the CPU not
    /// after it, or WebGPU without the NPU, so neither runs the race;
    /// with the room it leaves nothing unopened.
    #[test]
    fn a_load_short_of_the_card_opens_one_side_of_the_race() {
        use Provider::{Cpu, Npu, WebGpu};
        let given = [Npu, WebGpu, Cpu];
        assert_eq!(CardLoad::AsGiven.skips(&given), []);
        assert_eq!(CardLoad::Without.skips(&given), [WebGpu, Cpu]);
        assert_eq!(CardLoad::Small.skips(&given), [Npu]);
    }

    /// The nine pairs at `from_store`, the load every caller passes: any tier asked
    /// is refused while any tier is on the off-card record for this
    /// card; with nothing there, the load goes on (to its own error
    /// here: the store holds no files).
    #[test]
    fn every_tier_asked_is_refused_while_any_is_off_the_card() {
        use crate::registry::{DENOISE_BALANCED, DENOISE_BEST, DENOISE_FAST};
        let tiers = [&DENOISE_FAST, &DENOISE_BALANCED, &DENOISE_BEST];
        let _flag = runtime::flag_lock();
        runtime::set_test_here(Some(("Test GPU|Vulkan|1.2.3", "b")));
        for recorded in tiers {
            let root = std::env::temp_dir().join(format!(
                "greycard-denoise-off-{}-{}",
                recorded.id,
                std::process::id()
            ));
            greycard_core::testing::remove_dir_retry(&root);
            let store = Store::at(&root);
            // The real load, its own gate: the card named for this
            // thread, as a launch would name its own.
            let load = |asked: &Model| Denoiser::from_store(&store, asked, &[Provider::Cpu]);
            for asked in tiers {
                assert!(
                    matches!(load(asked), Err(Error::Missing(_))),
                    "nothing on record"
                );
            }
            runtime::Held::new().put_off(&[runtime::OnCard::new(
                &root,
                recorded.id,
                recorded.files[0].sha256,
                "Test GPU|Vulkan|1.2.3",
                "b",
            )]);
            for asked in tiers {
                assert!(
                    matches!(load(asked), Err(Error::OffCard)),
                    "{} asked, {} on record",
                    asked.id,
                    recorded.id
                );
            }
            runtime::forget_off_card(&root, &[]);
            greycard_core::testing::remove_dir_retry(&root);
        }
        runtime::set_test_here(None);
    }

    /// A model file named by path is refused as a tier is while any
    /// tier is on the record for this card; with nothing there, or no
    /// store, the load goes on (to its own error here: no such file).
    #[test]
    fn a_model_named_by_path_is_refused_while_a_tier_is_off_the_card() {
        use crate::registry::DENOISE_FAST;
        let _flag = runtime::flag_lock();
        runtime::set_test_here(Some(("Test GPU|Vulkan|1.2.3", "b")));
        let root =
            std::env::temp_dir().join(format!("greycard-denoise-off-path-{}", std::process::id()));
        greycard_core::testing::remove_dir_retry(&root);
        let store = Store::at(&root);
        let file = root.join("not-there.onnx");
        let load = |store| Denoiser::from_path(store, &file, &[Provider::Cpu]);
        let not_refused = |r: Result<Denoiser>| r.is_err_and(|e| !matches!(e, Error::OffCard));
        assert!(not_refused(load(Some(&store))), "nothing on record");
        runtime::Held::new().put_off(&[runtime::OnCard::new(
            &root,
            DENOISE_FAST.id,
            DENOISE_FAST.files[0].sha256,
            "Test GPU|Vulkan|1.2.3",
            "b",
        )]);
        assert!(matches!(load(Some(&store)), Err(Error::OffCard)));
        assert!(not_refused(load(None)), "no store, no record");
        runtime::forget_off_card(&root, &[]);
        assert!(not_refused(load(Some(&store))), "after Try again");
        greycard_core::testing::remove_dir_retry(&root);
        runtime::set_test_here(None);
    }

    #[test]
    fn the_default_tiling_gives_the_fixed_side() {
        assert_eq!(Tiling::default().packed_side(), FIXED_SIDE);
        assert_eq!(FIXED_SIDE, 608);
        let small = Tiling {
            tile: 512,
            ..Default::default()
        };
        assert_eq!(small.packed_side(), 352);
        // An odd tile is cut even, as `run` cuts it.
        let odd = Tiling {
            tile: 513,
            margin: 7,
        };
        assert_eq!(odd.packed_side(), (512 + 12) / 2);
    }

    const GIB: u64 = 1 << 30;

    use runtime::AdapterKind::{AppleSilicon, Card, Integrated};

    fn webgpu(
        adapter: Option<runtime::AdapterKind>,
        card: Option<u64>,
        machine: Option<u64>,
    ) -> usize {
        choose_tile(Provider::WebGpu, adapter, Tier::Best, card, machine, None).0
    }

    #[test]
    fn a_discrete_card_under_six_gib_gets_the_small_tile() {
        let d = Some(Card);
        assert_eq!(webgpu(d, Some(4 * GIB), None), SMALL_TILE);
        assert_eq!(webgpu(d, Some(CARD_FROM - 1), None), SMALL_TILE);
        assert_eq!(webgpu(d, Some(CARD_FROM), None), DEFAULT_TILE);
        assert_eq!(webgpu(d, Some(6 * GIB), None), DEFAULT_TILE);
        assert_eq!(webgpu(d, Some(16 * GIB), Some(8 * GIB)), DEFAULT_TILE);
        // A card's memory not known keeps the tile it always had, and
        // so does an adapter of no known type.
        assert_eq!(webgpu(d, None, Some(8 * GIB)), DEFAULT_TILE);
        assert_eq!(webgpu(None, None, None), DEFAULT_TILE);
        assert_eq!(webgpu(None, Some(4 * GIB), None), SMALL_TILE);
        let (_, why) = choose_tile(Provider::WebGpu, d, Tier::Best, Some(4 * GIB), None, None);
        assert_eq!(why, "the card's 4.0 GiB");
        let (_, why) = choose_tile(Provider::WebGpu, d, Tier::Best, None, None, None);
        assert_eq!(why, "the card's memory not known");
    }

    #[test]
    fn unified_memory_under_sixteen_gb_gets_the_small_tile() {
        let u = Some(AppleSilicon);
        // The machine's memory decides, not the share the driver sets
        // aside for the integrated GPU.
        assert_eq!(webgpu(u, Some(GIB), Some(8 * GIB)), SMALL_TILE);
        assert_eq!(webgpu(u, None, Some(UNIFIED_FROM - 1)), SMALL_TILE);
        assert_eq!(webgpu(u, None, Some(UNIFIED_FROM)), DEFAULT_TILE);
        assert_eq!(webgpu(u, Some(GIB), Some(16 * GIB)), DEFAULT_TILE);
        assert_eq!(webgpu(u, Some(GIB), None), DEFAULT_TILE);
        let (_, why) = choose_tile(Provider::WebGpu, u, Tier::Best, None, Some(16 * GIB), None);
        assert_eq!(why, "16 GiB unified");
    }

    /// An integrated GPU that is not Apple silicon runs each tier no
    /// larger than its watchdog's tile, whatever the machine's memory;
    /// a card and Apple silicon keep the memory's choice at every tier.
    #[test]
    fn an_integrated_gpu_gets_each_tiers_watchdog_tile() {
        let tile = |adapter, tier, card, machine| {
            choose_tile(Provider::WebGpu, adapter, tier, card, machine, None).0
        };
        let i = Some(Integrated);
        for machine in [Some(32 * GIB), Some(UNIFIED_FROM), None] {
            assert_eq!(tile(i, Tier::Fast, Some(GIB), machine), 512);
            assert_eq!(tile(i, Tier::Balanced, Some(GIB), machine), 512);
            assert_eq!(tile(i, Tier::Best, Some(GIB), machine), 384);
        }
        // Short of memory too: the smaller of the two.
        assert_eq!(tile(i, Tier::Fast, None, Some(8 * GIB)), SMALL_TILE);
        assert_eq!(tile(i, Tier::Best, None, Some(8 * GIB)), 384);
        for tier in [Tier::Fast, Tier::Balanced, Tier::Best] {
            assert_eq!(tile(Some(Card), tier, Some(16 * GIB), None), DEFAULT_TILE);
            assert_eq!(tile(Some(Card), tier, Some(4 * GIB), None), SMALL_TILE);
            assert_eq!(
                tile(Some(AppleSilicon), tier, None, Some(16 * GIB)),
                DEFAULT_TILE
            );
            assert_eq!(
                tile(Some(AppleSilicon), tier, None, Some(8 * GIB)),
                SMALL_TILE
            );
            assert_eq!(tile(None, tier, None, None), DEFAULT_TILE);
            // Only WebGPU's tile is chosen, on an integrated GPU too.
            assert_eq!(
                choose_tile(Provider::Cpu, i, tier, None, Some(32 * GIB), None).0,
                DEFAULT_TILE
            );
        }
        let (_, why) = choose_tile(
            Provider::WebGpu,
            i,
            Tier::Balanced,
            None,
            Some(26 * GIB),
            None,
        );
        assert_eq!(why, "26 GiB unified, integrated: the balanced tier's tile");
        // The variable still wins.
        let (tile, why) = choose_tile(
            Provider::WebGpu,
            i,
            Tier::Best,
            None,
            Some(26 * GIB),
            Some("1024"),
        );
        assert_eq!((tile, why.as_str()), (1024, "GREYCARD_DENOISE_TILE=1024"));
        let (tile, why) = choose_tile(Provider::WebGpu, i, Tier::Best, None, None, Some("x"));
        assert_eq!(tile, 384);
        assert!(why.ends_with("GREYCARD_DENOISE_TILE=x not a tile"), "{why}");
    }

    /// The registry's tiers, Bayer and X-Trans, are read as their tier;
    /// anything else as the costliest.
    #[test]
    fn a_model_is_read_as_its_tier() {
        use crate::registry as r;
        assert_eq!(Tier::of(&r::DENOISE_FAST), Tier::Fast);
        assert_eq!(Tier::of(&r::DENOISE_BALANCED), Tier::Balanced);
        assert_eq!(Tier::of(&r::DENOISE_BEST), Tier::Best);
        assert_eq!(Tier::of(&r::DENOISE_XTRANS_FAST), Tier::Fast);
        assert_eq!(Tier::of(&r::DENOISE_XTRANS_BALANCED), Tier::Balanced);
        assert_eq!(Tier::of(&r::DENOISE_XTRANS_BEST), Tier::Best);
        assert_eq!(Tier::of(&r::DEPTH), Tier::Best);
    }

    #[test]
    fn only_webgpu_has_its_tile_chosen() {
        for p in [Provider::Cpu, Provider::Cuda, Provider::CoreMl] {
            assert_eq!(
                choose_tile(
                    p,
                    Some(Card),
                    Tier::Best,
                    Some(2 * GIB),
                    Some(4 * GIB),
                    None
                )
                .0,
                DEFAULT_TILE,
                "{p:?}"
            );
        }
        // The NPU's session is compiled for its tile alone.
        let npu = choose_tile(Provider::Npu, None, Tier::Best, None, Some(4 * GIB), None);
        assert_eq!(npu.0, NPU_TILE);
    }

    #[test]
    fn the_environment_overrides_the_choice_but_not_core_ml() {
        let env = |p, v| choose_tile(p, Some(Card), Tier::Best, Some(4 * GIB), None, Some(v));
        assert_eq!(
            env(Provider::WebGpu, "1024"),
            (1024, "GREYCARD_DENOISE_TILE=1024".to_string())
        );
        assert_eq!(env(Provider::Cpu, "768").0, 768);
        assert_eq!(env(Provider::Cuda, "768").0, 768);
        assert_eq!(env(Provider::WebGpu, " 512 ").0, 512);
        assert_eq!(env(Provider::CoreMl, "512").0, DEFAULT_TILE);
        assert_eq!(env(Provider::Npu, "1024").0, NPU_TILE);
        // What is not a tile is said and passed over.
        for v in ["", "0", "big", "-512"] {
            let (tile, why) = env(Provider::WebGpu, v);
            assert_eq!(tile, SMALL_TILE, "{v:?}");
            assert!(why.ends_with("not a tile"), "{why}");
        }
    }

    #[test]
    fn core_ml_takes_the_fp16_file_unless_refused_or_failed() {
        let file = crate::registry::core_ml_file(&crate::registry::DENOISE_BEST).unwrap();
        let path = PathBuf::from("/store/best/denoise-v20-fp16.onnx");
        let both = format!("own+{}", file.sha256);
        let plan = |fp16: Option<(&crate::registry::File, PathBuf)>, offered, failed: bool| {
            let mut asked = None;
            let out = core_ml_plan("own", fp16, offered, |h| {
                asked = Some(h.to_string());
                failed
            });
            (out, asked)
        };
        // Here, offered, never failed: the fp16 file, under both hashes,
        // the record asked under both.
        assert_eq!(
            plan(Some((file, path.clone())), true, false),
            ((Some(path.clone()), both.clone()), Some(both.clone()))
        );
        // Failed on record: the tier's own file, under its own hash.
        assert_eq!(
            plan(Some((file, path.clone())), true, true),
            ((None, "own".into()), Some(both))
        );
        // Not offered (no Core ML, or the variable set), or not here:
        // the tier's own, and the record not asked.
        assert_eq!(
            plan(Some((file, path)), false, false),
            ((None, "own".into()), None)
        );
        assert_eq!(plan(None, true, false), ((None, "own".into()), None));
    }

    #[test]
    fn the_fp32_variable_is_on_unless_empty_or_zero() {
        assert!(!fp32_wanted(None));
        assert!(!fp32_wanted(Some("")));
        assert!(!fp32_wanted(Some("0")));
        assert!(fp32_wanted(Some("1")));
        assert!(fp32_wanted(Some("yes")));
    }

    /// Why an fp16 answer is refused, if it is: by either verdict.
    fn implausible(packed: &[f32], rgb: &[f32], side: usize, margin: usize) -> Option<String> {
        assess(packed, rgb, side, margin).refuses(rgb, side, margin, true)
    }

    /// [`implausible`] for any layout.
    fn implausible_by(
        rgb: &[f32],
        side: usize,
        margin: usize,
        input_at: impl Fn(usize, usize) -> (f32, usize) + Copy,
    ) -> Option<String> {
        assess_by(rgb, side, margin, ranges_by(side, input_at), input_at)
            .refuses(rgb, side, margin, true)
    }

    #[test]
    fn mirror_keeps_the_phase() {
        let m = Mirror {
            width: 6,
            height: 5,
        };
        assert_eq!(m.x(-1), 1);
        assert_eq!(m.x(-3), 3);
        assert_eq!(m.x(6), 4);
        assert_eq!(m.x(7), 3);
        assert_eq!(m.y(5), 3);
        for i in -8..12 {
            assert_eq!(m.x(i) % 2, i.rem_euclid(2) as usize, "{i}");
        }
    }

    /// At every phase, along both axes, on frames from the pattern's
    /// own size up, a sample mirrored in reads the color the pattern
    /// has where it was asked for, and one inside reads itself.
    #[test]
    fn the_xtrans_mirror_keeps_the_phase() {
        let canonical = CfaPattern::xtrans();
        for dy in 0..6 {
            for dx in 0..6 {
                let pattern = canonical.shifted(dx, dy);
                let (ox, oy) = xtrans_offset(&pattern).expect("a shift of X-Trans");
                assert_eq!(pattern.shifted(ox, oy), canonical);
                for (w, h) in [(6, 6), (7, 9), (13, 8), (41, 37)] {
                    let (mx, my) = (XMirror::new(w, ox), XMirror::new(h, oy));
                    for y in -100..h as isize + 100 {
                        for x in -100..w as isize + 100 {
                            let (sx, sy) = (mx.at(x), my.at(y));
                            assert!(sx < w && sy < h);
                            if (0..w as isize).contains(&x) && (0..h as isize).contains(&y) {
                                assert_eq!((sx, sy), (x as usize, y as usize));
                            }
                            // The color the pattern has at (x, y), had
                            // the frame gone on.
                            let want = pattern
                                .color_at(y.rem_euclid(6) as usize, x.rem_euclid(6) as usize);
                            assert_eq!(
                                pattern.color_at(sy, sx),
                                want,
                                "shift ({dx}, {dy}), {w}x{h}, ({x}, {y})"
                            );
                        }
                    }
                }
            }
        }
        assert_eq!(xtrans_offset(&CfaPattern::rggb()), None);
    }

    #[test]
    fn xtrans_tiles_are_whole_steps_at_the_phase() {
        assert_eq!(Tiling::default().xtrans(), (1008, 96));
        assert_eq!(Tiling::default().input_side(Takes::XTrans), 1200);
        assert_eq!(Tiling::default().input_side(Takes::Bayer), FIXED_SIDE);
        let small = Tiling {
            tile: SMALL_TILE,
            ..Default::default()
        };
        assert_eq!(small.input_side(Takes::XTrans), 720);
        for tile in [1, 24, 25, 100, 256, 384, 512, 777, 1024, 1536] {
            for margin in [0, 2, 7, 24, 25, 96] {
                let (t, m) = Tiling { tile, margin }.xtrans();
                assert!(t >= XTRANS_STEP && t % XTRANS_STEP == 0, "{tile}");
                assert!(m >= margin && (t + 2 * m) % XTRANS_STEP == 0, "{margin}");
            }
        }
    }

    /// A frame's tiles are made smaller where they then hold less, never
    /// larger, never under half, and always of whole steps.
    #[test]
    fn tiles_are_fitted_to_the_frame() {
        let fit = |takes, w, h| Tiling::default().fitted(takes, w, h);
        assert_eq!(fit(Takes::XTrans, 7728, 5152).tile, 864);
        // As many tiles at 1008, and under 3 percent less in them.
        assert_eq!(fit(Takes::Bayer, 6048, 4032).tile, 1024);
        assert_eq!(fit(Takes::Bayer, 7008, 4672).tile, 1024);
        // Seven by five tiles still, a fifth less in them.
        assert_eq!(fit(Takes::Bayer, 6240, 4160).tile, 896);
        // Whole tiles already.
        assert_eq!(fit(Takes::XTrans, 4032, 3024).tile, 1008);
        for takes in [Takes::Bayer, Takes::XTrans] {
            for tile in [1, 32, 100, 384, 512, 1024, 1536] {
                let tiling = Tiling {
                    tile,
                    ..Default::default()
                };
                let cut = |t: Tiling| match takes {
                    Takes::Bayer => t.even(),
                    Takes::XTrans => t.xtrans(),
                };
                let (whole, margin) = cut(tiling);
                for (w, h) in [(6, 6), (200, 3000), (6048, 4032), (11662, 8746)] {
                    let fitted = tiling.fitted(takes, w, h);
                    let (t, m) = cut(fitted);
                    assert_eq!((t, m), (fitted.tile, margin), "cut as chosen");
                    assert!(t <= whole && 2 * t >= whole, "{t} of {whole}");
                    assert_eq!((whole - t) % 16, 0);
                    let work = |t: usize| w.div_ceil(t) * h.div_ceil(t) * (t + 2 * m) * (t + 2 * m);
                    assert!(work(t) <= work(whole));
                }
            }
        }
    }

    /// The check reads each core sample against its own color's channel
    /// of the answer, on X-Trans's layout as on Bayer's, and every
    /// channel of the answer for what cannot be a value.
    #[test]
    fn a_plausible_xtrans_tile_passes_and_garbage_does_not() {
        let (side, margin) = (48, 6);
        let colors = canonical_colors();
        let input = |_: usize, _: usize| 3.0f32;
        let at = |xx: usize, yy: usize| (input(xx, yy), colors[yy % 6][xx % 6]);
        let rgb = vec![3.5f32; 3 * side * side];
        assert!(implausible_by(&rgb, side, margin, at).is_none());
        let rgb = vec![3.0 + 2.0 * PLAUSIBLE; 3 * side * side];
        assert!(implausible_by(&rgb, side, margin, at).is_some());
        // A NaN in the plane of the sample's own color: (7, 6) is blue
        // in the canonical pattern.
        assert_eq!(colors[6 % 6][7 % 6], 2);
        let mut rgb = vec![3.5f32; 3 * side * side];
        rgb[2 * side * side + 6 * side + 7] = f32::NAN;
        assert!(implausible_by(&rgb, side, margin, at).is_some());
        // And in another plane there, which is written to the picture
        // as much as the blue one is.
        let mut rgb = vec![3.5f32; 3 * side * side];
        rgb[6 * side + 7] = f32::NAN;
        assert!(implausible_by(&rgb, side, margin, at).is_some());
        // A run of large values in a plane no core sample is read
        // against.
        let mut rgb = vec![3.5f32; 3 * side * side];
        for xx in 10..30 {
            rgb[20 * side + xx] = 100.0;
        }
        let why = implausible_by(&rgb, side, margin, at).expect("refused");
        assert!(why.contains("out of range"), "{why}");
    }

    #[test]
    fn a_plausible_tile_passes_and_garbage_does_not() {
        let side = 8;
        let half = side / 2;
        let packed = vec![3.0f32; 4 * half * half];
        // Every output within a unit of the input: a denoiser's answer.
        let rgb = vec![3.5f32; 3 * side * side];
        assert!(implausible(&packed, &rgb, side, 2).is_none());
        // Far away everywhere: an allocation that failed silently.
        let rgb = vec![3.0f32 + 2.0 * PLAUSIBLE; 3 * side * side];
        assert!(implausible(&packed, &rgb, side, 2).is_some());
        // One NaN in the core is enough: (3, 3) is a blue position, so
        // the blue plane is the one read there.
        let mut rgb = vec![3.5f32; 3 * side * side];
        rgb[2 * side * side + 3 * side + 3] = f32::NAN;
        assert!(implausible(&packed, &rgb, side, 2).is_some());
        // A NaN in the margin is not the core's business.
        let mut rgb = vec![3.5f32; 3 * side * side];
        rgb[0] = f32::NAN;
        assert!(implausible(&packed, &rgb, side, 2).is_none());
    }

    #[test]
    fn rggb_offset_finds_each_phase() {
        let rggb = CfaPattern::rggb();
        assert_eq!(rggb_offset(&rggb), Some((0, 0)));
        assert_eq!(rggb_offset(&rggb.shifted(1, 0)), Some((1, 0)));
        assert_eq!(rggb_offset(&rggb.shifted(0, 1)), Some((0, 1)));
        assert_eq!(rggb_offset(&rggb.shifted(1, 1)), Some((1, 1)));
        let cmy = CfaPattern::new(2, 2, vec![CfaColor::Other(1); 4]).unwrap();
        assert_eq!(rggb_offset(&cmy), None);
    }

    /// A seeded source of unit Gaussian noise, the same every run.
    struct Noise(u64);

    impl Noise {
        fn uniform(&mut self) -> f32 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            ((self.0 >> 40) as f32 + 0.5) / (1u64 << 24) as f32
        }

        fn gauss(&mut self) -> f32 {
            let (u, v) = (self.uniform(), self.uniform());
            (-2.0 * u.ln()).sqrt() * (std::f32::consts::TAU * v).cos()
        }
    }

    /// The production tile's side, the default tile and margin.
    const SIDE: usize = DEFAULT_TILE + 2 * DEFAULT_MARGIN;

    /// The color of a sample of an RGGB tile.
    fn bayer_color(xx: usize, yy: usize) -> usize {
        match (yy & 1, xx & 1) {
            (0, 0) => 0,
            (1, 1) => 2,
            _ => 1,
        }
    }

    /// A tile's packed input from the stabilized value `noisy` gives at
    /// each sample, by its place and color.
    fn pack(side: usize, mut noisy: impl FnMut(usize, usize, usize) -> f32) -> Vec<f32> {
        let half = side / 2;
        let mut packed = vec![0.0f32; 4 * half * half];
        for yy in 0..side {
            for xx in 0..side {
                let plane = match (yy & 1, xx & 1) {
                    (0, 0) => 0,
                    (0, _) => 1,
                    (_, 0) => 2,
                    _ => 3,
                };
                packed[plane * half * half + (yy / 2) * half + xx / 2] =
                    noisy(xx, yy, bayer_color(xx, yy));
            }
        }
        packed
    }

    /// A right answer: `clean` at every sample, every channel.
    fn answer(side: usize, clean: impl Fn(usize, usize, usize) -> f32) -> Vec<f32> {
        let mut rgb = vec![0.0f32; 3 * side * side];
        for c in 0..3 {
            for yy in 0..side {
                for xx in 0..side {
                    rgb[c * side * side + yy * side + xx] = clean(xx, yy, c);
                }
            }
        }
        rgb
    }

    /// A tile with one run of 40 large finite values is refused, though
    /// its answer's mean distance from the input passes: the run is a
    /// few dozen samples in a production tile's million.
    #[test]
    fn a_run_of_large_values_is_refused_though_the_mean_passes() {
        let mut noise = Noise(7);
        let clean =
            |xx: usize, yy: usize, c: usize| 40.0 + 10.0 * c as f32 + (xx + yy) as f32 / 200.0;
        let packed = pack(SIDE, |xx, yy, c| {
            (clean(xx, yy, c) + noise.gauss()).max(0.0)
        });
        let mut rgb = answer(SIDE, clean);
        assert!(implausible(&packed, &rgb, SIDE, DEFAULT_MARGIN).is_none());
        let row = DEFAULT_MARGIN + 500;
        for xx in 600..640 {
            rgb[SIDE * SIDE + row * SIDE + xx] = 5000.0;
        }
        // The mean the check always read, by the same rule.
        let core = DEFAULT_MARGIN..SIDE - DEFAULT_MARGIN;
        let half = SIDE / 2;
        let (mut sum, mut n) = (0.0f64, 0usize);
        for yy in core.clone() {
            for xx in core.clone() {
                let c = bayer_color(xx, yy);
                let plane = match (yy & 1, xx & 1) {
                    (0, 0) => 0,
                    (0, _) => 1,
                    (_, 0) => 2,
                    _ => 3,
                };
                let input = packed[plane * half * half + (yy / 2) * half + xx / 2];
                sum += (rgb[c * SIDE * SIDE + yy * SIDE + xx] - input).abs() as f64;
                n += 1;
            }
        }
        assert!(sum / (n as f64) < PLAUSIBLE as f64, "the mean passes");
        let why = implausible(&packed, &rgb, SIDE, DEFAULT_MARGIN).expect("refused");
        assert!(
            why.starts_with("40 of 3145728 values out of range"),
            "{why}"
        );
        // At fp32 only the old check decides, and it passes the tile;
        // what the strict tests found is still there for the log.
        let assessment = assess(&packed, &rgb, SIDE, DEFAULT_MARGIN);
        assert_eq!(assessment.refuses(&rgb, SIDE, DEFAULT_MARGIN, false), None);
        assert!(assessment.over[1] > 1.0 && assessment.over[0] == 0.0);
    }

    /// A run of values inside the tile's range but far from their input
    /// (black in a bright part of the frame) is refused by its length;
    /// so is a share of far samples scattered, though the mean passes.
    #[test]
    fn far_runs_and_far_shares_are_refused() {
        let side = 256;
        let margin = 32;
        // Dark at the left, bright at the right.
        let clean = |xx: usize, _: usize, _: usize| if xx < 128 { 2.0 } else { 60.0 };
        let packed = pack(side, clean);
        let mut rgb = answer(side, clean);
        assert!(implausible(&packed, &rgb, side, margin).is_none());
        for xx in 150..150 + FAR_RUN {
            for c in 0..3 {
                rgb[c * side * side + 100 * side + xx] = 0.0;
            }
        }
        let why = implausible(&packed, &rgb, side, margin).expect("refused");
        assert!(why.contains("in a row"), "{why}");
        // One short of the run passes.
        let mut rgb = answer(side, clean);
        for xx in 150..150 + FAR_RUN - 1 {
            for c in 0..3 {
                rgb[c * side * side + 100 * side + xx] = 0.0;
            }
        }
        assert!(implausible(&packed, &rgb, side, margin).is_none());
        // Every 40th column of the bright side black: three of the
        // core's 192 columns, 1.6 percent of its samples, never two in a
        // row.
        let mut rgb = answer(side, clean);
        for yy in margin..side - margin {
            for xx in (130..side - margin).step_by(40) {
                for c in 0..3 {
                    rgb[c * side * side + yy * side + xx] = 0.0;
                }
            }
        }
        let why = implausible(&packed, &rgb, side, margin).expect("refused");
        assert!(why.contains("samples far from"), "{why}");
    }

    /// Right answers at the extremes pass, on a production tile: a
    /// noisy high-ISO tile with edges (and the ringing a demosaic puts
    /// at them), single-sample points, and hot photosites removed; a
    /// clipped highlight, with a channel rebuilt a little past its
    /// clip; a specular point seen at one site, rebuilt white; a
    /// saturated red light; and a black frame, noisy and silent,
    /// answered a little above and a little below zero.
    #[test]
    fn right_answers_at_the_extremes_pass() {
        let m = DEFAULT_MARGIN;
        // High ISO: in the stabilized space the signal spans only some
        // tens of noise units. Edges every 128 samples from 5 to 30,
        // texture under the noise, a point every 97 samples.
        let clean = |xx: usize, yy: usize, c: usize| {
            let step = if (xx / 128 + yy / 128).is_multiple_of(2) {
                5.0
            } else {
                30.0
            };
            let point = if xx % 97 == 3 && yy % 97 == 5 {
                15.0
            } else {
                0.0
            };
            step + c as f32 * 2.0 + 1.5 * (xx as f32 / 3.0).sin() + point
        };
        let mut noise = Noise(11);
        let mut hot = Noise(12);
        let packed = pack(SIDE, |xx, yy, c| {
            let n = noise.gauss();
            // One photosite in two thousand hot.
            let h = if hot.uniform() < 5e-4 { 40.0 } else { 0.0 };
            (clean(xx, yy, c) + n + h).max(0.0)
        });
        let mut residual = Noise(13);
        let ringing = |xx: usize, yy: usize, c: usize| {
            let edge = xx.is_multiple_of(128)
                || xx % 128 == 127
                || yy.is_multiple_of(128)
                || yy % 128 == 127;
            // Overshoot of 5 percent of the 25-unit step, outward.
            let v = clean(xx, yy, c);
            match (edge, v > 17.0) {
                (true, true) => v + 1.25,
                (true, false) => v - 1.25,
                _ => v,
            }
        };
        let mut rgb = answer(SIDE, ringing);
        for v in &mut rgb {
            *v += 0.3 * residual.gauss();
        }
        assert_eq!(implausible(&packed, &rgb, SIDE, m), None, "high ISO");

        // A clipped highlight: the left half past every channel's clip,
        // which the white balance puts at 150, 300, and 200, noiseless
        // there; the answer meets the clip, red rebuilt 5 percent past.
        let clip = [150.0f32, 300.0, 200.0];
        let clean = |xx: usize, yy: usize, c: usize| {
            if xx < SIDE / 2 {
                400.0
            } else {
                clip[c] * 0.4 + (yy % 50) as f32
            }
        };
        let mut noise = Noise(21);
        let packed = pack(SIDE, |xx, yy, c| {
            let v = clean(xx, yy, c);
            if v >= clip[c] {
                clip[c]
            } else {
                (v + noise.gauss()).max(0.0)
            }
        });
        let rgb = answer(SIDE, |xx, yy, c| {
            let v = clean(xx, yy, c).min(clip[c]);
            if c == 0 && xx < SIDE / 2 { v * 1.05 } else { v }
        });
        assert_eq!(implausible(&packed, &rgb, SIDE, m), None, "clipped");

        // A specular point in a dark tile, caught at one red site, which
        // the network rebuilds as a white point over its neighbors: its
        // green and blue are past every green and blue sample.
        let mut noise = Noise(41);
        let (px, py) = (600, 500);
        let packed = pack(SIDE, |xx, yy, _| {
            if (xx, yy) == (px, py) {
                200.0
            } else {
                (5.0 + noise.gauss()).max(0.0)
            }
        });
        let near = |xx: usize, yy: usize| xx.abs_diff(px) <= 1 && yy.abs_diff(py) <= 1;
        let rgb = answer(SIDE, |xx, yy, _| if near(xx, yy) { 200.0 } else { 5.0 });
        assert_eq!(implausible(&packed, &rgb, SIDE, m), None, "specular");

        // A saturated red light: red bright, green and blue dark, the
        // red rebuilt at its edge a share of the step past its samples.
        let mut noise = Noise(51);
        let lit = |xx: usize| xx >= SIDE / 2;
        let clean = |xx: usize, c: usize| match (lit(xx), c) {
            (true, 0) => 250.0,
            (true, _) => 12.0,
            (false, _) => 8.0,
        };
        let packed = pack(SIDE, |xx, _, c| (clean(xx, c) + noise.gauss()).max(0.0));
        let rgb = answer(SIDE, |xx, _, c| {
            let v = clean(xx, c);
            if c == 0 && xx == SIDE / 2 {
                v * 1.05
            } else {
                v
            }
        });
        assert_eq!(implausible(&packed, &rgb, SIDE, m), None, "red light");

        // A black frame: the input cut at zero before the transform.
        let mut noise = Noise(31);
        let packed = pack(SIDE, |_, _, _| noise.gauss().max(0.0));
        for lift in [0.4f32, -0.3] {
            let rgb = answer(SIDE, |_, _, _| lift);
            assert_eq!(implausible(&packed, &rgb, SIDE, m), None, "black {lift}");
        }
        // And silent: every sample zero.
        let packed = pack(SIDE, |_, _, _| 0.0);
        let rgb = answer(SIDE, |_, _, _| 0.2);
        assert_eq!(implausible(&packed, &rgb, SIDE, m), None, "silent");
    }

    /// A bright tile with garbage shaped to slip between the row run and
    /// the share: a strip 16 wide and 600 tall (0.9 percent of the core,
    /// runs of 16 along its rows), a 48 by 48 block, and a checkered
    /// block of 64 (half its samples far, none two in a row): each is
    /// black, in range, and refused.
    #[test]
    fn strips_blocks_and_checkers_are_refused() {
        let m = DEFAULT_MARGIN;
        let mut noise = Noise(61);
        // Dark at the left, so black is in range anywhere.
        let clean = |xx: usize, _: usize, _: usize| {
            if xx < 300 {
                2.0
            } else {
                60.0 + (xx % 200) as f32 / 10.0
            }
        };
        let packed = pack(SIDE, |xx, yy, c| clean(xx, yy, c) + noise.gauss());
        let right = answer(SIDE, clean);
        assert_eq!(implausible(&packed, &right, SIDE, m), None);
        let spoiled = |black: &dyn Fn(usize, usize) -> bool| {
            let mut rgb = right.clone();
            for yy in m..SIDE - m {
                for xx in m..SIDE - m {
                    if black(xx, yy) {
                        for c in 0..3 {
                            rgb[c * SIDE * SIDE + yy * SIDE + xx] = 0.0;
                        }
                    }
                }
            }
            implausible(&packed, &rgb, SIDE, m)
        };
        let strip = |xx: usize, yy: usize| (500..516).contains(&xx) && (300..900).contains(&yy);
        let why = spoiled(&strip).expect("the strip is refused");
        assert!(why.contains("in a column"), "{why}");
        let block = |xx: usize, yy: usize| (401..449).contains(&xx) && (603..651).contains(&yy);
        assert!(spoiled(&block).is_some(), "the block is refused");
        let checkers = |xx: usize, yy: usize| {
            (400..464).contains(&xx) && (600..664).contains(&yy) && (xx + yy).is_multiple_of(2)
        };
        let why = spoiled(&checkers).expect("the checkers are refused");
        assert!(why.contains("percent of the 32x32"), "{why}");
        // Each one alone: the strip is under the share and the block
        // test (its windows half far at most), the checkers under every
        // run.
        let a = assess(
            &packed,
            &{
                let mut rgb = right.clone();
                for yy in 300..900 {
                    for xx in 500..516 {
                        for c in 0..3 {
                            rgb[c * SIDE * SIDE + (yy + m) * SIDE + xx + m] = 0.0;
                        }
                    }
                }
                rgb
            },
            SIDE,
            m,
        );
        assert!(a.far_all < 1.0 && a.run < 1.0 && a.column >= 1.0, "{a:?}");
    }

    /// A tile clipped all the way across, its span only the gaps
    /// between its channels' clips, each channel rebuilt past the clips
    /// by the 33 units measured on real answers where it was not
    /// sampled (where it was, the answer keeps the clip, as real answers
    /// do: none was far from its input): not refused, so one blown sky
    /// does not turn fp16 off. It sits at 0.55 of the range's limit,
    /// [`SPAN_FLOOR`]'s doing; with the span alone it was 3.5. White in a
    /// flat mid-grey tile is still refused.
    #[test]
    fn a_tile_clipped_across_passes_and_white_in_grey_does_not() {
        let m = DEFAULT_MARGIN;
        let clip = [195.0f32, 205.0, 200.0];
        let packed = pack(SIDE, |_, _, c| clip[c]);
        let rgb = answer(SIDE, |xx, yy, c| {
            if bayer_color(xx, yy) == c {
                clip[c]
            } else {
                clip[c] + 33.0
            }
        });
        let a = assess(&packed, &rgb, SIDE, m);
        assert_eq!(a.refuses(&rgb, SIDE, m, true), None, "{a:?}");
        assert!(a.over.iter().all(|&o| o < 0.6), "{:?}", a.over);
        // Pure white is 2 / sqrt(a) stabilized: 141 for a = 2e-4, 1.4
        // times a grey of 100.
        let mut noise = Noise(71);
        let packed = pack(SIDE, |_, _, _| 100.0 + noise.gauss());
        let mut rgb = answer(SIDE, |_, _, _| 100.0);
        for xx in 600..640 {
            rgb[500 * SIDE + xx] = 141.0;
        }
        let why = implausible(&packed, &rgb, SIDE, m).expect("refused");
        assert!(why.contains("out of range"), "{why}");
    }

    /// A stand-in for a session: its fp32 answer a nearest-neighbor
    /// demosaic of the input, its fp16 one that a hundredth up, with a
    /// run of large values where `bad` says for the fp16 answer of that
    /// count; `bad32` spoils every fp32 answer too.
    struct Fake {
        fp16: bool,
        bad: fn(usize) -> bool,
        bad32: bool,
        /// Every fp32 answer has one value out of range, in a channel no
        /// sample there is read against: refused only by the strict
        /// tests.
        odd32: bool,
        /// Whether each answer asked was at fp32, in order.
        calls: Vec<bool>,
        /// How many times it was told fp16 is off.
        let_go: usize,
    }

    impl Fake {
        fn new(fp16: bool, bad: fn(usize) -> bool) -> Self {
            Self {
                fp16,
                bad,
                bad32: false,
                odd32: false,
                calls: Vec::new(),
                let_go: 0,
            }
        }
    }

    impl Answer for Fake {
        fn answer(&mut self, input: &[f32], shape: [usize; 4], fp32: bool) -> Result<Vec<f32>> {
            let fp16_count = self.calls.iter().filter(|f| !**f).count();
            self.calls.push(fp32);
            let half = shape[2];
            let side = 2 * half;
            let mut rgb = vec![0.0f32; 3 * side * side];
            for (c, plane) in [(0, 0), (1, 1), (2, 3)] {
                for yy in 0..side {
                    for xx in 0..side {
                        rgb[c * side * side + yy * side + xx] =
                            input[plane * half * half + (yy / 2) * half + xx / 2];
                    }
                }
            }
            let fp16 = self.fp16 && !fp32;
            if fp16 {
                rgb.iter_mut().for_each(|v| *v += 0.01);
            }
            if !fp16 && self.odd32 {
                // (9, 9) is a blue site, the frame's (1, 1) in the first
                // tile; the red plane is not read there.
                rgb[9 * side + 9] = 100.0;
            }
            if (fp16 && (self.bad)(fp16_count)) || (!fp16 && self.bad32) {
                for xx in 10..34 {
                    rgb[side * side + 13 * side + xx] = 1e4;
                }
            }
            Ok(rgb)
        }

        fn on_fp16(&self) -> bool {
            self.fp16
        }

        fn fp16_turned_off(&mut self) -> Result<()> {
            self.let_go += 1;
            Ok(())
        }
    }

    /// A 64-sample square RGGB frame in four tiles of 32 with a margin
    /// of 8, through `net`, the transform the identity.
    fn run_fake(net: &mut Fake, off: &AtomicBool) -> Result<Vec<f32>> {
        let (w, h) = (64usize, 64usize);
        let mut noise = Noise(41);
        let samples: Vec<f32> = (0..w * h)
            .map(|i| {
                let (x, y) = ((i % w) as f32, (i / w) as f32);
                20.0 + 10.0 * (x / 7.0).sin() * (y / 5.0).cos() + 0.5 * noise.gauss()
            })
            .collect();
        let vst = [Vst::new(0.0, 1.0); 3];
        assert_eq!(vst[0].forward(3.0), 3.0);
        bayer_tiles(
            net,
            off,
            &samples,
            (w, h),
            (0, 0),
            &vst,
            (32, 8),
            &|| false,
            None,
        )
    }

    /// A tile refused at fp16 is run again at fp32 and that answer
    /// used: the tile's samples are an all-fp32 run's, the others the
    /// fp16 answer's, and the run goes on. Refused at fp32 too, the run
    /// fails as it always did.
    #[test]
    fn a_tile_refused_at_fp16_is_run_again_at_fp32() {
        let off = AtomicBool::new(false);
        let mut fp32 = Fake::new(false, |_| false);
        let all32 = run_fake(&mut fp32, &off).expect("an fp32 run");
        assert_eq!(fp32.calls, [true; 4]);
        // The second tile, the core at (32..64, 0..32), spoiled at fp16.
        let mut fp16 = Fake::new(true, |n| n == 1);
        let mixed = run_fake(&mut fp16, &off).expect("the run goes on");
        assert_eq!(fp16.calls, [false, false, true, false, false]);
        assert!(!off.load(Ordering::Relaxed), "one refusal leaves fp16 on");
        for y in 0..64 {
            for x in 0..64 {
                for c in 0..3 {
                    let i = (y * 64 + x) * 3 + c;
                    if (32..64).contains(&x) && y < 32 {
                        assert_eq!(mixed[i], all32[i], "({x}, {y}) is the fp32 answer's");
                    } else {
                        assert!((mixed[i] - all32[i] - 0.01).abs() < 1e-4, "({x}, {y})");
                    }
                }
            }
        }
        let mut both = Fake::new(true, |n| n == 1);
        both.bad32 = true;
        assert!(matches!(
            run_fake(&mut both, &off),
            Err(Error::Implausible(_))
        ));
        assert_eq!(both.calls, [false, false, true]);
    }

    /// The strict tests decide only fp16 answers: an fp32 answer they
    /// would refuse is used, as the first answer of an fp32 session and
    /// as the answer to a tile run again.
    #[test]
    fn the_strict_tests_refuse_no_fp32_answer() {
        let off = AtomicBool::new(false);
        let mut fp32 = Fake::new(false, |_| false);
        fp32.odd32 = true;
        let all32 = run_fake(&mut fp32, &off).expect("the old check passes it");
        assert_eq!(all32[(64 + 1) * 3], 100.0);
        let mut rerun = Fake::new(true, |n| n == 0);
        rerun.odd32 = true;
        let rgb = run_fake(&mut rerun, &off).expect("the fp32 answer is used");
        assert_eq!(rerun.calls, [false, true, false, false, false]);
        assert_eq!(rgb[(64 + 1) * 3], 100.0);
    }

    /// [`FP16_REFUSALS`] tiles refused at fp16 in one run turn fp16 off:
    /// the rest of that run, and every run after, asks fp32 only.
    #[test]
    fn refusals_turn_fp16_off() {
        assert_eq!(FP16_REFUSALS, 3);
        let off = AtomicBool::new(false);
        let mut fp32 = Fake::new(false, |_| false);
        let all32 = run_fake(&mut fp32, &off).expect("an fp32 run");
        let mut bad = Fake::new(true, |_| true);
        let rgb = run_fake(&mut bad, &off).expect("the run goes on");
        assert_eq!(bad.calls, [false, true, false, true, false, true, true]);
        assert!(off.load(Ordering::Relaxed));
        assert_eq!(bad.let_go, 1, "told once, at the third refusal");
        assert_eq!(rgb, all32);
        let mut later = Fake::new(true, |_| true);
        assert_eq!(run_fake(&mut later, &off).expect("fp32"), all32);
        assert_eq!(later.calls, [true; 4]);
    }

    /// A cache key made while fp16 runs says so, and one made with it
    /// off does not, whatever was loaded.
    #[test]
    fn runs_say_fp16_only_on_its_file() {
        assert!(!Runs::new(false).fp16());
        // The process's own switch is never thrown in the tests.
        assert!(!fp16_off());
        assert!(Runs::new(true).fp16());
    }

    /// The NPU failing a tile is let go of: that tile and the rest are
    /// answered on the providers after it, as they would answer them,
    /// and any tile is taken from then on. The NPU is made to fail by a
    /// tile its session was not compiled for, the check that keeps such
    /// a tile off a fixed session taken away. Set `GREYCARD_MODELS` to
    /// a store with the fast tier and Intel's provider, and run with
    /// `--ignored` on Windows with an Intel NPU.
    #[test]
    #[ignore = "needs an Intel NPU, and GREYCARD_MODELS with the fast tier and Intel's provider"]
    fn a_tile_the_npu_fails_is_answered_on_the_providers_after_it() {
        use crate::registry::DENOISE_FAST;
        let Some(root) = std::env::var_os("GREYCARD_MODELS") else {
            eprintln!("GREYCARD_MODELS is not set: nothing was run on the NPU");
            return;
        };
        if let Err(why) = runtime::status() {
            runtime::absent_in_test(why);
            return;
        }
        let store = Store::at(root);
        let Some(library) = crate::npu::offered(&store) else {
            eprintln!("no Intel NPU here, or its provider not in the store: nothing was run");
            return;
        };
        crate::npu::register(&library).unwrap();
        // Let go after the sessions below, a failure's too: a process
        // left with the provider registered aborts as it exits.
        let _unregister = Unregister;
        let path = store.path(&DENOISE_FAST, &DENOISE_FAST.files[0]);
        let compiled = Tiling {
            tile: NPU_TILE,
            ..Tiling::default()
        };
        let other = Tiling {
            tile: 384,
            ..Tiling::default()
        };
        let noise = NoiseModel {
            a: [0.002; 3],
            b: [1e-5; 3],
        };
        let (w, h) = (700, 500);
        let samples: Vec<f32> = (0..w * h)
            .map(|i| {
                let (x, y) = (i % w, i / w);
                let ramp = 0.1 + 0.5 * x as f32 / w as f32 + 0.2 * y as f32 / h as f32;
                // A fixed scatter about the ramp, for noise.
                let jitter = ((i as u32).wrapping_mul(2_654_435_761) >> 8) as f32 / 16_777_216.0;
                ramp + 0.05 * (jitter - 0.5)
            })
            .collect();
        let pattern = CfaPattern::rggb();
        let mut net =
            Denoiser::load_tiled(&path, &[Provider::Npu, Provider::Cpu], compiled).unwrap();
        assert_eq!(net.provider(), Provider::Npu);
        assert!(net.fp16());
        net.fixed = None;
        let got = net.run(&samples, w, h, &pattern, &noise, other).unwrap();
        assert_eq!(net.provider(), Provider::Cpu, "let go of the NPU");
        assert!(!net.fp16());
        assert_eq!(net.fixed, None);
        let mut cpu = Denoiser::load(&path, &[Provider::Cpu]).unwrap();
        let want = cpu.run(&samples, w, h, &pattern, &noise, other).unwrap();
        let peak = want.iter().fold(0.0f32, |m, v| m.max(v.abs()));
        let most = got
            .iter()
            .zip(&want)
            .fold(0.0f32, |m, (a, b)| m.max((a - b).abs()));
        assert!(most <= 1e-5 * peak.max(1.0), "{most} of {peak}");
    }

    /// Lets Intel's provider go when dropped.
    struct Unregister;

    impl Drop for Unregister {
        fn drop(&mut self) {
            crate::npu::unregister();
        }
    }
}
