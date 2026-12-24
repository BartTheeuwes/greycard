//! What each model asks of the card, as figures: the measured
//! peaks, the needs, whether a card is too small for one, the words
//! for a short, and what this machine can never run (`Here`).

use super::*;

/// What this machine can run, as the refusals above read it: whether
/// ONNX Runtime can be had (why not, and the CPU-only runtime that
/// would bring it, where there is one), whether the models have WebGPU,
/// whether its shaders take 16-bit floats, the card's memory, and
/// whether the learned denoiser would be offered an NPU. For a list of
/// every model, and a fetch of all of them, to say which would never
/// run here and why, in the words the refusals use, and what comes
/// with them.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Here {
    /// Why the AI features are off, or None where they are on.
    pub off: Option<String>,
    /// The CPU-only runtime that would turn them on, where they are off
    /// and one can be fetched (`runtime::Unavailable::fetchable`).
    pub runtime: Option<&'static greycard_ai::Runtime>,
    pub webgpu: bool,
    /// As [`greycard_ai::runtime::webgpu_shader_f16`] answers.
    pub f16: Option<(bool, String)>,
    /// The card's memory and its name, as [`Ai::room`] reads the whole
    /// card (`runtime::webgpu_memory`); None where `room` never
    /// refuses, which is wherever the card's free memory cannot be read
    /// (`runtime::webgpu_free_memory`): shared memory, a CPU adapter, a
    /// backend that will not say. An integrated GPU's figure there is
    /// the firmware's carve-out, which is no reason to skip.
    pub card: Option<(u64, String)>,
    /// Intel's provider for the NPU, where the learned denoiser would be
    /// offered the NPU here (`greycard_ai::denoise::npu_on_offer`), in
    /// the store or not: a fetch of every model takes it first where
    /// the store lacks it.
    pub npu: Option<&'static greycard_ai::Runtime>,
}

/// Why a model would never run here.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NeverHere {
    /// ONNX Runtime cannot be had: its reason.
    Off(String),
    /// The remove wants WebGPU.
    NoWebGpu,
    /// The remove wants 16-bit floats in shaders, which the card named
    /// has none of.
    NoF16(String),
    /// The remove's smallest run needs more than the whole card: the
    /// card, its bytes, and the need.
    ShortCard(String, u64, u64),
    /// The Subject file this machine does not use: the other runs, the
    /// GPU copy where there is WebGPU (true), else the original.
    OtherSubject(bool),
}

impl NeverHere {
    /// In the refusals' own words, for the log.
    pub fn words(&self) -> String {
        match self {
            NeverHere::Off(why) => why.clone(),
            NeverHere::NoWebGpu => FillNotHere::NoGpu.words(),
            NeverHere::NoF16(card) => {
                remove_f16_refusal(Some(&(false, card.clone()))).unwrap_or_default()
            }
            NeverHere::ShortCard(card, size, need) => {
                // The whole card is all it offers.
                let small = removal_small(512, Some(*size));
                short_of(card, *size, *need, "a removal at 512", small).unwrap_or_default()
            }
            NeverHere::OtherSubject(true) => "its GPU copy runs here".into(),
            NeverHere::OtherSubject(false) => "the original runs here".into(),
        }
    }

    /// In a few words, for a line of a list: no card named, nothing
    /// longer than a line, and sizes in decimal GB as the list's are.
    pub fn short(&self) -> String {
        match self {
            NeverHere::Off(_) => "no ONNX Runtime here".into(),
            NeverHere::NoWebGpu => "needs a GPU with WebGPU".into(),
            NeverHere::NoF16(_) => "no 16-bit floats in shaders".into(),
            NeverHere::ShortCard(_, _, need) => {
                format!("needs {:.1} GB on the card", *need as f64 / 1e9)
            }
            other => other.words(),
        }
    }
}

/// The card's free memory now, bytes, for the log: none until the
/// WebGPU adapter has been asked for by something else ([`Here::now`]
/// on its own thread), so a develop never sets off the adapter's probe
/// on the worker, and none where the card does not say.
pub fn card_free_for_log() -> Option<u64> {
    greycard_ai::runtime::webgpu_free_memory_if_probed().map(|(free, _)| free)
}

impl Here {
    /// This machine. Blocks on the WebGPU adapter's probe the first
    /// time, so for a thread of its own, never the window's.
    pub fn now() -> Self {
        Self::probe()
    }

    fn probe() -> Self {
        let status = greycard_ai::runtime::status();
        let off = status.err().map(|why| why.reason());
        let runtime = status.err().and_then(|why| why.fetchable());
        let webgpu = off.is_none() && on_webgpu();
        let f16 = if webgpu {
            greycard_ai::runtime::webgpu_shader_f16()
        } else {
            None
        };
        let card = if webgpu && greycard_ai::runtime::webgpu_free_memory().is_some() {
            greycard_ai::runtime::webgpu_memory().map(|bytes| {
                let name = f16
                    .as_ref()
                    .map(|(_, n)| n.clone())
                    .or_else(greycard_ai::runtime::webgpu_name)
                    .unwrap_or_else(|| "the card".into());
                (bytes, name)
            })
        } else {
            None
        };
        let npu = greycard_ai::openvino_npu()
            .filter(|_| off.is_none() && greycard_ai::denoise::npu_on_offer(providers()));
        Self {
            off,
            runtime,
            webgpu,
            f16,
            card,
            npu,
        }
    }

    /// This machine once the CPU-only runtime it lacks has come: the
    /// CPU alone, as that runtime offers.
    pub fn with_runtime(&self) -> Self {
        Self::default()
    }

    /// Why `model` would never run here, or None. Every model wants
    /// ONNX Runtime; the generative remove and its four steps want
    /// WebGPU ([`FillHaves::why_not`]), 16-bit floats in shaders
    /// ([`remove_f16_refusal`]), and a card that holds their smallest
    /// run whole ([`Ai::room`] refuses one past the whole card); and of
    /// the two Subject files, only the one [`greycard_ai::subject::pick`]
    /// takes for a store with neither runs here. A model not
    /// downloaded is not a reason.
    pub fn why_not(&self, model: &Model) -> Option<NeverHere> {
        if let Some(off) = &self.off {
            return Some(NeverHere::Off(off.clone()));
        }
        if model.id == REMOVE.id || model.id == REMOVE_FAST.id {
            let haves = FillHaves {
                webgpu: self.webgpu,
                ..FillHaves::default()
            };
            if haves.why_not(FillChoice::Best).is_some() {
                return Some(NeverHere::NoWebGpu);
            }
            if let Some((false, card)) = &self.f16 {
                return Some(NeverHere::NoF16(card.clone()));
            }
            let need = remove_needs(512, false);
            if let Some((size, card)) = &self.card
                && need > *size
            {
                return Some(NeverHere::ShortCard(card.clone(), *size, need));
            }
            return None;
        }
        let subject = [&greycard_ai::SUBJECT, &greycard_ai::SUBJECT_WEBGPU];
        if subject.iter().any(|m| m.id == model.id) {
            let used = greycard_ai::subject::pick(self.webgpu, |_| false, |_| false, |_| false);
            if used.id != model.id {
                return Some(NeverHere::OtherSubject(self.webgpu));
            }
        }
        None
    }
}

/// Bytes in a tenth of a GiB, the precision the peaks below were read to.
pub(super) const TENTH_GIB: u64 = (1 << 30) / 10;

/// What a removal asks of the card at its peak, at 512 and at 1024,
/// and the same with its UNet held open for a queue: measured with
/// `remove_bench` on an RTX 5070 Ti, three removals of one window, the
/// peak over the desktop, 5.8 and 6.6 GiB one at a time, 6.6 and 9.9
/// with the UNet held between them.
const REMOVE_PEAK_512: u64 = 58 * TENTH_GIB;
const REMOVE_PEAK_1024: u64 = 66 * TENTH_GIB;
const REMOVE_HELD_PEAK_512: u64 = 66 * TENTH_GIB;
const REMOVE_HELD_PEAK_1024: u64 = 99 * TENTH_GIB;

/// What the learned denoiser's run asks of the card, by its tile: the
/// best tier, the largest, held 3.86 GiB after a run at 1024 and 1.49
/// at 512, of which its weights are 0.05, already on the card when it
/// is loaded; measured on an RTX 5070 Ti under ONNX Runtime's WebGPU
/// provider, a second run asking nothing more. At 384 and 256 the
/// card's least free figure fell 0.58 and 0.49 GiB below the loaded
/// tier's (`denoise_tiles`, a 24 MP frame, one tile a process); a
/// margin of 96 on every side is most of a small tile's run.
const DENOISE_PEAK_1024: u64 = 39 * TENTH_GIB;
const DENOISE_PEAK_512: u64 = 15 * TENTH_GIB;
const DENOISE_PEAK_384: u64 = 6 * TENTH_GIB;
const DENOISE_PEAK_256: u64 = 5 * TENTH_GIB;
const DENOISE_WEIGHTS: u64 = TENTH_GIB / 2;

/// The smaller tiles the learned denoiser falls to, in order, on a card
/// short of its own tile, those under it: at 384 and 256 its answer was
/// the one at 512 (bitwise, on one card, the 5070 Ti, a 24 MP frame),
/// the network's reach inside the margin, at 1.15 and 1.5 times the
/// time of 512; 512 against 1024 likewise (§431).
pub const DENOISE_SMALLER_TILES: [usize; 3] = [512, 384, 256];

/// A learned mask's model, for what it asks of the card.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MaskModel {
    Sky,
    Subject,
    Sam,
    /// SAM's larger sibling, for an Object asked of it.
    SamLarge,
    People,
    Depth,
}

/// What a learned mask's model asks of the card to load and run twice
/// on the editor's preview, as the guard reads the card: measured on
/// an RTX 5070 Ti under ONNX Runtime's WebGPU provider with
/// `mask_peak` (greycard-ai's example), each model in a process of
/// its own, and rounded up a tenth. The Subject model (BiRefNet at
/// fp16) is the largest at 5.9 GiB; People (SAM 3) 4.4, SAM 2.5, Sky
/// 0.8. One figure for all four would refuse the Sky on a card with
/// room for it, so each asks for its own.
///
/// The Depth model (DA3 Metric Large, fp32) is not measured on a card:
/// its figure is the CPU's resident peak, `mask_peak` with
/// `GREYCARD_PEAK_ON=cpu`, the process's resident memory over what it
/// held before the load: 2.23 GiB at a 3:2 input (504 by 336, 864
/// tokens) and 2.27 at a square one (504 by 504, about 1.5 times the
/// tokens), the larger rounded up. A card's run is unmeasured.
///
/// SAM large is not measured on a card either: its figure is SAM's and
/// what its process held over SAM's making the same masks on an Intel
/// UHD's shared memory, 3.2 GiB to 2.75, twice over.
const fn mask_peak(model: MaskModel) -> u64 {
    let tenths = match model {
        MaskModel::Sky => 9,
        MaskModel::Subject => 60,
        MaskModel::Sam => 25,
        MaskModel::SamLarge => 34,
        MaskModel::People => 45,
        MaskModel::Depth => 23,
    };
    tenths * TENTH_GIB
}

/// Room kept over a peak: the budget is the driver's estimate, and the
/// window's own textures can grow while a model runs (a develop
/// landing).
pub(super) const CARD_MARGIN: u64 = greycard_ai::remove::CARD_MARGIN;

/// What the window's own develop may take of the card without asking,
/// over [`CARD_MARGIN`]: its frame's textures and the GPU ops' working
/// sets on the largest frame open. The models' sessions are kept after
/// a fill while the card has this free, and given back under it
/// ([`give_back_card`]); every model run asks for its own room.
/// Measured from the worker's log line of the card's free memory
/// before and after a develop lands, on an RTX 5070 Ti: 1.15 GiB at
/// 24 MP, 4.0 GiB at 102 MP, the largest sensor shipping. Half a GiB
/// over the 102 MP figure.
pub(super) const KEEP_FLOOR: u64 = 45 * TENTH_GIB;

/// The card's free memory a removal at `size` needs before it is
/// started, `held` when its UNet is open on the card already.
pub fn remove_needs(size: usize, held: bool) -> u64 {
    let unet = greycard_ai::remove::UNET_ON_CARD;
    let peak = match (size > 512, held) {
        (false, false) => REMOVE_PEAK_512,
        (true, false) => REMOVE_PEAK_1024,
        (false, true) => REMOVE_HELD_PEAK_512 - unet,
        (true, true) => REMOVE_HELD_PEAK_1024 - unet,
    };
    peak + CARD_MARGIN
}

/// What an X-Trans tier's run asks of the card over the loaded tier,
/// in tenths of a GiB, at tiles of 1024, 512, 384, and 256 (cut to
/// 1200, 720, 576, and 432 a side): measured on an RTX 5070 Ti under
/// ONNX Runtime's WebGPU provider, a 26 MP frame, the card's peak over
/// the loaded tier, rounded up. At 1024 (`denoise_xtrans_speed`) 2.11,
/// 3.43, and 5.05 GiB; at 512, 384, and 256 (`denoise_tiles`, one tile
/// a process) 0.62, 0.34, and 0.17 for fast, 0.87, 0.47, and 0.25 for
/// balanced, and 1.89, 0.58, and 0.49 for best. The best X-Trans tier
/// asks 1.2 GiB more at 1024 than the Bayer best's table does: its head
/// runs at the mosaic's full resolution.
const XTRANS_PEAKS: [(&str, [u64; 4]); 3] = [
    ("fast", [22, 7, 4, 2]),
    ("balanced", [35, 9, 5, 3]),
    ("best", [51, 19, 6, 5]),
];

/// The card's free memory the learned denoiser `model`'s run at `tile`
/// needs, loaded: an X-Trans tier's own ([`XTRANS_PEAKS`]), any other
/// the Bayer tiers' table ([`denoise_needs`]).
pub fn denoise_needs_of(model: &Model, tile: usize) -> u64 {
    let peaks = greycard_ai::tier_of(model)
        .filter(|_| greycard_ai::takes_xtrans(model))
        .and_then(|t| XTRANS_PEAKS.iter().find(|(n, _)| *n == t))
        .map(|(_, p)| p);
    let Some(peaks) = peaks else {
        return denoise_needs(tile);
    };
    let tenths = if tile <= 256 {
        peaks[3] as f64
    } else if tile <= 384 {
        peaks[2] as f64
    } else if tile <= 512 {
        peaks[1] as f64
    } else {
        // Past 1024 (`GREYCARD_DENOISE_TILE`), by the tile's area.
        peaks[0] as f64 * (tile as f64 / 1024.0).powi(2).max(1.0)
    };
    (tenths * TENTH_GIB as f64) as u64 + CARD_MARGIN
}

/// The card's free memory the learned denoiser's run at `tile` needs,
/// loaded: the Bayer tiers', by the best's peaks.
pub fn denoise_needs(tile: usize) -> u64 {
    let peak = if tile <= 256 {
        DENOISE_PEAK_256
    } else if tile <= 384 {
        DENOISE_PEAK_384
    } else if tile <= 512 {
        DENOISE_PEAK_512
    } else {
        // Past 1024 (`GREYCARD_DENOISE_TILE`), by the tile's area.
        let area = (tile as f64 / 1024.0).powi(2).max(1.0);
        (DENOISE_PEAK_1024 as f64 * area) as u64
    };
    peak - DENOISE_WEIGHTS + CARD_MARGIN
}

/// The card's free memory a learned mask's model needs.
pub fn mask_needs(model: MaskModel) -> u64 {
    mask_peak(model) + CARD_MARGIN
}

/// Who holds the memory a run is short of, as its refusal says it
/// ([`short_by`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Holder {
    /// The run is past what the card offers in total (`too_small`):
    /// what the card is too small for.
    Small(&'static str),
    /// Even with what other programs hold given back, the run would be
    /// short: the rest is greycard's own.
    Editor,
    /// What other programs hold would cover the rest, or the figures
    /// cannot say: the old words, another program's.
    Other,
}

/// Who holds what a run needing `need` is short of with `free` free
/// ([`Holder`]): `small` where the card is too small for it. Else
/// what other programs hold is about the card's heap, `card`, less
/// `budget`, what the backend offers this process with its own use
/// counted in ([`greycard_ai::runtime::webgpu_budget_last`]): another
/// program's where `free` and that would cover the need, so closing
/// them would; greycard's own where they would not. A budget not known,
/// or past the heap (a driver whose budget is not this process's), says
/// nothing of the others: the old words, another program's.
pub fn holder(
    small: Option<&'static str>,
    need: u64,
    free: u64,
    budget: Option<u64>,
    card: Option<u64>,
) -> Holder {
    if let Some(it) = small {
        return Holder::Small(it);
    }
    match (budget, card) {
        (Some(budget), Some(card)) if budget <= card => {
            let others = card - budget;
            if free.saturating_add(others) >= need {
                Holder::Other
            } else {
                Holder::Editor
            }
        }
        _ => Holder::Other,
    }
}

/// Why `what` is not begun on `card` with `free` bytes free when it
/// needs `need`, or `None` when it fits: ONNX Runtime does not fail
/// cleanly when the card runs out of memory, the driver takes the
/// process down, so a run the card cannot hold is not begun. `small`
/// is what the card is too small for, where the run is past what the
/// card offers in total (`too_small`); else the free memory is
/// another program's.
pub fn short_of(
    card: &str,
    free: u64,
    need: u64,
    what: &str,
    small: Option<&'static str>,
) -> Option<String> {
    short_by(
        card,
        free,
        need,
        what,
        small.map_or(Holder::Other, Holder::Small),
    )
}

/// [`short_of`], with who holds the rest said as `by` has it.
pub fn short_by(card: &str, free: u64, need: u64, what: &str, by: Holder) -> Option<String> {
    let gib = |b: u64| b as f64 / (1u64 << 30) as f64;
    (free < need).then(|| {
        let why = match by {
            Holder::Small(it) => format!("this card is too small for {it}"),
            Holder::Editor => "greycard holds the rest".into(),
            Holder::Other => "another program may be using it".into(),
        };
        format!(
            "{card} has {:.1} GiB free, short of the {:.1} GiB {what} needs; {why}",
            gib(free),
            gib(need)
        )
    })
}

/// Whether `need` is past `offer`, the most the card has offered this
/// process ([`greycard_ai::runtime::webgpu_budget_most`]): no room
/// whatever of ours lets go. Not known, it is not.
pub(super) fn too_small(need: u64, offer: Option<u64>) -> bool {
    offer.is_some_and(|o| need > o)
}

/// What a removal at `size` is said to be too small for where its
/// cold need is past `offer` ([`short_of`]), else none: judged with no
/// UNet held, as a card that can never run it has it. "a fill this
/// large" only where a smaller window, run at 512, would fit.
pub(super) fn removal_small(size: usize, offer: Option<u64>) -> Option<&'static str> {
    if !too_small(remove_needs(size, false), offer) {
        return None;
    }
    Some(
        if size > 512 && !too_small(remove_needs(512, false), offer) {
            "a fill this large"
        } else {
            "it"
        },
    )
}

/// The least share of the card's whole heap its largest offer must
/// reach to be the card's own size: below it, another program has held
/// memory since before we first read the budget (a 16 GB card with 10
/// held elsewhere offers 5.5), and "too small" would be false. Issue
/// 142's 8 GB laptop card offers 7.0, 87.5%.
const OFFER_OF_HEAP: f64 = 0.8;

/// `offer` as the card's size for "too small", where it is at least
/// [`OFFER_OF_HEAP`] of `heap`, the card's whole memory; else, or with
/// the heap not known, none.
pub(super) fn offer_as_size(offer: Option<u64>, heap: Option<u64>) -> Option<u64> {
    let heap = heap?;
    offer.filter(|&o| o as f64 >= OFFER_OF_HEAP * heap as f64)
}

/// What the learned denoiser at `tile` is said to be too small for
/// ([`short_of`]): where its least tile is past `offer` too, else none.
pub(super) fn denoise_small(
    model: &Model,
    tile: usize,
    offer: Option<u64>,
) -> Option<&'static str> {
    too_small(denoise_needs_of(model, denoise_least(tile)), offer).then_some("it")
}

/// The least tile the learned denoiser at `tile` steps down to
/// ([`DENOISE_SMALLER_TILES`]), or `tile` itself.
pub(super) fn denoise_least(tile: usize) -> usize {
    DENOISE_SMALLER_TILES
        .into_iter()
        .filter(|&t| t < tile)
        .min()
        .unwrap_or(tile)
}

/// `bytes` in GiB for the log: to a tenth, or to a hundredth where a
/// tenth would round away what is compared (a need of 1.95 GiB is not
/// said as 1.9). The window's refusals keep the tenth ([`short_of`]).
pub fn gib_said(bytes: u64) -> String {
    let gib = bytes as f64 / (1u64 << 30) as f64;
    let tenth = format!("{gib:.1}");
    if (tenth.parse::<f64>().unwrap_or(gib) - gib).abs() < 0.005 {
        tenth
    } else {
        format!("{gib:.2}")
    }
}

/// [`short_of`] for a removal at `size`, the card having offered
/// `offer` at most.
pub fn short_of_memory(
    card: &str,
    free: u64,
    offer: Option<u64>,
    size: usize,
    held: bool,
) -> Option<String> {
    short_of(
        card,
        free,
        remove_needs(size, held),
        &format!("a removal at {size}"),
        removal_small(size, offer),
    )
}

#[cfg(test)]
mod tests;
