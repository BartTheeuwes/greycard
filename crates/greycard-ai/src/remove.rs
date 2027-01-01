//! Remove: a hole made up by RORem (Li et al., CVPR 2025), SDXL
//! inpainting fine-tuned on removal pairs, where the eraser's LaMa
//! ([`crate::fill`]) would smear. On WebGPU alone: on the CPU a
//! removal takes minutes, so the CPU keeps LaMa.
//!
//! The arithmetic is diffusers' SDXL inpainting pipeline at guidance
//! 1.0 and the empty prompt, which RORem was trained on, so there is
//! one UNet call a step and no text encoder: the prompt's embeddings
//! are constants in the store ([`crate::registry::REMOVE`]). A window
//! of the picture, no side over [`MAX`], is mirrored out to a square
//! of 512 or 1024 ([`size_for`]), the sizes the VAE graphs are
//! exported at. The VAE encoder makes latents of the window with the
//! hole filled smoothly from round it ([`prefilled`]), which the
//! sampler starts from, and of the window with the hole blanked, which
//! the UNet is conditioned on (the latent mean, times [`SCALE`]);
//! diffusers starts from the window as it is, and a large colored
//! object under the hole then shows through the start's noise and is
//! painted back (`remove/start.rs` says why). The hole is taken to
//! the latents' grid ([`latent_mask`]); the UNet sees those two and
//! the noisy latents, nine channels; Euler
//! discrete steps over the model's own schedule ([`schedule`]: scaled
//! linear betas, leading spacing, offset 1) from [`STRENGTH`] 0.99,
//! which is 24 UNet calls at [`STEPS`] 25; the decoder brings the
//! latents back. The noise comes from the seed through SplitMix64 and
//! Box-Muller ([`normals`]), so a seed makes the same fill each time
//! and three seeds make three variations.
//!
//! A window past [`MAX`], of any size, is taken down to [`MAX`], run,
//! and its fill brought back up ([`scaled`], [`Remove::remove_window`]);
//! which windows the remove takes is [`takes`]'s.
//!
//! The four-step remove is the same UNet with our LCM LoRA beside its
//! weights, distilled from it at 1024 on the same empty prompt
//! ([`crate::registry::REMOVE_FAST`], in the same directory), run by
//! LCM's sampler ([`Lcm`]) over 3 UNet calls. The caller picks the
//! sampler a removal runs ([`Remove::set_steps`], [`Steps`]); one
//! UNet is held at a time. The 4-step sampler takes fresh noise for
//! each call but the last, drawn after the first latent's from the
//! same seed.
//!
//! The answer is the window under the hole alone, weighted by the
//! hole's own values ([`composite`]), brought first to the picture's
//! level in a ring round the hole ([`level`]) and then across the
//! hole's edge ([`Gains`]): the retouch's blend feathers it with the
//! coverage's edge, as it does LaMa's. The decoder gives back
//! the whole window, and how far it strays from the picture outside
//! the hole is the check on the WebGPU provider, which answers a
//! device out of memory with finite garbage rather than an error.
//!
//! Three sessions, each 5.1 GB (UNet) or up to 6 GB at its peak
//! (decoder at 1024): all open at once is 12.2 GB of the card, one at
//! a time about 7 GB for a few seconds more ([`Memory`]). Neither ONNX
//! Runtime's WebGPU provider nor wgpu says how much memory the adapter
//! has, but a GPU on unified memory has the machine's, so the choice
//! is made from that ([`policy`]): one at a time on a discrete card
//! or a small machine, more kept open on a large unified one, and
//! `GREYCARD_REMOVE_RESIDENT` (`1`, `unet`, or `0`) over either.
//!
//! The sessions keep the provider's default buffer cache, as every
//! session of the process does (`runtime`'s provider dispatch says
//! why): in the editor, after the denoiser, a 1024 removal one at a
//! time with the decoder whole peaks 7.3 to 7.6 GB over what was
//! there, 9.2 to 9.5 GB over the desktop. The decoder sets that peak,
//! so at 1024 it runs as the 512 graph over nine overlapping tiles
//! ([`Vae`], [`blend`]), and the UNet then sets it, 0.9 to 1.2 GB
//! lower; `GREYCARD_REMOVE_TILED=0` runs it whole. Alone in a process
//! the UNet sets the peak either way, 6.8 GB.

use std::time::Instant;

use half::f16;
use ort::session::builder::GraphOptimizationLevel;
use ort::value::{Tensor, TensorElementType};

use crate::fill::{implausible, mirror};
use crate::image::Rgbf;
use crate::registry::{File, REMOVE, REMOVE_FAST};
use crate::runtime::{self, Error, Gated, Provider, Result};
use crate::store::Store;

mod held;
mod middle;
mod mottle;
mod scale;
mod seam;
mod start;
mod surface;

pub use middle::{Middle, evened};
pub use scale::{FACTOR, factor_for, scaled, scaled_size, takes};
pub use seam::{Gains, matched};
pub use start::prefilled;
pub use surface::{Surface, surfaced};

/// The longest side of a window, the larger VAE export's.
pub const MAX: usize = 1024;

/// The square sizes the graphs are exported at.
pub const SIZES: [usize; 2] = [512, 1024];

/// The side of the decoder's tiles at 1024, the smaller export's:
/// three tiles a side, 256 pixels apart.
pub const TILE: usize = 512;
/// How far neighboring tiles overlap, where their weights cross.
pub const OVERLAP: usize = 256;

/// SDXL's VAE latent scaling factor.
pub const SCALE: f32 = 0.13025;

/// The schedule's length, and how far into it the image is noised:
/// at 0.99 the first step is skipped and 24 UNet calls are made.
pub const STEPS: usize = 25;
pub const STRENGTH: f64 = 0.99;

/// The 4-step schedule's length (the UNet with the LCM LoRA), entered at the same [`STRENGTH`]: its first
/// step is skipped too, so 3 UNet calls.
pub const LCM_STEPS: usize = 4;

/// The training schedule's length, from which both samplers pick.
const TRAIN: usize = 1000;

/// The LCM LoRA's distillation schedule (`original_inference_steps`),
/// whose timesteps the 4 are picked from: every 20th.
const LCM_ORIGINAL: usize = 50;

/// How LCM's boundary scalings stretch a timestep (`timestep_scaling`),
/// and the data's standard deviation they assume.
const LCM_TIME_SCALE: f64 = 10.0;
const LCM_SIGMA_DATA: f64 = 0.5;

/// Which sampler and UNet a removal runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Steps {
    /// Euler discrete over [`STEPS`], the RORem UNet: [`crate::REMOVE`].
    Euler25,
    /// LCM over [`LCM_STEPS`], the UNet with the LCM LoRA:
    /// [`crate::registry::REMOVE_FAST`] beside [`crate::REMOVE`].
    Lcm4,
}

impl Steps {
    /// What `GREYCARD_REMOVE_STEPS` asks a bench or a test for: `4`
    /// or `25`, else nothing.
    pub fn from_env(var: Option<&str>) -> Option<Self> {
        match var {
            Some("4") => Some(Steps::Lcm4),
            Some("25") => Some(Steps::Euler25),
            _ => None,
        }
    }

    /// The sampler in a log line's words.
    pub fn words(self) -> &'static str {
        match self {
            Steps::Euler25 => "25 Euler steps",
            Steps::Lcm4 => "4 LCM steps",
        }
    }

    /// How many latents of noise a removal takes: Euler's one to
    /// start from; LCM's that and one for each call but the last,
    /// which re-noises to the next timestep.
    pub fn noises(self) -> usize {
        match self {
            Steps::Euler25 => 1,
            Steps::Lcm4 => Lcm::new(LCM_STEPS, STRENGTH).timesteps.len(),
        }
    }

    /// How many UNet calls a removal makes: what its progress counts.
    pub fn calls(self) -> usize {
        match self {
            Steps::Euler25 => schedule(STEPS, STRENGTH).0.len(),
            Steps::Lcm4 => Lcm::new(LCM_STEPS, STRENGTH).timesteps.len(),
        }
    }
}

/// How far, on average, the decoder's answer outside the hole may
/// stray from the picture before it is taken for garbage, for a window
/// whose [`Drift::detail`] is `detail`. The VAE round trip and the
/// regenerated outside lose fine detail, so how far they stray goes
/// with how much there is: measured end to end, a hole of a quarter of
/// the window in the middle, from 0.014 off on a shore at 1024 (detail
/// 0.013) to 0.068 on the busiest 512 crop of a set of 29 previews
/// (detail 0.064), off over detail between 0.93 and 1.11 on all six. A
/// fixed bound would sit either under a busy window's honest answer or
/// far over a smooth one's garbage; twice the detail and a floor of
/// 0.02 for a flat sky keeps an honest answer under half of it, and an
/// unrelated picture, which a card out of memory gives, off by 0.2 or
/// more, over it.
fn bound(detail: f32) -> f32 {
    0.02 + 2.0 * detail
}

/// The prompt's embeddings' shapes, as the files hold them.
const PROMPT: usize = 77 * 2048;
const POOLED: usize = 1280;

/// Which of the model's graphs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Part {
    Encoder,
    Unet,
    Decoder,
}

/// A graph a removal is about to load, for its caller to say whether
/// there is still room for it ([`Remove::remove_window_asking`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Load {
    pub part: Part,
    /// The square the removal runs at.
    pub size: usize,
    /// The square the graph is exported at: [`TILE`] for a decoder in
    /// tiles, else the removal's.
    pub graph: usize,
}

/// Asked right before each graph is loaded: an answer of why not ends
/// the removal there, [`Error::Short`], with the graph not loaded.
pub type Ask<'a> = dyn FnMut(Load) -> std::result::Result<(), String> + 'a;

/// Asked between the UNet calls of a removal: a yes ends it in
/// [`Error::Stopped`] ([`Remove::stop_when`]).
pub type StopWhen = Box<dyn Fn() -> bool + Send>;

/// Asked between the UNet calls of a removal, told how many this run of
/// it has made: a yes puts it aside there, to go on later
/// ([`Remove::pause_when`]).
pub type PauseWhen = Box<dyn Fn(usize) -> bool + Send>;

/// A removal put aside between its UNet calls: what the rest of it
/// needs, half a megabyte at 1024. Given back to a [`Remove`]
/// ([`Remove::set_partway`]), the same removal goes on from it to the
/// answer it would have had, to the bit; any other passes it by.
pub struct Partway {
    /// [`print_of`] the removal it is of.
    of: [u8; 32],
    /// The window without what is under the hole, encoded.
    masked: Vec<f32>,
    /// The sampler's latents, after `done` of its steps.
    x: Vec<f32>,
    done: usize,
    calls: usize,
}

impl Partway {
    /// The UNet calls made, and of how many.
    pub fn calls(&self) -> (usize, usize) {
        (self.done, self.calls)
    }
}

/// What a removal is known by, for one put aside to be gone on with:
/// everything its answer is made from. The window's and the hole's own
/// values are in it, not a rounded print of them, so a removal is only
/// ever gone on with in the picture it began in.
fn print_of(
    image: &Rgbf,
    hole: &[f32],
    noise: &[f32],
    pipeline: Pipeline,
    unet: &std::path::Path,
    provider: Provider,
) -> [u8; 32] {
    use sha2::{Digest, Sha256};
    let mut hash = Sha256::new();
    hash.update(format!(
        "{}x{} {pipeline:?} {provider:?} {}",
        image.width,
        image.height,
        unet.display()
    ));
    let mut bytes = Vec::with_capacity(1 << 16);
    for values in [&image.data[..], hole, noise] {
        for some in values.chunks(1 << 14) {
            bytes.clear();
            bytes.extend(some.iter().flat_map(|v| v.to_le_bytes()));
            hash.update(&bytes);
        }
    }
    hash.finalize().into()
}

/// How the three sessions share the card.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Memory {
    /// All three kept open for the size last used: 12.2 GB at 1024,
    /// about 11 s a removal.
    Resident,
    /// The UNet kept open for the size last used, the VAE's two
    /// opened for their part and dropped after: its 5.1 GB held, and
    /// its load, all but a tenth of a second of the loads, paid once.
    /// With the decoder whole the peak at 1024 is about 11 GB, so a
    /// machine under 24 GB keeps it in tiles.
    UnetResident,
    /// Each opened for its part and dropped after: about 7 GB at
    /// 1024, about 13 s a removal.
    OneAtATime,
}

impl Memory {
    /// What `GREYCARD_REMOVE_RESIDENT` asks for: all three at `1`, the
    /// UNet at `unet`, one at a time at `0`, and `None` otherwise, for
    /// the machine to decide ([`policy`]).
    pub fn from_env(var: Option<&str>) -> Option<Self> {
        match var {
            Some("1") => Some(Memory::Resident),
            Some("unet") => Some(Memory::UnetResident),
            Some("0") => Some(Memory::OneAtATime),
            _ => None,
        }
    }

    /// Whether the UNet's session stays open after its run.
    pub fn keeps_unet(self) -> bool {
        self.keeps(Part::Unet)
    }

    /// Whether `part`'s session stays open after its run.
    fn keeps(self, part: Part) -> bool {
        match self {
            Memory::Resident => true,
            Memory::UnetResident => part == Part::Unet,
            Memory::OneAtATime => false,
        }
    }

    /// [`Memory::keeps`], with the UNet kept as well after a removal at
    /// `size` while more are queued behind it ([`Remove::hold_unet`]),
    /// up to `up_to`, the largest square the machine holds a queue at
    /// ([`queued_up_to`]): its load is paid once a queue, and the VAE's
    /// two, which open in a tenth of a second, still come and go.
    fn keeps_queued(self, part: Part, queued: bool, size: usize, up_to: usize) -> bool {
        self.keeps(part) || (queued && part == Part::Unet && size <= up_to)
    }
}

/// From how much memory, in GiB to the nearest, a queue of removals
/// keeps its UNet open between them at 512, and at 1024 as well, where
/// the [`Memory`] mode would not. Measured on an RTX 5070 Ti, three
/// removals of one window, the peak over the desktop: one at a time
/// 5.8 GiB at 512 and 6.6 at 1024 (8.6 with a denoiser run beside it);
/// the UNet held between them 6.6 at 512 (7.3 with the denoiser) and
/// 9.9 at 1024. At 512 a held queue asks no more than one 1024 removal
/// does, but beside a resident denoiser that is 7.3 GiB, which an 8 GB
/// card with a desktop and the editor's textures has not got: 12. A
/// discrete card never holds the 1024 UNet for a queue: held, it is
/// the largest single thing the editor keeps on the card, and the card
/// is shared with other processes, which can take the rest at any
/// moment and leave the next removal short (a driver's crash under
/// ONNX Runtime, not an error). Unified memory holds the system and
/// the editor too: 16 GB and 24 GB, as the policy's own bounds, where
/// the mode keeps the UNet anyway.
const QUEUE_512_CARD: u64 = 12;
const QUEUE_512_UNIFIED: u64 = UNET_FROM;
const QUEUE_1024_UNIFIED: u64 = WHOLE_FROM;

/// The largest square whose UNet a queue of removals keeps open on
/// `machine` ([`Memory::keeps_queued`]): 1024 on unified memory only,
/// 512, or none (0) where its memory is not known or is under the
/// bounds above.
pub fn queued_up_to(machine: Option<Machine>) -> usize {
    let Some(m) = machine else {
        return 0;
    };
    let Some(gib) = m.gib() else {
        return 0;
    };
    let (small, large) = match m.unified {
        Some(true) => (QUEUE_512_UNIFIED, Some(QUEUE_1024_UNIFIED)),
        Some(false) => (QUEUE_512_CARD, None),
        None => return 0,
    };
    if large.is_some_and(|l| gib >= l) {
        1024
    } else if gib >= small {
        512
    } else {
        0
    }
}

/// The square a window of `width` × `height` is run at, taken down to
/// [`MAX`] past it ([`factor_for`]): `None` for nothing.
pub fn run_size(width: usize, height: usize) -> Option<usize> {
    factor_for(width, height)?;
    size_for(width.min(MAX), height.min(MAX))
}

/// The side a `width` × `height` window is taken down to for a run at
/// a square of `side` at most ([`MAX`] past it): none where it runs as
/// it is, and an error for nothing. At [`MAX`] a window of any size is
/// taken down to it; below, by no more than [`FACTOR`], so a window past
/// [`FACTOR`] times 512 runs at [`MAX`] alone.
pub fn taken_to(width: usize, height: usize, side: usize) -> Result<Option<usize>> {
    let side = side.min(MAX);
    let long = width.max(height);
    if width == 0 || height == 0 {
        return Err(Error::Shape(format!(
            "remove wants a window, got {width}x{height}"
        )));
    }
    if side < MAX && long > FACTOR * side {
        return Err(Error::Shape(format!(
            "remove at {side} wants a side of 1 to {}, got {width}x{height}",
            FACTOR * side
        )));
    }
    Ok((long > side).then_some(side))
}

/// How long a removal about to run waits for its UNet being opened
/// ahead ([`prepare`]) to land before it counts it as not open: a Mac's
/// WebGPU takes tens of seconds, and a hung open never holds the worker.
const OPEN_WAIT: std::time::Duration = std::time::Duration::from_secs(120);

/// Whether the UNet for a removal by `steps` at `size`, about to run,
/// is open now, held for a queue or by the [`Memory`] mode: its weights
/// are on the card already. One being opened ahead ([`prepare`]) is
/// waited for first, up to a bound.
pub fn unet_held(store: &Store, steps: Steps, size: usize) -> bool {
    unet_slot().wait_open(&unet_path(store, steps, size), OPEN_WAIT)
}

/// A UNet opened ahead of a removal since this was last asked: the
/// card is given back after it as after a fill, so one opened for a
/// fill then undone does not stay held.
static OPENED_AHEAD: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Whether a UNet was opened ahead since this was last asked, taken.
pub fn take_prepared() -> bool {
    OPENED_AHEAD.swap(false, std::sync::atomic::Ordering::SeqCst)
}

/// The last removal fitted had no room to keep a UNet at [`PREPARED`]
/// open ([`no_room_ahead`]): the next is not opened ahead ([`prepare`]),
/// as it would be let go again before the encoder.
static NO_ROOM_AHEAD: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Whether a UNet for removals by `steps` at a size other than `size`
/// is held or being opened: a queue's, which a removal at `size` does
/// not run.
pub fn unet_held_elsewhere(store: &Store, steps: Steps, size: usize) -> bool {
    SIZES
        .into_iter()
        .filter(|&s| s != size)
        .any(|s| unet_slot().holds(&unet_path(store, steps, s)))
}

/// The UNet held open between removals let go, whatever the [`Memory`]
/// mode: for giving the card back once a queue of fills is done. True
/// when one went.
pub fn let_go_unet() -> bool {
    unet_slot().let_go_unless(|_| false)
}

/// Whether a UNet is held between removals, open, lent, or being opened.
pub fn unet_open() -> bool {
    unet_slot().holds_any()
}

/// The UNet's weights on the card, 5.1 GB.
pub const UNET_ON_CARD: u64 = 47 * (1 << 30) / 10;

/// Room kept over what a model asks of the card before it is begun.
pub const CARD_MARGIN: u64 = (1 << 30) / 2;

/// What the remove knows of the machine it runs on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Machine {
    /// The bytes the GPU has: the machine's physical memory on unified
    /// memory, the card's own on a discrete one, or `None` when the
    /// system or the backend will not say.
    pub memory: Option<u64>,
    /// Whether the GPU shares that memory ([`runtime::webgpu_unified`]),
    /// or `None` when no GPU adapter answered.
    pub unified: Option<bool>,
    /// What a discrete card's memory was read from, for the log.
    pub source: Option<&'static str>,
}

impl Machine {
    /// The machine this runs on: on unified memory, or with no adapter
    /// to ask, the machine's memory, the models' share of it on unified
    /// memory off Apple's hardware ([`Machine::sized`]); on a discrete
    /// card the card's own, as the backend under wgpu says it
    /// ([`runtime::webgpu_memory`]).
    pub fn here() -> Self {
        let unified = runtime::webgpu_unified();
        if unified == Some(false) {
            let read = runtime::webgpu_memory_read();
            Machine {
                memory: read.map(|(bytes, _)| bytes),
                unified,
                source: read.map(|(_, from)| from),
            }
        } else {
            let physical = crate::ram::physical();
            let machine = Machine::sized(physical, unified, APPLE);
            if machine.source.is_some() {
                let gib = |b: Option<u64>| b.unwrap_or(0) as f64 / (1u64 << 30) as f64;
                log::info!(
                    "remove: {:.1} GiB of the machine's {:.1} GiB counted as the GPU's on unified memory, half; each fill's room is read from what the system could give then",
                    gib(machine.memory),
                    gib(physical)
                );
            }
            machine
        }
    }

    /// A machine whose GPU is on its memory (`unified`), or that no
    /// adapter answered for, of `physical` bytes: on unified memory off
    /// Apple's hardware (`apple`) the models' share of it
    /// ([`crate::ram::unified_share`]), named in [`Machine::source`]; on a
    /// Mac, or with no adapter, the whole, as before. What the system
    /// could give is not read here, so a moment of pressure at the load
    /// does not hold the remove small for the session: each fill reads
    /// it ([`Remove::fit_to`]). A Mac's way is fitted to the room at each
    /// fill as well ([`fits_room`]).
    pub fn sized(physical: Option<u64>, unified: Option<bool>, apple: bool) -> Self {
        let capped = unified == Some(true) && !apple;
        Machine {
            memory: physical.map(|p| {
                if capped {
                    crate::ram::unified_share(p)
                } else {
                    p
                }
            }),
            unified,
            source: capped.then_some(UNIFIED_SHARE_SAID),
        }
    }

    /// Its memory in whole GiB, as the bounds of [`policy`] and
    /// [`queued_up_to`] read it: to the nearest, which is how a machine's
    /// memory is sold and how its bounds were set, a GiB or two under
    /// what a machine reports; but the models' share, which is no size
    /// anything is sold at, cut down to the GiB, so a share is compared
    /// with a bound as it is and never rounded over it. A 32 GB machine
    /// reports 30 to 31 GiB and keeps the UNet open on its share; one
    /// whose firmware sets 2 GB or more aside for an integrated GPU, as
    /// a 780M's can, reports under 30 and runs one session at a time.
    fn gib(&self) -> Option<u64> {
        let b = self.memory?;
        Some(if self.share().is_some() {
            b >> 30
        } else {
            b.saturating_add(1 << 29) >> 30
        })
    }

    /// The models' share this machine was sized to on unified memory
    /// ([`Machine::sized`]), none for a Mac's, a card's, or a machine
    /// no adapter answered for.
    pub fn share(&self) -> Option<u64> {
        self.memory
            .filter(|_| self.unified == Some(true) && self.source == Some(UNIFIED_SHARE_SAID))
    }
}

/// What a unified machine's memory, for the remove, was read as off
/// Apple's hardware ([`Machine::sized`]), for the log.
pub const UNIFIED_SHARE_SAID: &str =
    "the models' share: half the machine, and no more than the system could give";

/// How the remove uses the card, and why, for the log.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Policy {
    pub memory: Memory,
    pub vae: Vae,
    pub why: String,
}

/// Where a unified machine keeps the UNet open, where it runs the
/// decoder whole as well, and where it keeps all three open, in GiB as
/// the system reports them, to the nearest: a 16, 24, or 32 GB machine
/// can report a little under, the kernel's and the firmware's share
/// taken out, so the bounds sit a GiB or two below the sizes they
/// stand for.
const UNET_FROM: u64 = 15;
const WHOLE_FROM: u64 = 23;
const ALL_FROM: u64 = 30;

/// How the remove uses the card on `machine`, with what the
/// environment's `GREYCARD_REMOVE_RESIDENT` and `GREYCARD_REMOVE_TILED`
/// ask for over it. On unified memory the card's memory is the
/// machine's: from 16 GB the UNet stays open, from 24 GB the decoder
/// runs whole as well (a 24 GB Mac decoded whole with all three open),
/// and from 32 GB all three stay open; off Apple's hardware that memory
/// is the models' share of the machine ([`Machine::sized`]), so it is
/// a 32 GB machine that keeps the UNet open there, and a 64 GB one all
/// three. A discrete card, its memory
/// read or not, and a machine that will not say, keep to one at a time
/// with the decoder in tiles, about 7 GB at 1024: on a card ONNX
/// Runtime's buffer cache stays alive with a held UNet, so what a mode
/// holds there is not yet known. The log names a card's memory where
/// it was read.
pub fn policy(machine: Option<Machine>, resident: Option<&str>, tiled: Option<&str>) -> Policy {
    const GIB: f64 = (1u64 << 30) as f64;
    let gib = machine.and_then(|m| m.gib());
    let (memory, vae, mut why) = match (machine.map(|m| m.unified), gib) {
        (Some(Some(true)), Some(g)) => {
            let (memory, vae) = if g >= ALL_FROM {
                (Memory::Resident, Vae::Whole)
            } else if g >= WHOLE_FROM {
                (Memory::UnetResident, Vae::Whole)
            } else if g >= UNET_FROM {
                (Memory::UnetResident, Vae::Tiled)
            } else {
                (Memory::OneAtATime, Vae::DEFAULT)
            };
            let why = match machine.filter(|m| m.share().is_some()) {
                Some(m) => format!(
                    "{:.1} GiB unified ({UNIFIED_SHARE_SAID})",
                    m.memory.unwrap_or(0) as f64 / GIB
                ),
                None => format!("{g} GiB unified"),
            };
            (memory, vae, why)
        }
        (Some(Some(true)), None) => (
            Memory::OneAtATime,
            Vae::DEFAULT,
            "unified, its memory not known".to_string(),
        ),
        (Some(Some(false)), _) => {
            let from = machine.and_then(|m| m.source).unwrap_or("the backend");
            let why = match machine.and_then(|m| m.memory) {
                Some(b) => format!(
                    "a discrete card's {:.1} GiB from {from}, held to one at a time",
                    b as f64 / GIB
                ),
                None => "a discrete card, its memory not known".to_string(),
            };
            (Memory::OneAtATime, Vae::DEFAULT, why)
        }
        (Some(None), _) => (
            Memory::OneAtATime,
            Vae::DEFAULT,
            "no GPU adapter named, its memory not known".to_string(),
        ),
        (None, _) => (
            Memory::OneAtATime,
            Vae::DEFAULT,
            "the machine not asked".to_string(),
        ),
    };
    let memory = match Memory::from_env(resident) {
        Some(m) => {
            why.push_str(&format!(
                ", GREYCARD_REMOVE_RESIDENT={}",
                resident.unwrap_or("")
            ));
            m
        }
        None => memory,
    };
    let vae = match Vae::from_env(tiled) {
        Some(v) => {
            why.push_str(&format!(", GREYCARD_REMOVE_TILED={}", tiled.unwrap_or("")));
            v
        }
        None => vae,
    };
    Policy { memory, vae, why }
}

/// A way of running a removal: which sessions stay open, and how the
/// decoder runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Way {
    pub memory: Memory,
    pub vae: Vae,
}

impl Way {
    /// The ways a unified machine's [`policy`] picks among, the most
    /// held first.
    pub const LADDER: [Way; 4] = [
        Way {
            memory: Memory::Resident,
            vae: Vae::Whole,
        },
        Way {
            memory: Memory::UnetResident,
            vae: Vae::Whole,
        },
        Way {
            memory: Memory::UnetResident,
            vae: Vae::Tiled,
        },
        Way::FRUGAL,
    ];

    /// The way that holds least: one session at a time, the decoder in
    /// tiles.
    pub const FRUGAL: Way = Way {
        memory: Memory::OneAtATime,
        vae: Vae::Tiled,
    };

    /// What a removal at `size` this way takes of unified memory at its
    /// peak, over the editor at rest with nothing of the remove's open;
    /// and, since ONNX Runtime's WebGPU provider keeps the buffers a
    /// session lets go while any other session lives, about what stays
    /// after it while one does. In GiB, at 1024: all three open 11.4
    /// (§421's 12.2 GB); the UNet kept with the decoder whole 9.5, the
    /// owner's 24 GB Mac with a 102 MP frame open going from 13 to 22.5
    /// in the decoder (Activity Monitor's figures, which count in GiB
    /// though it writes GB); the decoder in tiles 8.6, the 1 GB
    /// ([`Vae::Tiled`]) less; one at a time 6.5, the UNet's own steps on
    /// that Mac, and §421's 7 GB.
    ///
    /// At 512 no Mac has been measured. The figures are the card's
    /// (`remove_bench` on an RTX 5070 Ti, `QUEUE_512_CARD`'s), which
    /// at 1024 agree with the Mac's (one at a time 6.6 against 6.5): one
    /// at a time 5.8, the UNet kept 6.6, the decoder whole or in tiles
    /// alike, since a 512 square is one [`TILE`]. All three kept at 512
    /// is not measured anywhere: 8.5 is derived, the UNet kept and the
    /// 1.9 the VAE's sessions add at 1024.
    pub fn peak(self, size: usize) -> u64 {
        const TENTH: u64 = (1 << 30) / 10;
        if size <= TILE {
            return match self.memory {
                Memory::Resident => 85 * TENTH,
                Memory::UnetResident => 66 * TENTH,
                Memory::OneAtATime => 58 * TENTH,
            };
        }
        match (self.memory, self.vae) {
            (Memory::Resident, _) => 114 * TENTH,
            (Memory::UnetResident, Vae::Whole) => 95 * TENTH,
            (Memory::UnetResident, Vae::Tiled) => 86 * TENTH,
            (Memory::OneAtATime, _) => 65 * TENTH,
        }
    }

    /// For the log.
    pub fn words(self) -> &'static str {
        match (self.memory, self.vae) {
            (Memory::Resident, Vae::Whole) => "all three sessions kept open, the decoder whole",
            (Memory::Resident, Vae::Tiled) => "all three sessions kept open, the decoder in tiles",
            (Memory::UnetResident, Vae::Whole) => "the UNet kept open, the decoder whole",
            (Memory::UnetResident, Vae::Tiled) => "the UNet kept open, the decoder in tiles",
            (Memory::OneAtATime, Vae::Whole) => "one session at a time, the decoder whole",
            (Memory::OneAtATime, Vae::Tiled) => "one session at a time, the decoder in tiles",
        }
    }
}

/// This build is for Apple hardware: its unified memory is not capped
/// to the models' share ([`Machine::sized`]).
pub const APPLE: bool = cfg!(target_vendor = "apple");

/// Whether a removal's way is fitted to the memory free beside the
/// editor, the shelf let go for it, and its sessions given back after
/// ([`Remove::fit_to`]): on unified memory (`unified`, as
/// [`runtime::webgpu_unified`] answers), a Mac's or an integrated
/// GPU's on Linux or Windows; never on a card, whose own free figure
/// is read instead. A Mac ran it first (§826); an integrated GPU on
/// Linux or Windows has since issue 450, where a 780M's machine, sized
/// as a card's never was, ran out of memory. There the way is also held
/// to the models' share ([`Machine::sized`]), which reads Windows' half
/// cap on shared GPU memory into it. Linux's MemAvailable leaves out a
/// ZFS ARC the system would give back: such a machine reads pressure
/// early and runs the more frugal ways, never the less.
pub fn fits_room(unified: Option<bool>) -> bool {
    unified == Some(true)
}

/// Whether the UNet may be opened ahead of its removal (`prepare`): off
/// the room's fit always, and on it only while the system could give
/// the UNet's weights and the margin now (`available`, unknown counted
/// as enough). Opened ahead the UNet is taken before the removal's
/// fit lets the shelf's bases go (`Remove::fit_to`'s caller), so short
/// of room the memory goes red while it opens; left to the removal, the
/// shelf goes first.
pub fn opens_ahead(unified: Option<bool>, available: Option<u64>) -> bool {
    !fits_room(unified) || available.is_none_or(|a| a >= UNET_ON_CARD.saturating_add(CARD_MARGIN))
}

/// The way a removal runs on a unified machine with `room` bytes free
/// beside the editor for it (the open frame, the shelf of frames left,
/// the rest the editor holds, and what the frame's own work takes
/// meanwhile counted, the system's share kept out): the machine's own
/// way, `machine`, where its [`Way::peak`] at `size` fits, else the first way down
/// [`Way::LADDER`] from it that fits, else the lowest it may take, which
/// runs whatever is short: nothing is refused for it. Never more than
/// the machine's way. A machine sized to run the decoder whole (24 GB
/// and up) may go down to one session at a time: there it is a large
/// frame that leaves it short, and the UNet kept through the encoder and
/// the decoder is 2.1 GiB the system would swap for (a 102 MP frame on a
/// 24 GB Mac). The UNet's load is then paid by each such removal. One
/// that keeps the UNet with the decoder in tiles (16 GB) stays there: it
/// is short at 24 MP already, and every removal would pay the load.
/// Off unified memory, with the room not known, or with the environment
/// choosing (`forced`), the machine's way, untouched.
pub fn fitted(machine: Way, unified: bool, forced: bool, room: Option<u64>, size: usize) -> Way {
    let Some(room) = room.filter(|_| unified && !forced) else {
        return machine;
    };
    let Some(from) = Way::LADDER.iter().position(|&w| w == machine) else {
        return machine;
    };
    let lowest = if machine.vae == Vae::Whole {
        Way::LADDER.len() - 1
    } else {
        from
    };
    Way::LADDER[from..=lowest]
        .iter()
        .copied()
        .find(|w| w.peak(size) <= room)
        .unwrap_or(Way::LADDER[lowest])
}

/// Whether a UNet opened ahead ([`prepare`]) would be let go before its
/// removal's encoder: with `room` free, the machine's way, `machine`,
/// keeps it and the one fitted ([`fitted`]) at [`PREPARED`], the side it
/// is opened at, does not. Whatever side the removal that read the room
/// ran at: one at 512 may keep its own where a 1024 has not the room.
fn no_room_ahead(machine: Way, room: Option<u64>) -> bool {
    machine.memory.keeps(Part::Unet)
        && !fitted(machine, true, false, room, PREPARED)
            .memory
            .keeps(Part::Unet)
}

/// How the VAE's decoder runs on a square larger than [`TILE`]. The
/// encoder always runs whole: its peak at 1024 is under the UNet's,
/// so tiles would save nothing, and they cost the hole 3.8 dB against
/// the reference, since each tile's group norms see only the tile and
/// the UNet carries the small change in the latents into other detail.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Vae {
    /// The decoder exported at the square's size, whole: at 1024,
    /// after the denoiser, it sets the removal's peak.
    Whole,
    /// The [`TILE`] decoder over overlapping tiles, blended across the
    /// overlap by a linear ramp ([`starts`], [`blend`]): at 1024 the
    /// UNet sets the peak, about 1 GB lower, for 0.6 s more, and the
    /// answer is the whole decoder's to 45 dB.
    Tiled,
}

impl Vae {
    /// What `GREYCARD_REMOVE_TILED` asks for: tiled at `1`, whole at
    /// `0`, and `None` otherwise, for the machine to decide
    /// ([`policy`]).
    pub fn from_env(var: Option<&str>) -> Option<Self> {
        match var {
            Some("1") => Some(Vae::Tiled),
            Some("0") => Some(Vae::Whole),
            _ => None,
        }
    }

    /// Tiled where the card's memory is not known: the same answer to
    /// 45 dB for a gigabyte less at the peak, measured in the editor.
    pub const DEFAULT: Vae = Vae::Tiled;
}

/// One removal's parts, in seconds.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Times {
    /// The square the window was run at.
    pub size: usize,
    /// How far the window was taken down to be run ([`factor_for`]):
    /// 1 at its own pixels.
    pub factor: f32,
    /// Whether the decoder ran over [`TILE`] tiles ([`Vae::Tiled`]).
    pub tiled: bool,
    /// Opening sessions during the removal.
    pub loads: f64,
    /// The encoder's two runs, the image and the image with the hole
    /// blanked.
    pub encode: f64,
    /// The UNet calls, and how many there were.
    pub steps: f64,
    pub unet_calls: usize,
    /// The decoder's run.
    pub decode: f64,
    /// The whole removal, loads included.
    pub total: f64,
    /// How far the decoder's answer outside the hole was from the
    /// picture, and the picture's own detail there ([`Drift`]).
    pub drift: Drift,
    /// What the answer was matched to the picture's level by
    /// ([`level`]).
    pub level: Level,
    /// The gains the fill was brought to the picture's level by across
    /// the hole's edge, `None` where it was not ([`Gains`]).
    pub under: Option<Gains>,
}

/// The decoder's answer outside the hole against the picture: the
/// mean absolute difference, and the window's mean local gradient
/// there, the mean absolute difference of each pixel from its right
/// and lower neighbors (both in 0 to 1, over the three channels); and
/// the normalized correlation of the two on the latents' grid, the
/// means of 8 × 8 blocks mostly outside the hole, each channel about
/// its own mean, or `None` where the picture there is too flat for one
/// to mean anything ([`FLAT`]). A block's mean leaves the grain out,
/// which the VAE does not give back and which correlates with nothing.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Drift {
    pub off: f32,
    pub detail: f32,
    pub correlation: Option<f32>,
}

/// The least correlation of the decoder's answer outside the hole with
/// the picture that is taken for the picture. The drift bound alone
/// lets through a flat answer on a busy low-contrast window and the
/// picture shifted by a few pixels, both off by little on average; an
/// honest answer follows the picture, and either of those does not.
pub const CORRELATION: f32 = 0.5;

/// The standard deviation of the picture's 8 × 8 block means outside
/// the hole, over its channels, under which no correlation is asked:
/// a flat sky has no structure for an answer to follow, and the drift
/// bound is the check there.
pub const FLAT: f32 = 0.005;

/// The side of the blocks the correlation is taken over: a latent's.
const BLOCK: usize = 8;

/// [`Drift`] of `decoded` from `image` where `hole` is zero; zeros
/// with nothing outside the hole.
pub fn drift(image: &Rgbf, hole: &[f32], decoded: &Rgbf) -> Drift {
    let (w, h) = (image.width, image.height);
    let p = |i: usize, c: usize| image.data[i * 3 + c].clamp(0.0, 1.0);
    let (mut off, mut detail, mut n, mut pairs) = (0.0f64, 0.0f64, 0usize, 0usize);
    // Each block's sums outside the hole, the picture's and the
    // answer's by channel, and how many pixels.
    let bw = w.div_ceil(BLOCK);
    let mut blocks = vec![([0.0f64; 3], [0.0f64; 3], 0usize); bw * h.div_ceil(BLOCK)];
    for (i, _) in hole.iter().enumerate().filter(|(_, m)| **m <= 0.0) {
        let (x, y) = (i % w, i / w);
        let b = &mut blocks[(y / BLOCK) * bw + x / BLOCK];
        b.2 += 1;
        for c in 0..3 {
            b.0[c] += f64::from(p(i, c));
            b.1[c] += f64::from(decoded.data[i * 3 + c]);
            off += f64::from((p(i, c) - decoded.data[i * 3 + c]).abs());
            if x + 1 < w {
                detail += f64::from((p(i, c) - p(i + 1, c)).abs());
                pairs += 1;
            }
            if y + 1 < h {
                detail += f64::from((p(i, c) - p(i + w, c)).abs());
                pairs += 1;
            }
        }
        n += 3;
    }
    // The blocks at least half outside the hole, by their means: the
    // sums of the picture's, the answer's, their squares and their
    // product, by channel.
    let mut sums = [[0.0f64; 5]; 3];
    let mut k = 0.0f64;
    for (j, (a, b, count)) in blocks.iter().enumerate() {
        let (bx, by) = (j % bw * BLOCK, j / bw * BLOCK);
        let area = (w - bx).min(BLOCK) * (h - by).min(BLOCK);
        if *count == 0 || 2 * count < area {
            continue;
        }
        k += 1.0;
        for (c, s) in sums.iter_mut().enumerate() {
            let (a, b) = (a[c] / *count as f64, b[c] / *count as f64);
            s[0] += a;
            s[1] += b;
            s[2] += a * a;
            s[3] += b * b;
            s[4] += a * b;
        }
    }
    let (mut cov, mut va, mut vb) = (0.0f64, 0.0f64, 0.0f64);
    if k > 0.0 {
        for s in &sums {
            va += s[2] - s[0] * s[0] / k;
            vb += s[3] - s[1] * s[1] / k;
            cov += s[4] - s[0] * s[1] / k;
        }
    }
    let flat = k < 2.0 || (va.max(0.0) / (3.0 * k)).sqrt() < f64::from(FLAT);
    Drift {
        off: if n > 0 { (off / n as f64) as f32 } else { 0.0 },
        detail: if pairs > 0 {
            (detail / pairs as f64) as f32
        } else {
            0.0
        },
        // A flat answer on a picture that is not has no variance, and
        // correlates with it not at all.
        correlation: (!flat).then(|| {
            if vb <= 1e-12 {
                0.0
            } else {
                (cov / (va * vb).sqrt()) as f32
            }
        }),
    }
}

/// How a hole is taken to the latents' grid, one latent for each 8 × 8
/// block.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pool {
    /// A latent is in the hole when any pixel of its block is, so a
    /// stroke thinner than 8 pixels is never missed.
    Any,
    /// The block's top left pixel, as diffusers' nearest resize does:
    /// for matching its reference.
    TopLeft,
}

/// How a removal is run: our way, or the reference pipeline's, which
/// the parity tests match.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Pipeline {
    /// The hole taken to the latents by [`Pool::Any`], and the sampler
    /// started from the window with the hole filled from round it
    /// ([`prefilled`]).
    Ours,
    /// diffusers' SDXL inpainting as RORem runs it: [`Pool::TopLeft`],
    /// and the sampler started from the window as it is, the object
    /// to be removed in it.
    Reference,
}

impl Pipeline {
    fn pool(self) -> Pool {
        match self {
            Pipeline::Ours => Pool::Any,
            Pipeline::Reference => Pool::TopLeft,
        }
    }
}

/// The window mirrored out to a `size` square as the encoder takes it
/// ([`squared`]): the picture the sampler's start latents are made from,
/// the picture with the hole blanked the UNet is conditioned on, and the
/// hole. Our start is the window with the hole filled from round it
/// ([`prefilled`]), so nothing of what the hole covers is in it; the
/// reference's is the window itself.
fn inputs(
    image: &Rgbf,
    hole: &[f32],
    size: usize,
    pipeline: Pipeline,
) -> (Vec<f32>, Vec<f32>, Vec<bool>) {
    match pipeline {
        Pipeline::Ours => squared(&prefilled(image, hole), hole, size),
        Pipeline::Reference => squared(image, hole, size),
    }
}

/// The square a window of `width` × `height` is run at: the smaller
/// export that holds it, or `None` past [`MAX`] or for nothing.
pub fn size_for(width: usize, height: usize) -> Option<usize> {
    let side = width.max(height);
    if width == 0 || height == 0 {
        return None;
    }
    SIZES.into_iter().find(|&s| side <= s)
}

/// The Euler discrete schedule RORem ships with (scaled linear betas
/// from 0.00085 to 0.012 over 1000 training steps, leading spacing,
/// offset 1), `steps` long and entered at `strength`: the timesteps
/// run, and their sigmas with a final zero.
pub fn schedule(steps: usize, strength: f64) -> (Vec<f32>, Vec<f32>) {
    let (acp, train) = (alphas_cumprod(), TRAIN);
    let ratio = train / steps;
    let all: Vec<usize> = (0..steps).rev().map(|i| i * ratio + 1).collect();
    let start = steps - ((steps as f64 * strength) as usize).min(steps);
    let ts = &all[start..];
    let mut sigmas: Vec<f32> = ts
        .iter()
        .map(|&t| ((1.0 - acp[t]) / acp[t]).sqrt() as f32)
        .collect();
    sigmas.push(0.0);
    (ts.iter().map(|&t| t as f32).collect(), sigmas)
}

/// The training schedule's cumulative products of the alphas: scaled
/// linear betas from 0.00085 to 0.012 over [`TRAIN`] steps.
fn alphas_cumprod() -> Vec<f64> {
    let (b0, b1) = (0.00085f64.sqrt(), 0.012f64.sqrt());
    let mut acp = Vec::with_capacity(TRAIN);
    let mut prod = 1.0f64;
    for i in 0..TRAIN {
        let b = b0 + (b1 - b0) * i as f64 / (TRAIN - 1) as f64;
        prod *= 1.0 - b * b;
        acp.push(prod);
    }
    acp
}

/// diffusers' `LCMScheduler` (Luo et al., Latent Consistency Models,
/// 2023) over the same training schedule, as the inpainting pipeline
/// runs it: `steps` timesteps picked evenly from every 20th of the
/// training steps, from 999 down ([`LCM_ORIGINAL`]), then cut at
/// `strength` as [`schedule`] is. At 4 and 0.99 that is 999, 759, 499,
/// and 259, the first skipped.
pub struct Lcm {
    /// The timesteps run.
    pub timesteps: Vec<usize>,
    acp: Vec<f64>,
}

impl Lcm {
    pub fn new(steps: usize, strength: f64) -> Self {
        let k = TRAIN / LCM_ORIGINAL;
        // 19, 39, ..., 999, from the top.
        let origin: Vec<usize> = (1..=LCM_ORIGINAL).rev().map(|i| i * k - 1).collect();
        let all: Vec<usize> = (0..steps)
            .map(|i| origin[i * origin.len() / steps])
            .collect();
        let start = steps - ((steps as f64 * strength) as usize).min(steps);
        Self {
            timesteps: all[start..].to_vec(),
            acp: alphas_cumprod(),
        }
    }

    /// The cumulative alpha at the `i`th timestep run.
    pub fn alpha(&self, i: usize) -> f64 {
        self.acp[self.timesteps[i]]
    }

    /// The image's latents noised to the first timestep, as
    /// `add_noise` does: √ᾱ z + √(1 − ᾱ) ε.
    pub fn start(&self, latents: &[f32], noise: &[f32]) -> Vec<f32> {
        let a = self.alpha(0);
        let (s, n) = (a.sqrt() as f32, (1.0 - a).sqrt() as f32);
        latents
            .iter()
            .zip(noise)
            .map(|(z, e)| s * z + n * e)
            .collect()
    }

    /// The `i`th step: the clean latents predicted from the UNet's
    /// noise `eps`, through the consistency boundary's scalings, then
    /// noised again to the next timestep with `noise`; the last step
    /// gives the prediction alone and takes no noise.
    pub fn step(&self, i: usize, x: &mut [f32], eps: &[f32], noise: Option<&[f32]>) {
        let a = self.alpha(i);
        let t = self.timesteps[i] as f64 * LCM_TIME_SCALE;
        let sd2 = LCM_SIGMA_DATA * LCM_SIGMA_DATA;
        let c_skip = (sd2 / (t * t + sd2)) as f32;
        let c_out = (t / (t * t + sd2).sqrt()) as f32;
        let (sa, sb) = (a.sqrt() as f32, (1.0 - a).sqrt() as f32);
        let next = (i + 1 < self.timesteps.len()).then(|| self.alpha(i + 1));
        for (k, (v, e)) in x.iter_mut().zip(eps).enumerate() {
            let x0 = (*v - sb * e) / sa;
            let denoised = c_out * x0 + c_skip * *v;
            *v = match (next, noise) {
                (Some(an), Some(n)) => {
                    an.sqrt() as f32 * denoised + (1.0 - an).sqrt() as f32 * n[k]
                }
                _ => denoised,
            };
        }
    }
}

/// The sampler, a step at a time: its latents between two steps are
/// all it carries, so a removal can be put aside there ([`Partway`]).
enum Sampler {
    /// The timesteps, and their sigmas with a final zero.
    Euler(Vec<f32>, Vec<f32>),
    Lcm(Lcm),
}

impl Sampler {
    fn new(steps: Steps) -> Self {
        match steps {
            Steps::Euler25 => {
                let (ts, sigmas) = schedule(STEPS, STRENGTH);
                Sampler::Euler(ts, sigmas)
            }
            Steps::Lcm4 => Sampler::Lcm(Lcm::new(LCM_STEPS, STRENGTH)),
        }
    }

    /// How many steps, a UNet call each.
    fn calls(&self) -> usize {
        match self {
            Sampler::Euler(ts, _) => ts.len(),
            Sampler::Lcm(lcm) => lcm.timesteps.len(),
        }
    }

    /// The latents the first step starts from.
    fn start(&self, latents: &[f32], noise: &[f32]) -> Vec<f32> {
        match self {
            Sampler::Euler(_, sigmas) => latents
                .iter()
                .zip(noise)
                .map(|(z, e)| z + e * sigmas[0])
                .collect(),
            Sampler::Lcm(lcm) => lcm.start(latents, &noise[..latents.len()]),
        }
    }

    /// The `i`th step on `x`.
    fn step(
        &self,
        i: usize,
        x: &mut [f32],
        noise: &[f32],
        mut unet: impl FnMut(&[f32], f32) -> Result<Vec<f32>>,
    ) -> Result<()> {
        let n = x.len();
        let check = |eps: &[f32]| {
            if eps.len() == n {
                Ok(())
            } else {
                Err(Error::Shape(format!("{} values from the UNet", eps.len())))
            }
        };
        match self {
            Sampler::Euler(ts, sigmas) => {
                let scale = 1.0 / (sigmas[i] * sigmas[i] + 1.0).sqrt();
                let input: Vec<f32> = x.iter().map(|&v| v * scale).collect();
                let eps = unet(&input, ts[i])?;
                check(&eps)?;
                let dt = sigmas[i + 1] - sigmas[i];
                for (v, e) in x.iter_mut().zip(&eps) {
                    *v += dt * e;
                }
            }
            Sampler::Lcm(lcm) => {
                let eps = unet(x, lcm.timesteps[i] as f32)?;
                check(&eps)?;
                let fresh = (i + 1 < self.calls()).then(|| &noise[(i + 1) * n..(i + 2) * n]);
                lcm.step(i, x, &eps, fresh);
            }
        }
        Ok(())
    }
}

/// Whether `noise` is what `steps` takes over `n` latents
/// ([`Steps::noises`]).
fn noise_fits(steps: Steps, n: usize, noise: &[f32]) -> Result<()> {
    if noise.len() != steps.noises() * n {
        return Err(Error::Shape(format!(
            "{} noise values for {} latents and {steps:?}",
            noise.len(),
            n
        )));
    }
    Ok(())
}

/// The sampler's loop, from the image's latents (scaled) and `noise`
/// ([`Steps::noises`] latents of it, one after another) to the clean
/// latents, with `unet` answering the noise for the model's input and
/// a timestep.
pub fn sample(
    steps: Steps,
    latents: &[f32],
    noise: &[f32],
    mut unet: impl FnMut(&[f32], f32) -> Result<Vec<f32>>,
) -> Result<Vec<f32>> {
    noise_fits(steps, latents.len(), noise)?;
    let sampler = Sampler::new(steps);
    let mut x = sampler.start(latents, noise);
    for i in 0..sampler.calls() {
        sampler.step(i, &mut x, noise, &mut unet)?;
    }
    Ok(x)
}

/// `n` standard normals from `seed`: SplitMix64 (Steele, Lea, and
/// Flood, 2014) for the uniforms, two a normal through Box-Muller's
/// cosine, as the develop's grain makes its own.
pub fn normals(n: usize, seed: u64) -> Vec<f32> {
    let mut state = seed;
    let mut next = move || {
        state = state.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = state;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^= z >> 31;
        ((z >> 11) as f64 + 0.5) / (1u64 << 53) as f64
    };
    (0..n)
        .map(|_| {
            let (u, v) = (next(), next());
            ((-2.0 * u.ln()).sqrt() * (std::f64::consts::TAU * v).cos()) as f32
        })
        .collect()
}

/// The hole of a `size` square taken to the latents' grid, `size / 8`
/// on a side, by `pool`.
pub fn latent_mask(hole: &[bool], size: usize, pool: Pool) -> Vec<f32> {
    let l = size / 8;
    (0..l * l)
        .map(|i| {
            let (x, y) = (i % l * 8, i / l * 8);
            let inside = match pool {
                Pool::TopLeft => hole[y * size + x],
                Pool::Any => {
                    (y..y + 8).any(|yy| hole[yy * size + x..yy * size + x + 8].contains(&true))
                }
            };
            if inside { 1.0 } else { 0.0 }
        })
        .collect()
}

/// Where tiles of `tile` start along a side of `len` so that
/// neighbors overlap by at least `overlap`: evenly spaced from 0 to
/// `len - tile`, on the latents' grid. One tile when it holds the side.
pub fn starts(len: usize, tile: usize, overlap: usize) -> Vec<usize> {
    debug_assert!(overlap < tile);
    if len <= tile {
        return vec![0];
    }
    let n = (len - overlap).div_ceil(tile - overlap);
    let span = len - tile;
    (0..n).map(|i| span * i / (n - 1) / 8 * 8).collect()
}

/// The weight of the `i`th sample of the `k`th of tiles of `tile`
/// starting at `starts` along a side: rising linearly across its
/// overlap with the tile before, falling across its overlap with the
/// one after, 1 elsewhere. Where two tiles overlap their weights sum
/// to 1, as long as a tile overlaps only its neighbors (`overlap` at
/// most half of `tile`); [`blend`] divides by the total either way.
fn ramp(starts: &[usize], k: usize, tile: usize, i: usize) -> f32 {
    let mut w = 1.0f32;
    if k > 0 {
        let up = (starts[k - 1] + tile).saturating_sub(starts[k]);
        if up > 0 {
            w = w.min((i as f32 + 0.5) / up as f32);
        }
    }
    if let Some(&next) = starts.get(k + 1) {
        let down = (starts[k] + tile).saturating_sub(next);
        if down > 0 {
            w = w.min(((tile - i) as f32 - 0.5) / down as f32);
        }
    }
    w
}

/// A `tile` square at (`x0`, `y0`) of planar `channels` × `side`
/// squares.
fn crop(
    planes: &[f32],
    channels: usize,
    side: usize,
    x0: usize,
    y0: usize,
    tile: usize,
) -> Vec<f32> {
    let mut out = Vec::with_capacity(channels * tile * tile);
    for c in 0..channels {
        for y in y0..y0 + tile {
            let row = c * side * side + y * side + x0;
            out.extend_from_slice(&planes[row..row + tile]);
        }
    }
    out
}

/// A planar `channels` × `side` square made of `run`'s answers for
/// the `tile` squares at `xs` × `ys` (in the answer's units), each
/// `channels` × `tile` × `tile`, weighted by the product of their
/// [`ramp`]s and divided by the weights' sum: the tiled VAE's blend,
/// diffusers' (`AutoencoderKL`'s tiled decode) with each overlap
/// ramped from both sides. Zero where no tile reaches.
pub fn blend(
    side: usize,
    channels: usize,
    tile: usize,
    xs: &[usize],
    ys: &[usize],
    mut run: impl FnMut(usize, usize) -> Result<Vec<f32>>,
) -> Result<Vec<f32>> {
    let n = side * side;
    let mut sum = vec![0.0f32; channels * n];
    let mut weight = vec![0.0f32; n];
    let ramps =
        |starts: &[usize], k| -> Vec<f32> { (0..tile).map(|i| ramp(starts, k, tile, i)).collect() };
    for (ky, &y0) in ys.iter().enumerate() {
        let wy = ramps(ys, ky);
        for (kx, &x0) in xs.iter().enumerate() {
            let wx = ramps(xs, kx);
            let t = run(x0, y0)?;
            if t.len() != channels * tile * tile {
                return Err(Error::Shape(format!(
                    "{} values for a tile of {tile}",
                    t.len()
                )));
            }
            for y in 0..tile {
                for x in 0..tile {
                    let w = wy[y] * wx[x];
                    let d = (y0 + y) * side + x0 + x;
                    weight[d] += w;
                    for c in 0..channels {
                        sum[c * n + d] += w * t[c * tile * tile + y * tile + x];
                    }
                }
            }
        }
    }
    for (d, &w) in weight.iter().enumerate().filter(|(_, w)| **w > 0.0) {
        for c in 0..channels {
            sum[c * n + d] /= w;
        }
    }
    Ok(sum)
}

/// The window mirrored out to a `size` square, as the model takes it:
/// the picture in -1 to 1, the same with the hole blanked to 0, both
/// planar, and the hole (any nonzero value), the hole mirrored too so
/// nothing under it shows as known in the margin.
fn squared(image: &Rgbf, hole: &[f32], size: usize) -> (Vec<f32>, Vec<f32>, Vec<bool>) {
    let (w, h) = (image.width, image.height);
    let n = size * size;
    let mut picture = vec![0.0f32; 3 * n];
    let mut masked = vec![0.0f32; 3 * n];
    let mut mask = vec![false; n];
    for y in 0..size {
        let sy = mirror(y, h);
        for x in 0..size {
            let s = sy * w + mirror(x, w);
            let d = y * size + x;
            let m = hole[s] > 0.0;
            mask[d] = m;
            for c in 0..3 {
                let v = image.data[s * 3 + c].clamp(0.0, 1.0) * 2.0 - 1.0;
                picture[c * n + d] = v;
                masked[c * n + d] = if m { 0.0 } else { v };
            }
        }
    }
    (picture, masked, mask)
}

/// The decoder's planar square in -1 to 1, cut back to `width` ×
/// `height` in 0 to 1.
fn cut(planes: &[f32], size: usize, width: usize, height: usize) -> Result<Rgbf> {
    let n = size * size;
    if planes.len() != 3 * n {
        return Err(Error::Shape(format!(
            "the decoder gave {} values for {size}",
            planes.len()
        )));
    }
    let mut data = Vec::with_capacity(width * height * 3);
    for y in 0..height {
        for x in 0..width {
            for c in 0..3 {
                let v = planes[c * n + y * size + x];
                data.push(((v + 1.0) * 0.5).clamp(0.0, 1.0));
            }
        }
    }
    Ok(Rgbf::new(width, height, data))
}

/// `image` with `decoded` put in under `hole`, weighted by its values
/// (in 0 to 1; the retouch's hole is 0 or 1 and its blend feathers),
/// the rest the picture clamped to 0 to 1 as [`implausible`] reads it.
/// The decoder's answer is first brought to the picture's level round
/// the hole ([`level`]), so the fill does not sit darker than its
/// surround where the blend feathers it in; a deep hole whose surround
/// is one smooth surface is then made that surface ([`surfaced`]); and
/// then its hole to the picture's level across the hole's edge, so a
/// level the UNet set for the whole hole does not show either
/// ([`Gains`]), and its middle
/// to the smooth surface round it where it has one ([`evened`]); last,
/// its chroma is smoothed where it is mottled past the picture's round
/// it ([`mottle`]).
/// [`Error::Implausible`] when the decoder's answer outside the hole
/// strays from the picture by more than [`bound`] allows for its
/// detail ([`drift`]), correlates with it under [`CORRELATION`], or is
/// not finite: what a card out of memory gives.
pub fn composite(image: &Rgbf, hole: &[f32], decoded: &Rgbf) -> Result<Rgbf> {
    leveled(image, hole, decoded).map(|(out, _, _)| out)
}

/// [`composite`], the [`Level`] it matched the answer by, and the
/// gains it put under the hole ([`seam::matched`]).
fn leveled(image: &Rgbf, hole: &[f32], decoded: &Rgbf) -> Result<(Rgbf, Level, Option<Gains>)> {
    if decoded.data.iter().any(|v| !v.is_finite()) {
        return Err(Error::Implausible("the removal is not finite".into()));
    }
    let d = drift(image, hole, decoded);
    if d.off > bound(d.detail) {
        return Err(Error::Implausible(format!(
            "the picture outside the hole came back as something else (off by {:.3} on average, where its detail is {:.3})",
            d.off, d.detail
        )));
    }
    if let Some(r) = d.correlation.filter(|&r| r.is_nan() || r < CORRELATION) {
        return Err(Error::Implausible(format!(
            "the picture outside the hole came back as something else (a correlation of {r:.3} with it)"
        )));
    }
    let matched = level(image, hole, decoded);
    let (decoded, surface) = surface::surfaced(image, hole, &matched.apply(decoded));
    if let Some(s) = surface {
        log::info!(
            "remove: the fill made from the smooth surface round it ({:.0}% of it), fitted to {:.4} in blocks of {}, {:.0}% of the surround",
            100.0 * s.strength,
            s.spread,
            s.block,
            100.0 * s.share
        );
    }
    let (decoded, under) = seam::matched(image, hole, &decoded);
    let (decoded, evened) = middle::evened(image, hole, &decoded);
    if let Some(m) = evened {
        log::info!(
            "remove: the fill's middle brought to the smooth surface round it, by up to {:.1}%, mean gains {:.3}, {:.3}, and {:.3} in R, G, and B",
            100.0 * m.largest,
            m.mean[0],
            m.mean[1],
            m.mean[2]
        );
    }
    let (decoded, smoothed) = mottle::smoothed(image, hole, &decoded);
    if let Some(s) = smoothed {
        log::info!(
            "remove: the fill's chroma over the picture's round it at the latents' scale, smoothed by {:.2} and {:.2} on the two chroma axes",
            s.amount[0],
            s.amount[1]
        );
    }
    let mut data = Vec::with_capacity(image.data.len());
    for (i, &m) in hole.iter().enumerate() {
        let a = m.clamp(0.0, 1.0);
        for c in 0..3 {
            let (p, d) = (
                image.data[i * 3 + c].clamp(0.0, 1.0),
                decoded.data[i * 3 + c],
            );
            data.push(if m <= 0.0 { p } else { p + (d - p) * a });
        }
    }
    let out = Rgbf::new(image.width, image.height, data);
    if let Some(why) = implausible(image, hole, &out) {
        return Err(Error::Implausible(why));
    }
    Ok((out, matched, under))
}

/// How wide the ring round the hole is that the decoder's answer is
/// matched to the picture in ([`level`]), in the run's pixels.
pub const RING: usize = 24;

/// The radius of the box blur both are low-passed with before the
/// match, so the grain and the model's own texture stay out of it.
const LOWPASS: usize = 8;

/// The least spread (standard deviation) of the answer's low-passed
/// values in the ring, per channel, for a gain to be fitted; under it
/// only an offset is. The fp16 decoder's error is an offset, and on a
/// ring of little tonal range the slope is the model's texture: on
/// three real windows a gain fitted on each half of the ring agreed
/// within 0.01 where the half's spread was 0.11 or more and drifted
/// 0.03 apart at 0.07. Where the ring spans a range the red gain came
/// out 1.03 to 1.04 on all three, the decoder flattening red a little.
const SPREAD: f64 = 0.1;

/// The least ring, in boxes of the low-pass ([`LOWPASS`], 17 a side,
/// about one independent sample each), for a gain to be fitted: a
/// slope from a dozen samples is noise.
const SAMPLES: usize = 16;

/// The gains a fit may give; one past them is taken for a bad fit and
/// the channel matched by its offset alone. The fitted gains on real
/// windows were 0.99 to 1.06.
const GAINS: (f64, f64) = (0.9, 1.1);

/// A per-channel gain and offset that takes the decoder's answer to
/// the picture's level: `picture ≈ gain × answer + offset`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Level {
    pub gain: [f32; 3],
    pub offset: [f32; 3],
}

impl Default for Level {
    fn default() -> Self {
        Self::NONE
    }
}

impl Level {
    /// No change.
    pub const NONE: Level = Level {
        gain: [1.0; 3],
        offset: [0.0; 3],
    };

    /// `image` taken through the gain and offset, clamped to 0 to 1.
    pub fn apply(&self, image: &Rgbf) -> Rgbf {
        if *self == Self::NONE {
            return image.clone();
        }
        let data = image
            .data
            .iter()
            .enumerate()
            .map(|(i, &v)| (v * self.gain[i % 3] + self.offset[i % 3]).clamp(0.0, 1.0))
            .collect();
        Rgbf::new(image.width, image.height, data)
    }
}

/// The pixels outside `hole` (nonzero is in it) within `r` of it, a
/// square's reach, in a `width` × `height` window.
pub fn ring(hole: &[f32], width: usize, height: usize, r: usize) -> Vec<bool> {
    // Dilate by a square: along rows, then along columns, each by the
    // nearest hole pixel's distance in a forward and a backward sweep.
    let reach = |len: usize, at: &dyn Fn(usize) -> bool| -> Vec<bool> {
        let mut near = vec![usize::MAX; len];
        let mut last = None;
        for (i, n) in near.iter_mut().enumerate() {
            if at(i) {
                last = Some(i);
            }
            if let Some(l) = last {
                *n = i - l;
            }
        }
        last = None;
        for i in (0..len).rev() {
            if at(i) {
                last = Some(i);
            }
            if let Some(l) = last {
                near[i] = near[i].min(l - i);
            }
        }
        near.iter().map(|&d| d <= r).collect()
    };
    let mut rows = vec![false; width * height];
    for y in 0..height {
        let row = reach(width, &|x| hole[y * width + x] > 0.0);
        rows[y * width..(y + 1) * width].copy_from_slice(&row);
    }
    let mut out = vec![false; width * height];
    for x in 0..width {
        let col = reach(height, &|y| rows[y * width + x]);
        for (y, &c) in col.iter().enumerate() {
            out[y * width + x] = c && hole[y * width + x] <= 0.0;
        }
    }
    out
}

/// `image`'s channels box-blurred by `radius` over the pixels `known`
/// marks, each the mean of the known pixels round it (0 where none is).
fn known_blur(image: &Rgbf, known: &[bool], radius: usize) -> Vec<[f64; 3]> {
    let (w, h) = (image.width, image.height);
    // A summed-area table of the values and of the count, one wider and
    // taller than the window.
    let stride = w + 1;
    let mut table = vec![[0.0f64; 4]; stride * (h + 1)];
    for y in 0..h {
        let mut row = [0.0f64; 4];
        for x in 0..w {
            let i = y * w + x;
            if known[i] {
                for (r, v) in row.iter_mut().zip(&image.data[i * 3..i * 3 + 3]) {
                    *r += f64::from(v.clamp(0.0, 1.0));
                }
                row[3] += 1.0;
            }
            let above = table[y * stride + x + 1];
            table[(y + 1) * stride + x + 1] = std::array::from_fn(|k| above[k] + row[k]);
        }
    }
    let mut out = vec![[0.0f64; 3]; w * h];
    for y in 0..h {
        let (y0, y1) = (y.saturating_sub(radius), (y + radius + 1).min(h));
        for x in 0..w {
            let (x0, x1) = (x.saturating_sub(radius), (x + radius + 1).min(w));
            let s: [f64; 4] = std::array::from_fn(|k| {
                table[y1 * stride + x1][k] - table[y0 * stride + x1][k] - table[y1 * stride + x0][k]
                    + table[y0 * stride + x0][k]
            });
            if s[3] > 0.0 {
                out[y * w + x] = [s[0] / s[3], s[1] / s[3], s[2] / s[3]];
            }
        }
    }
    out
}

/// The gain and offset that take `decoded` to `image`'s level, fitted
/// by least squares per channel over the [`RING`] round `hole`, both
/// low-passed over the known pixels alone ([`LOWPASS`]): the fp16 VAE
/// gives the window back a little darker than it went in, and the
/// blend would show that as a dark rim round the fill and the fill
/// itself low. An offset alone by default, the mean difference over the
/// ring; a gain and offset by least squares only where the ring spans
/// a wide range ([`SPREAD`]) over enough samples ([`SAMPLES`]), and
/// where that gain falls outside [`GAINS`], logged, the offset alone
/// again. [`Level::NONE`] with no ring (no hole, or no known pixel
/// round it).
pub fn level(image: &Rgbf, hole: &[f32], decoded: &Rgbf) -> Level {
    let (w, h) = (image.width, image.height);
    let ring = ring(hole, w, h, RING);
    let n = ring.iter().filter(|&&r| r).count();
    if n == 0 || decoded.width != w || decoded.height != h {
        return Level::NONE;
    }
    let known: Vec<bool> = hole.iter().map(|&m| m <= 0.0).collect();
    let (a, b) = (
        known_blur(decoded, &known, LOWPASS),
        known_blur(image, &known, LOWPASS),
    );
    let mut level = Level::NONE;
    for c in 0..3 {
        let (mut sx, mut sy, mut sxx, mut sxy) = (0.0f64, 0.0f64, 0.0f64, 0.0f64);
        for (i, _) in ring.iter().enumerate().filter(|(_, r)| **r) {
            let (x, y) = (a[i][c], b[i][c]);
            sx += x;
            sy += y;
            sxx += x * x;
            sxy += x * y;
        }
        let k = n as f64;
        let (mx, my) = (sx / k, sy / k);
        let var = sxx / k - mx * mx;
        let wide = var >= SPREAD * SPREAD && n >= SAMPLES * (2 * LOWPASS + 1).pow(2);
        let fitted = if wide { (sxy / k - mx * my) / var } else { 1.0 };
        let gain = if (GAINS.0..=GAINS.1).contains(&fitted) {
            fitted
        } else {
            log::info!(
                "remove: a gain of {fitted:.3} on channel {c} round the hole is past {:?}; matched by the offset alone",
                GAINS
            );
            1.0
        };
        level.gain[c] = gain as f32;
        level.offset[c] = (my - gain * mx) as f32;
    }
    level
}

fn read_f16(path: &std::path::Path, len: usize) -> Result<Vec<f16>> {
    let bytes =
        std::fs::read(path).map_err(|e| Error::Shape(format!("{}: {e}", path.display())))?;
    if bytes.len() != 2 * len {
        return Err(Error::Shape(format!(
            "{} holds {} bytes, not {len} fp16 values",
            path.display(),
            bytes.len()
        )));
    }
    Ok(bytes
        .as_chunks::<2>()
        .0
        .iter()
        .map(|b| f16::from_le_bytes(*b))
        .collect())
}

/// A one-input, one-output graph run on f32 data, taken to and from
/// f16 where the graph wants it.
fn run1(session: &mut Gated, shape: [usize; 4], data: &[f32]) -> Result<Vec<f32>> {
    let f16_of = |t: Option<TensorElementType>| t == Some(TensorElementType::Float16);
    let input = session.inputs()[0].name().to_string();
    let output = session.outputs()[0].name().to_string();
    let half_in = f16_of(session.inputs()[0].dtype().tensor_type());
    let half_out = f16_of(session.outputs()[0].dtype().tensor_type());
    let out = if half_in {
        let v: Vec<f16> = data.iter().map(|&x| f16::from_f32(x)).collect();
        session.run(ort::inputs![input => Tensor::from_array((shape, v))?])?
    } else {
        session.run(ort::inputs![input => Tensor::from_array((shape, data.to_vec()))?])?
    };
    let v: Vec<f32> = if half_out {
        let (_, v) = out[output.as_str()].try_extract_tensor::<f16>()?;
        v.iter().map(|x| x.to_f32()).collect()
    } else {
        out[output.as_str()].try_extract_tensor::<f32>()?.1.to_vec()
    };
    Ok(v)
}

/// What one UNet call takes beside its sample and timestep.
struct Conditions {
    prompt: Vec<f16>,
    pooled: Vec<f16>,
    ids: Vec<f16>,
}

/// One of the remove's graphs, loaded: ONNX Runtime's session, or a
/// test's stand-in.
trait Graph: Send {
    /// A VAE graph's one input to its one output.
    fn vae(&mut self, shape: [usize; 4], data: &[f32]) -> Result<Vec<f32>>;
    /// The UNet's answer for a `sample` of nine channels, `side` square.
    fn unet(
        &mut self,
        side: usize,
        sample: Vec<f16>,
        timestep: f32,
        with: &Conditions,
    ) -> Result<Vec<f32>>;
}

type Loaded = Box<dyn Graph>;

impl Graph for Gated {
    fn vae(&mut self, shape: [usize; 4], data: &[f32]) -> Result<Vec<f32>> {
        run1(self, shape, data)
    }

    fn unet(
        &mut self,
        side: usize,
        sample: Vec<f16>,
        timestep: f32,
        with: &Conditions,
    ) -> Result<Vec<f32>> {
        let out = self.run(ort::inputs![
            "sample" => Tensor::from_array(([1usize, 9, side, side], sample))?,
            "timestep" => Tensor::from_array(([1usize], vec![timestep]))?,
            "encoder_hidden_states" => Tensor::from_array(([1usize, 77, 2048], with.prompt.clone()))?,
            "text_embeds" => Tensor::from_array(([1usize, POOLED], with.pooled.clone()))?,
            "time_ids" => Tensor::from_array(([1usize, 6], with.ids.clone()))?,
        ])?;
        let (_, eps) = out["out_sample"].try_extract_tensor::<f16>()?;
        Ok(eps.iter().map(|e| e.to_f32()).collect())
    }
}

/// What loads a graph in a test, in place of ONNX Runtime: told each
/// load as it is made, its answer kept as long as the graph is.
#[cfg(any(test, feature = "testing"))]
pub type LoadByTest = std::sync::Arc<dyn Fn(Load) -> Box<dyn std::any::Any + Send> + Send + Sync>;

/// Told before each UNet call of a test's graphs
/// ([`Remove::varying_by_test`]).
#[cfg(any(test, feature = "testing"))]
pub type CallByTest = std::sync::Arc<dyn Fn() + Send + Sync>;

/// A test's graph, whose answers are flat: from the decoder, the middle
/// grey (0.18, encoded) a flat window is shown to the remove at. With
/// `varying`, each answer goes by what it was given, a little.
#[cfg(any(test, feature = "testing"))]
struct Flat {
    part: Part,
    varying: Option<CallByTest>,
    _held: Box<dyn std::any::Any + Send>,
}

#[cfg(any(test, feature = "testing"))]
impl Graph for Flat {
    fn vae(&mut self, [_, _, h, w]: [usize; 4], given: &[f32]) -> Result<Vec<f32>> {
        if self.varying.is_some() {
            // The means of the picture's blocks of 8, a channel's latents
            // each, and back.
            return Ok(match self.part {
                Part::Decoder => (0..3 * (h * 8) * (w * 8))
                    .map(|i| {
                        let (c, y, x) = (i / (h * w * 64), i / (w * 8) % (h * 8), i % (w * 8));
                        given[(c * h + y / 8) * w + x / 8]
                    })
                    .collect(),
                _ => {
                    let mut means = vec![0.0; 4 * (h / 8) * (w / 8)];
                    for (i, v) in given.iter().enumerate() {
                        let (c, y, x) = (i / (h * w), i / w % h, i % w);
                        means[(c * (h / 8) + y / 8) * (w / 8) + x / 8] += v / 64.0;
                    }
                    means
                }
            });
        }
        Ok(match self.part {
            Part::Decoder => vec![-0.0774; 3 * (h * 8) * (w * 8)],
            _ => vec![0.0; 4 * (h / 8) * (w / 8)],
        })
    }

    fn unet(&mut self, side: usize, sample: Vec<f16>, t: f32, _: &Conditions) -> Result<Vec<f32>> {
        let n = 4 * side * side;
        if let Some(told) = &self.varying {
            told();
            // The noise that leads to the masked window's latents, moved a
            // little by the ones it was given: the next step's by every
            // step's before it.
            let alpha = alphas_cumprod()[t as usize];
            let (sa, sb) = (alpha.sqrt() as f32, (1.0 - alpha).sqrt() as f32);
            let masked = &sample[sample.len() - n..];
            return Ok((0..n)
                .map(|i| {
                    let x = sample[i].to_f32();
                    let clean = masked[i].to_f32() + 0.003 * (3.0 * x + t).sin();
                    (x - sa * clean) / sb
                })
                .collect());
        }
        Ok(vec![0.0; n])
    }
}

/// The VAE's sessions kept open, for one size; the UNet is held in
/// [`UNET`].
struct Resident {
    size: usize,
    encoder: Option<Loaded>,
    decoder: Option<Loaded>,
}

impl Resident {
    fn slot(&mut self, part: Part) -> &mut Option<Loaded> {
        match part {
            Part::Encoder => &mut self.encoder,
            Part::Decoder => &mut self.decoder,
            Part::Unet => unreachable!("the UNet is held in UNET, never here"),
        }
    }
}

/// The UNet held open between removals where the [`Memory`] mode keeps
/// it, one a process, whichever [`Remove`] runs it: so the one opened
/// ahead of the first removal ([`prepare`]) is the one it runs.
static UNET: held::Slot<Loaded> = held::Slot::new();

#[cfg(any(test, feature = "testing"))]
thread_local! {
    /// The slot of a test's thread whose remove loads no model
    /// ([`Remove::loading_by_test`]), in place of [`UNET`].
    static UNET_BY_TEST: std::cell::Cell<Option<&'static held::Slot<Loaded>>> =
        const { std::cell::Cell::new(None) };
}

/// The UNet's slot: [`UNET`], or a test's own.
fn unet_slot() -> &'static held::Slot<Loaded> {
    #[cfg(any(test, feature = "testing"))]
    if let Some(slot) = UNET_BY_TEST.get() {
        return slot;
    }
    &UNET
}

/// `run` while a UNet is being opened ([`prepare`]), in a slot of this
/// thread's own; none is opened: for a test of what is let go beside it.
#[cfg(any(test, feature = "testing"))]
pub fn while_unet_opens_by_test(run: impl FnOnce()) {
    let slot: &'static held::Slot<Loaded> = Box::leak(Box::new(held::Slot::new()));
    let before = UNET_BY_TEST.replace(Some(slot));
    let _ = slot.prepare(std::path::Path::new("unet"), || {
        run();
        Err::<Loaded, ()>(())
    });
    UNET_BY_TEST.set(before);
}

/// The side the UNet is opened at ahead of a removal ([`prepare`]),
/// before its window is known: the larger, which every window past it
/// is also taken down to.
pub const PREPARED: usize = MAX;

/// The UNet graph a removal by `steps` runs at `size`.
fn unet_path(store: &Store, steps: Steps, size: usize) -> std::path::PathBuf {
    match steps {
        Steps::Lcm4 => store
            .dir(&REMOVE_FAST)
            .join(format!("unet-lcm-{size}.onnx")),
        Steps::Euler25 => store.path(&REMOVE, file(&format!("unet-{size}.onnx"))),
    }
}

/// A session of one of the remove's graphs, on `provider` alone (WebGPU
/// but for [`Remove::load_on_cpu`]). No warm-up: with one provider
/// there is nothing to fall through to, and a warm-up of the UNet is a
/// step's time on every open.
fn open_graph(path: &std::path::Path, provider: Provider) -> Result<Loaded> {
    let loaded = runtime::open(
        path,
        GraphOptimizationLevel::Level3,
        &[provider],
        None,
        |_| Ok(()),
    )?;
    Ok(Box::new(loaded.session))
}

/// What became of a UNet to be opened ahead ([`ahead_in`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Ahead {
    Opened,
    /// Held or being opened at that path already.
    Already,
    /// On unified memory, the system unable to give its weights now.
    Short,
    /// On unified memory, another sampler's or side's held, lent, or
    /// being opened.
    Other,
}

/// The UNet at `path` opened ahead into `slot` by `open`: on unified
/// memory (`unified`) only while the system could give its weights
/// (`available`, [`opens_ahead`]) and nothing else is in the slot
/// ([`held::Slot::prepare_alone`]): a Best fill's UNet let go for a Fast
/// one keeps its buffers in ONNX Runtime's context while any other
/// session lives, and the removal's fit lets those go before it opens
/// its own. On a card, as before: one for another path let go first.
fn ahead_in<T, E>(
    slot: &held::Slot<T>,
    path: &std::path::Path,
    unified: Option<bool>,
    available: Option<u64>,
    open: impl FnOnce() -> std::result::Result<T, E>,
) -> std::result::Result<Ahead, E> {
    if !opens_ahead(unified, available) {
        return Ok(Ahead::Short);
    }
    if fits_room(unified) {
        return Ok(match slot.prepare_alone(path, open)? {
            Some(true) => Ahead::Opened,
            Some(false) => Ahead::Already,
            None => Ahead::Other,
        });
    }
    Ok(if slot.prepare(path, open)? {
        Ahead::Opened
    } else {
        Ahead::Already
    })
}

/// How long [`prepare`] waits for a denoise run ahead to stop: a tile or
/// two on a slow card.
const AHEAD_WAIT: std::time::Duration = std::time::Duration::from_secs(4);

/// The UNet a removal by `steps` will run, opened now on a thread of
/// its own and held for it, so its load, tens of seconds on a Mac's
/// WebGPU, overlaps the drawing of the hole: for the moment a Fill
/// the remove makes is taken in hand. Only where the [`Memory`] mode
/// keeps the UNet open anyway: one at a time, it would sit beside the
/// encoder at the removal's peak. Nothing when the store lacks the
/// files, the runtime cannot be had, or it is held or opening already.
pub fn prepare(store: &Store, steps: Steps) {
    if !store.have(&REMOVE) || (steps == Steps::Lcm4 && !store.have(&REMOVE_FAST)) {
        return;
    }
    // Nor where WebGPU is not on offer: the removal would refuse.
    if !Provider::is_available(Provider::WebGpu) {
        return;
    }
    let path = unet_path(store, steps, PREPARED);
    if UNET.holds(&path) {
        return;
    }
    let spawned = std::thread::Builder::new()
        .name("remove-prepare".into())
        .spawn(move || {
            let resident = std::env::var("GREYCARD_REMOVE_RESIDENT").ok();
            let tiled = std::env::var("GREYCARD_REMOVE_TILED").ok();
            let machine = Machine::here();
            let policy = policy(Some(machine), resident.as_deref(), tiled.as_deref());
            if !policy.memory.keeps(Part::Unet) {
                log::debug!(
                    "remove: the UNet not opened ahead ({}: one session at a time)",
                    policy.why
                );
                return;
            }
            if NO_ROOM_AHEAD.load(std::sync::atomic::Ordering::SeqCst) {
                log::info!(
                    "remove: the UNet not opened ahead: the last removal had no room to keep it open"
                );
                return;
            }
            // The next frame's denoise, which nobody asked for, off the
            // card first.
            if !runtime::HELD.ahead_gives_way(AHEAD_WAIT) {
                log::info!("remove: a denoise ahead still runs as the UNet is opened");
            }
            // Not opened on a card without the room for its weights:
            // the removal itself is checked again before it begins.
            if let Some((free, _)) = runtime::webgpu_free_memory()
                && free < UNET_ON_CARD + CARD_MARGIN
            {
                log::info!(
                    "remove: the UNet not opened ahead: {:.1} GiB free, short of its {:.1}",
                    free as f64 / (1u64 << 30) as f64,
                    (UNET_ON_CARD + CARD_MARGIN) as f64 / (1u64 << 30) as f64
                );
                return;
            }
            let available = crate::ram::available();
            let t = Instant::now();
            let prepared = ahead_in(&UNET, &path, machine.unified, available, || {
                open_graph(&path, Provider::WebGpu)
            });
            if matches!(prepared, Ok(Ahead::Opened)) {
                OPENED_AHEAD.store(true, std::sync::atomic::Ordering::SeqCst);
            }
            match prepared {
                Ok(Ahead::Short) => log::info!(
                    "remove: the UNet not opened ahead: the system able to give {:.1} GiB on unified memory, short of its {:.1}; the removal opens it once the shelf is let go",
                    available.unwrap_or(0) as f64 / (1u64 << 30) as f64,
                    (UNET_ON_CARD + CARD_MARGIN) as f64 / (1u64 << 30) as f64
                ),
                Ok(Ahead::Other) => log::info!(
                    "remove: the UNet not opened ahead: another sampler's or side's is held on unified memory, whose buffers ONNX Runtime keeps while any session lives; the removal opens it once its fit has let them go"
                ),
                Ok(Ahead::Opened) => log::info!(
                    "remove: the {} UNet opened ahead of the removal in {:.2}s",
                    match steps {
                        Steps::Euler25 => "25-step",
                        Steps::Lcm4 => "4-step",
                    },
                    t.elapsed().as_secs_f64()
                ),
                Ok(Ahead::Already) => {}
                Err(e) => log::warn!("remove: the UNet could not be opened ahead: {e}"),
            }
        });
    if let Err(e) = spawned {
        log::warn!("remove: no thread to open the UNet ahead on: {e}");
    }
}

/// The generative remove, loaded from a store: the prompt's constants
/// read, the [`Memory`] mode chosen, and in resident mode the sessions
/// for the size last run kept open.
pub struct Remove {
    store: Store,
    /// WebGPU, but for [`Remove::load_on_cpu`].
    provider: Provider,
    memory: Memory,
    vae: Vae,
    steps: Steps,
    /// Whether the store has the 4-step UNet's files.
    fast: bool,
    /// The empty prompt's embeddings, which both UNets take.
    prompt: Vec<f16>,
    pooled: Vec<f16>,
    /// The size conditioning at 1024, as `time_ids.f16` holds it.
    time_ids: [f32; 6],
    resident: Option<Resident>,
    times: Times,
    /// More removals are queued behind this one: the UNet is kept
    /// open between them whatever the [`Memory`] mode, at sizes up to
    /// `queued_up_to` ([`queued_up_to`]).
    queued: bool,
    queued_up_to: usize,
    /// The way the machine chose at the load ([`policy`]), which
    /// [`Remove::fit_to`] steps down from on unified memory short of
    /// room.
    chosen: Way,
    /// The way is fitted to the room on this machine ([`fits_room`]).
    fits: bool,
    /// The models' share of a unified machine off Apple's hardware
    /// ([`Machine::share`]), which no way fitted goes past.
    share: Option<u64>,
    /// The environment chose the way.
    forced: bool,
    /// The side the last removal fitted ran at ([`Remove::fit_to`]).
    size: usize,
    /// The sampler, side, and way the last removal ran by, none before
    /// the first ([`Remove::left_for_other`]).
    ran: Option<(Steps, usize, Way)>,
    /// What ends a removal part way ([`Remove::stop_when`]).
    stop: Option<StopWhen>,
    /// What puts one aside part way ([`Remove::pause_when`]).
    pause: Option<PauseWhen>,
    /// One put aside, for the removal it is of to go on with.
    partway: Option<Partway>,
    /// What loads the graphs in a test ([`Remove::loading_by_test`]).
    #[cfg(any(test, feature = "testing"))]
    load_by_test: Option<LoadByTest>,
    /// [`Remove::varying_by_test`].
    #[cfg(any(test, feature = "testing"))]
    varying_by_test: Option<CallByTest>,
}

impl Remove {
    /// The model from `store`, on WebGPU: [`Error::Unsupported`] when
    /// `providers` does not offer it, since on the CPU the eraser's
    /// LaMa is the tool. Reads the prompt's constants and decides the
    /// [`Memory`] mode, logged; no session is opened until the first
    /// removal, and in resident mode they stay open after it. The
    /// machine is not asked: one at a time unless the environment
    /// says otherwise ([`Remove::load_on`]).
    pub fn load(store: &Store, providers: &[Provider]) -> Result<Self> {
        Self::load_on(store, providers, None)
    }

    /// [`Remove::load`], with the [`Memory`] mode and the decoder
    /// chosen for `machine` ([`policy`]).
    pub fn load_on(
        store: &Store,
        providers: &[Provider],
        machine: Option<Machine>,
    ) -> Result<Self> {
        if !providers.contains(&Provider::WebGpu) {
            return Err(Error::Unsupported(
                "the generative remove runs on WebGPU only; the CPU keeps the eraser",
            ));
        }
        if !store.have(&REMOVE) {
            return Err(Error::Missing(REMOVE.name));
        }
        let path = |name: &str| store.path(&REMOVE, file(name));
        let prompt = read_f16(&path("prompt_embeds.f16"), PROMPT)?;
        let pooled = read_f16(&path("text_embeds.f16"), POOLED)?;
        let ids = read_f16(&path("time_ids.f16"), 6)?;
        let time_ids = std::array::from_fn(|i| ids[i].to_f32());
        let fast = store.have(&REMOVE_FAST);
        let resident = std::env::var("GREYCARD_REMOVE_RESIDENT").ok();
        let tiled = std::env::var("GREYCARD_REMOVE_TILED").ok();
        let Policy { memory, vae, why } = policy(machine, resident.as_deref(), tiled.as_deref());
        let queued_up_to = queued_up_to(machine);
        let forced = Memory::from_env(resident.as_deref()).is_some()
            || Vae::from_env(tiled.as_deref()).is_some();
        let fits = fits_room(machine.and_then(|m| m.unified));
        let share = machine.and_then(|m| m.share());
        log::info!(
            "remove: {why}: {}, the decoder {}{} (GREYCARD_REMOVE_RESIDENT=1, unet, or 0 and GREYCARD_REMOVE_TILED=1 or 0 choose)",
            match memory {
                Memory::Resident => "all three sessions kept open, about 12 GB held at 1024",
                Memory::UnetResident => "the UNet kept open, 5.1 GB held",
                Memory::OneAtATime => "one session at a time, nothing held",
            },
            match vae {
                Vae::Tiled => "in 512 tiles",
                Vae::Whole => "whole",
            },
            match (memory, queued_up_to) {
                (Memory::OneAtATime, 0) => String::new(),
                (Memory::OneAtATime, n) =>
                    format!(", the UNet kept across a queue of fills up to {n}"),
                _ => String::new(),
            }
        );
        Ok(Self {
            store: store.clone(),
            provider: Provider::WebGpu,
            memory,
            vae,
            steps: Steps::Euler25,
            fast,
            prompt,
            pooled,
            time_ids,
            resident: None,
            times: Times::default(),
            queued: false,
            queued_up_to,
            chosen: Way { memory, vae },
            fits,
            share,
            forced,
            size: MAX,
            ran: None,
            #[cfg(any(test, feature = "testing"))]
            load_by_test: None,
            #[cfg(any(test, feature = "testing"))]
            varying_by_test: None,
            stop: None,
            pause: None,
            partway: None,
        })
    }

    /// The way the next removal, at `size`, runs, for `room` bytes of
    /// unified memory free for it beside the editor, or none known
    /// ([`fitted`]): the machine's way where it fits, else a more frugal
    /// one. The VAE's
    /// sessions go now where the new way does not keep them (they open
    /// in a tenth of a second). Nothing changes but where the room is
    /// fitted ([`fits_room`]) and the environment did not choose; there
    /// each fill's room and way are said in the log.
    pub fn fit_to(&mut self, room: Option<u64>, size: usize) {
        if !self.fits || self.forced {
            return;
        }
        self.size = size;
        // Never past the models' share off Apple's hardware.
        let room = match (room, self.share) {
            (Some(r), Some(s)) => Some(r.min(s)),
            (r, s) => r.or(s),
        };
        let way = fitted(self.chosen, true, false, room, size);
        if way.vae != self.vae {
            self.set_vae(way.vae);
        }
        if way.memory != self.memory {
            if !way.memory.keeps(Part::Encoder) {
                self.resident = None;
            }
            self.memory = way.memory;
        }
        NO_ROOM_AHEAD.store(
            no_room_ahead(self.chosen, room),
            std::sync::atomic::Ordering::SeqCst,
        );
        if let Some(room) = room {
            let gib = |b: u64| b as f64 / (1u64 << 30) as f64;
            log::info!(
                "remove: {:.1} GiB free for it beside the editor on unified memory: {} at {size}, {:.1} GiB at its peak{}",
                gib(room),
                way.words(),
                gib(way.peak(size)),
                if way == self.chosen {
                    String::new()
                } else {
                    format!(
                        " (the machine's way: {}, {:.1} GiB)",
                        self.chosen.words(),
                        gib(self.chosen.peak(size))
                    )
                }
            );
        }
    }

    /// Whether the next removal's way was fitted down from one that keeps
    /// the UNet open to one that does not ([`fitted`]): the UNet is then
    /// open for its own steps alone, one opened ahead let go before the
    /// encoder and none kept for a queue.
    pub fn lets_unet_go(&self) -> bool {
        self.chosen.memory.keeps(Part::Unet) && !self.memory.keeps(Part::Unet)
    }

    /// Whether its way is fitted to the room on this machine, as the
    /// load found it ([`fits_room`]).
    pub fn fits(&self) -> bool {
        self.fits
    }

    /// The models' share of the machine the load found, on unified
    /// memory off Apple's hardware ([`Machine::share`]).
    pub fn share(&self) -> Option<u64> {
        self.share
    }

    /// What the last removal left in ONNX Runtime's WebGPU context, its
    /// way's peak at its side ([`Way::peak`]), where the next, by
    /// `steps` at `size`, runs other graphs: another sampler (a Fast
    /// fill after a Best one) or another side. A session let go keeps
    /// its buffers in that context while any other WebGPU session
    /// lives, so the next removal's graphs load beside the last's
    /// however the UNet's slot lets go before it opens. None before the
    /// first removal, or where the next runs the same graphs, which
    /// take up what the last left.
    ///
    /// For another side by the same sampler only what is not the
    /// weights counts: the two UNet graphs run over one data file, the
    /// same tensors of the same sizes, which the provider's cache hands
    /// the next session back (inferred from how it keys its buffers, not
    /// measured), so a 1024 removal then a 512 one leaves the 1024's
    /// working buffers, not a second UNet.
    pub fn left_for_other(&self, steps: Steps, size: usize) -> Option<u64> {
        let (s, z, way) = self.ran?;
        if s != steps {
            Some(way.peak(z))
        } else if z != size {
            Some(way.peak(z).saturating_sub(UNET_ON_CARD))
        } else {
            None
        }
    }

    /// The context the last removal's buffers were kept in is known
    /// gone (no WebGPU session outlived it): nothing it left is counted
    /// against the next ([`Remove::left_for_other`]).
    pub fn forget_ran(&mut self) {
        self.ran = None;
    }

    /// The VAE's sessions kept open let go (they open again in a tenth
    /// of a second); the UNet's is [`let_go_unet`]'s.
    pub fn let_go_sessions(&mut self) {
        self.resident = None;
    }

    /// The last removal as having run by `steps` at `size` this way,
    /// for a test.
    #[cfg(any(test, feature = "testing"))]
    pub fn set_ran_by_test(&mut self, steps: Steps, size: usize, way: Way) {
        self.ran = Some((steps, size, way));
    }

    /// About what the removals hold between them while a WebGPU session
    /// lives: the peak of the way and side the last ran at.
    pub fn held(&self) -> u64 {
        self.way().peak(self.size)
    }

    /// A remove as a load on `machine` with the environment silent
    /// would make it, on Apple hardware or not (`apple`: off it, a
    /// unified machine's memory is taken as the models' share), without a
    /// store's files or a session: for a test of what is fitted and let
    /// go around a removal.
    #[cfg(any(test, feature = "testing"))]
    pub fn for_test(machine: Option<Machine>, apple: bool) -> Self {
        let Policy { memory, vae, .. } = policy(machine, None, None);
        Remove {
            store: Store::at("no-store"),
            provider: Provider::WebGpu,
            memory,
            vae,
            steps: Steps::Euler25,
            fast: false,
            prompt: Vec::new(),
            pooled: Vec::new(),
            time_ids: [0.0; 6],
            resident: None,
            times: Times::default(),
            queued: false,
            queued_up_to: queued_up_to(machine),
            chosen: Way { memory, vae },
            fits: fits_room(machine.and_then(|m| m.unified)),
            share: machine
                .filter(|m| m.unified == Some(true) && !apple)
                .and_then(|m| m.memory),
            forced: false,
            size: MAX,
            ran: None,
            load_by_test: None,
            #[cfg(any(test, feature = "testing"))]
            varying_by_test: None,
            stop: None,
            pause: None,
            partway: None,
        }
    }

    /// Its graphs loaded by `load`, with flat answers, and no model
    /// run: for a test of what is asked before each and what follows.
    #[cfg(any(test, feature = "testing"))]
    pub fn loading_by_test(mut self, load: LoadByTest) -> Self {
        self.load_by_test = Some(load);
        // Apart from the process's, which other tests let go.
        UNET_BY_TEST.set(Some(Box::leak(Box::new(held::Slot::new()))));
        self
    }

    /// [`Remove::loading_by_test`]'s graphs with answers that go by what
    /// they are given, so one step run twice, missed, or run on another's
    /// latents is seen in the picture; `told` is called before each UNet
    /// call.
    #[cfg(any(test, feature = "testing"))]
    pub fn varying_by_test(mut self, told: CallByTest) -> Self {
        self.varying_by_test = Some(told);
        self
    }

    /// Whether a test loads its graphs ([`Remove::loading_by_test`]).
    #[cfg(any(test, feature = "testing"))]
    pub fn loads_by_test(&self) -> bool {
        self.load_by_test.is_some()
    }

    /// The removals from here end part way in [`Error::Stopped`] once
    /// `stop`, asked before each UNet call and after the last, says so; none
    /// for removals that run through.
    pub fn stop_when(&mut self, stop: Option<StopWhen>) {
        self.stop = stop;
    }

    /// The removals from here are put aside once `pause`, asked where
    /// [`Remove::stop_when`]'s is, says so: they end in
    /// [`Error::Stopped`] as well, and [`Remove::take_partway`] has what
    /// they had made. None for removals that run through.
    pub fn pause_when(&mut self, pause: Option<PauseWhen>) {
        self.pause = pause;
    }

    /// A removal put aside, for the next removal to go on with if it is
    /// the same one.
    pub fn set_partway(&mut self, partway: Option<Partway>) {
        self.partway = partway;
    }

    /// The removal put aside, if one was, or the one given that was not
    /// gone on with.
    pub fn take_partway(&mut self) -> Option<Partway> {
        self.partway.take()
    }

    /// The way the next removal runs.
    pub fn way(&self) -> Way {
        Way {
            memory: self.memory,
            vae: self.vae,
        }
    }

    /// Whether the VAE's sessions are kept open (all three kept); the
    /// UNet's is [`unet_open`].
    pub fn holds_vae(&self) -> bool {
        self.resident
            .as_ref()
            .is_some_and(|r| r.encoder.is_some() || r.decoder.is_some())
    }

    /// Which sampler the next removal runs: 25 Euler steps until
    /// [`Remove::set_steps`] says otherwise.
    pub fn steps(&self) -> Steps {
        self.steps
    }

    /// Whether the store had the 4-step UNet's files at the load.
    pub fn has_fast(&self) -> bool {
        self.fast
    }

    /// Run `steps` from the next removal on: [`Error::Missing`] for
    /// the 4-step sampler when the store does not have its UNet. A UNet
    /// held open for the other sampler is let go first, with a log
    /// line, so two are never held at once; the VAE's stay. Its buffers
    /// stay too while another WebGPU session lives
    /// ([`Remove::left_for_other`]): on unified memory the engine lets
    /// those go first where the two would not fit.
    pub fn set_steps(&mut self, steps: Steps) -> Result<()> {
        if steps == Steps::Lcm4 && !self.fast {
            return Err(Error::Missing(REMOVE_FAST.name));
        }
        if steps != self.steps {
            let wanted: Vec<_> = SIZES
                .iter()
                .map(|&size| unet_path(&self.store, steps, size))
                .collect();
            let held = unet_slot().let_go_unless(|p| wanted.iter().any(|w| w == p));
            if held {
                log::info!(
                    "remove: {} from the next removal: the {} UNet let go, 5.1 GB",
                    steps.words(),
                    match self.steps {
                        Steps::Euler25 => "25-step",
                        Steps::Lcm4 => "4-step",
                    }
                );
            }
            self.steps = steps;
        }
        Ok(())
    }

    /// Keep the UNet open after the next removal while `queued`, more
    /// of them to come, though the [`Memory`] mode would drop it: a
    /// queue of fills pays its load once. The last of the queue, not
    /// `queued`, runs the UNet held and lets it go after.
    pub fn hold_unet(&mut self, queued: bool) {
        self.queued = queued;
    }

    /// The queue is over or given up: a UNet held for it that the
    /// [`Memory`] mode does not keep is let go now, so the card holds
    /// no more than the mode allows when another model loads.
    pub fn release_unet(&mut self) {
        self.queued = false;
        if !self.memory.keeps(Part::Unet) && unet_slot().let_go_unless(|_| false) {
            log::info!("remove: the UNet held for a queue of fills let go");
        }
    }

    /// Where it runs: WebGPU, but for [`Remove::load_on_cpu`].
    pub fn provider(&self) -> Provider {
        self.provider
    }

    /// [`Remove::load`] on ONNX Runtime's CPU provider, never offered
    /// to the editor: for checking a removal against the model on a
    /// machine whose card is busy or missing, at about 1.4 s a UNet
    /// call at 512 on 16 cores (24 calls a removal). The UNet held
    /// between removals is one a process, known by its path, so a
    /// process that opened the WebGPU one ahead ([`prepare`]) would
    /// run that: the two are never wanted in one process.
    #[doc(hidden)]
    pub fn load_on_cpu(store: &Store) -> Result<Self> {
        let mut remove = Self::load_on(store, &[Provider::WebGpu], None)?;
        remove.provider = Provider::Cpu;
        Ok(remove)
    }

    /// How the sessions share the card, as `load` chose.
    pub fn memory(&self) -> Memory {
        self.memory
    }

    /// How the decoder runs at 1024, as `load` chose.
    pub fn vae(&self) -> Vae {
        self.vae
    }

    /// Run the decoder `vae`'s way from the next removal on.
    pub fn set_vae(&mut self, vae: Vae) {
        if vae != self.vae {
            self.vae = vae;
            self.resident = None;
        }
    }

    /// The last removal's parts.
    pub fn times(&self) -> Times {
        self.times
    }

    /// `image`, in 0 to 1, no side over [`MAX`], with the pixels where
    /// `hole` is nonzero made up from `seed`: run at the square
    /// [`size_for`] names, mirrored out to it, and put back under the
    /// hole alone ([`composite`]). The answer is in 0 to 1, and
    /// [`Error::Implausible`] when it cannot be right.
    pub fn remove(&mut self, image: &Rgbf, hole: &[f32], seed: u64) -> Result<Rgbf> {
        self.remove_told(image, hole, seed, &mut |_, _| {})
    }

    /// [`Remove::remove`], with `told` the UNet calls made and of how
    /// many as each is made, from none.
    pub fn remove_told(
        &mut self,
        image: &Rgbf,
        hole: &[f32],
        seed: u64,
        told: &mut dyn FnMut(usize, usize),
    ) -> Result<Rgbf> {
        self.remove_asking(image, hole, seed, told, &mut |_| Ok(()))
    }

    /// [`Remove::remove_told`], with `ask` asked before each load.
    fn remove_asking(
        &mut self,
        image: &Rgbf,
        hole: &[f32],
        seed: u64,
        told: &mut dyn FnMut(usize, usize),
        ask: &mut Ask,
    ) -> Result<Rgbf> {
        let size = self.check(image, hole)?;
        self.ran = Some((self.steps, size, self.way()));
        let l = size / 8;
        let noise = normals(self.steps.noises() * 4 * l * l, seed);
        self.run(image, hole, &noise, Pipeline::Ours, told, ask)
    }

    /// [`Remove::remove`] for a window of any size: one past [`MAX`] is
    /// taken down until its longer side is
    /// [`MAX`], run, and its fill brought back up under the hole alone
    /// ([`scaled`]); the drift and correlation checks are the run's, at
    /// the size it ran at, and [`Times::factor`] says how far.
    pub fn remove_window(&mut self, image: &Rgbf, hole: &[f32], seed: u64) -> Result<Rgbf> {
        self.remove_window_told(image, hole, seed, &mut |_, _| {})
    }

    /// [`Remove::remove_window`], with `told` the UNet calls made and
    /// of how many ([`Remove::remove_told`]).
    pub fn remove_window_told(
        &mut self,
        image: &Rgbf,
        hole: &[f32],
        seed: u64,
        told: &mut dyn FnMut(usize, usize),
    ) -> Result<Rgbf> {
        self.remove_window_at(image, hole, seed, MAX, told)
    }

    /// [`Remove::remove_window_told`] run at a square of `side` at most,
    /// one of [`SIZES`]: a window past it is taken down to it and its
    /// fill brought back up as one past [`MAX`] is ([`scaled`]), for a
    /// card with the room for the smaller run alone ([`taken_to`]). At
    /// [`MAX`] it is
    /// [`Remove::remove_window_told`].
    pub fn remove_window_at(
        &mut self,
        image: &Rgbf,
        hole: &[f32],
        seed: u64,
        side: usize,
        told: &mut dyn FnMut(usize, usize),
    ) -> Result<Rgbf> {
        self.remove_window_asking(image, hole, seed, side, told, &mut |_| Ok(()))
    }

    /// [`Remove::remove_window_at`], with `ask` asked right before each
    /// graph is loaded, and not for one held open already: the card's
    /// memory can go to another program between the removal's own check
    /// and a later graph's load, and an allocation that fails inside
    /// ONNX Runtime ends the process. Refused, the graph is not loaded,
    /// those before it are let go as the [`Memory`] mode lets them, and
    /// the removal ends in [`Error::Short`] with the answer.
    pub fn remove_window_asking(
        &mut self,
        image: &Rgbf,
        hole: &[f32],
        seed: u64,
        side: usize,
        told: &mut dyn FnMut(usize, usize),
        ask: &mut Ask,
    ) -> Result<Rgbf> {
        let (w, h) = (image.width, image.height);
        match taken_to(w, h, side)? {
            Some(side) => {
                let total = Instant::now();
                let out = scaled(image, hole, side, |small, small_hole| {
                    self.remove_asking(small, small_hole, seed, told, ask)
                });
                self.times.factor = w.max(h) as f32 / side as f32;
                self.times.total = total.elapsed().as_secs_f64();
                out
            }
            None => self.remove_asking(image, hole, seed, told, ask),
        }
    }

    /// [`Remove::remove`] on given noise, [`Steps::noises`] latents of
    /// [1, 4, size / 8, size / 8] one after another, run as the
    /// reference pipeline runs it: the hole taken to the latents as
    /// diffusers takes it ([`Pool::TopLeft`]) and the sampler started
    /// from the window as it is, not prefilled. For matching it.
    #[doc(hidden)]
    pub fn remove_with_noise(&mut self, image: &Rgbf, hole: &[f32], noise: &[f32]) -> Result<Rgbf> {
        let size = self.check(image, hole)?;
        if noise.len() != self.steps.noises() * 4 * (size / 8) * (size / 8) {
            return Err(Error::Shape(format!(
                "{} noise values for {size}",
                noise.len()
            )));
        }
        self.run(
            image,
            hole,
            noise,
            Pipeline::Reference,
            &mut |_, _| {},
            &mut |_| Ok(()),
        )
    }

    /// The decoder's whole answer for [`Remove::remove_with_noise`],
    /// the window before it is put under the hole: for comparing two
    /// ways of running the decoder outside the hole too.
    #[doc(hidden)]
    pub fn decoded_with_noise(
        &mut self,
        image: &Rgbf,
        hole: &[f32],
        noise: &[f32],
    ) -> Result<Rgbf> {
        let size = self.check(image, hole)?;
        if noise.len() != self.steps.noises() * 4 * (size / 8) * (size / 8) {
            return Err(Error::Shape(format!(
                "{} noise values for {size}",
                noise.len()
            )));
        }
        let total = Instant::now();
        let (decoded, mut times) = self.generate(
            image,
            hole,
            noise,
            Pipeline::Reference,
            &mut |_, _| {},
            &mut |_| Ok(()),
        )?;
        times.drift = drift(image, hole, &decoded);
        times.total = total.elapsed().as_secs_f64();
        self.times = times;
        Ok(decoded)
    }

    /// Latents ([1, 4, size / 8, size / 8], scaled) decoded to the
    /// `size` square, in 0 to 1: for comparing with a reference's.
    #[doc(hidden)]
    pub fn decode(&mut self, latents: &[f32], size: usize) -> Result<Rgbf> {
        let unscaled: Vec<f32> = latents.iter().map(|v| v / SCALE).collect();
        let (planes, _) = self.decode_planes(&unscaled, size, size, size, &mut |_| Ok(()))?;
        cut(&planes, size, size, size)
    }

    /// Whether the decoder runs in tiles at `size`.
    fn tiles(&self, size: usize) -> bool {
        self.vae == Vae::Tiled && size > TILE
    }

    /// The size of the graph `part` runs on at `size`.
    fn graph_size(&self, part: Part, size: usize) -> usize {
        if part == Part::Decoder && self.tiles(size) {
            TILE
        } else {
            size
        }
    }

    /// The decoder's planar `size` square of the `unscaled` latents,
    /// and the seconds spent opening it: in tiles only as far as the
    /// `width` × `height` window the answer is cut back to.
    fn decode_planes(
        &mut self,
        unscaled: &[f32],
        size: usize,
        width: usize,
        height: usize,
        ask: &mut Ask,
    ) -> Result<(Vec<f32>, f64)> {
        let l = size / 8;
        if !self.tiles(size) {
            return self.with(Part::Decoder, size, ask, |s| s.vae([1, 4, l, l], unscaled));
        }
        let lt = TILE / 8;
        let at = starts(size, TILE, OVERLAP);
        let within =
            |side: usize| -> Vec<usize> { at.iter().copied().filter(|&s| s < side).collect() };
        let (xs, ys) = (within(width), within(height));
        self.with(Part::Decoder, size, ask, |s| {
            blend(size, 3, TILE, &xs, &ys, |x, y| {
                let tile = crop(unscaled, 4, l, x / 8, y / 8, lt);
                s.vae([1, 4, lt, lt], &tile)
            })
        })
    }

    fn check(&self, image: &Rgbf, hole: &[f32]) -> Result<usize> {
        let (w, h) = (image.width, image.height);
        match size_for(w, h) {
            Some(size) if hole.len() == w * h => Ok(size),
            _ => Err(Error::Shape(format!(
                "remove wants a side of 1 to {MAX}, got {w}x{h} and a hole of {}",
                hole.len()
            ))),
        }
    }

    fn graph(part: Part, size: usize) -> &'static File {
        file(&match part {
            Part::Encoder => format!("vae-encoder-{size}.onnx"),
            Part::Unet => format!("unet-{size}.onnx"),
            Part::Decoder => format!("vae-decoder-{size}.onnx"),
        })
    }

    fn path(&self, part: Part, size: usize) -> std::path::PathBuf {
        if part == Part::Unet {
            unet_path(&self.store, self.steps, size)
        } else {
            self.store
                .path(&REMOVE, Self::graph(part, self.graph_size(part, size)))
        }
    }

    /// The graph for `part` at `size`, loaded from `path`.
    fn open(&self, part: Part, size: usize, path: &std::path::Path) -> Result<Loaded> {
        #[cfg(any(test, feature = "testing"))]
        if let Some(load) = &self.load_by_test {
            return Ok(Box::new(Flat {
                part,
                varying: self.varying_by_test.clone(),
                _held: load(self.load_of(part, size)),
            }));
        }
        let _ = (part, size);
        open_graph(path, self.provider)
    }

    fn load_of(&self, part: Part, size: usize) -> Load {
        Load {
            part,
            size,
            graph: self.graph_size(part, size),
        }
    }

    /// `ask`'s answer for `part` at `size`, about to be loaded: refused,
    /// the VAE's sessions this keeps open go and it is asked once more.
    fn room(&mut self, part: Part, size: usize, ask: &mut Ask) -> Result<()> {
        let load = self.load_of(part, size);
        let Err(why) = ask(load) else {
            return Ok(());
        };
        if !self.holds_vae() {
            return Err(Error::Short(why));
        }
        self.let_go_sessions();
        ask(load).map_err(Error::Short)
    }

    /// `f` on the session for `part` at `size` (the [`TILE`] graph
    /// for the decoder in tiles), and the seconds spent opening it: the
    /// one kept open when the [`Memory`] mode keeps `part` (the kept
    /// ones dropped when the size changes), else one opened for `f`
    /// and dropped after. One to be opened is asked for first (`ask`,
    /// [`Remove::room`]).
    fn with<T>(
        &mut self,
        part: Part,
        size: usize,
        ask: &mut Ask,
        f: impl FnOnce(&mut dyn Graph) -> Result<T>,
    ) -> Result<(T, f64)> {
        let queued = self.queued && !self.lets_unet_go();
        let keep = self
            .memory
            .keeps_queued(part, queued, size, self.queued_up_to);
        let path = self.path(part, size);
        // One held for a queue whose last removal this is runs it too,
        // and is let go after.
        let slot = unet_slot();
        if part == Part::Unet && (keep || slot.holds(&path)) {
            let t = Instant::now();
            // Asked before the slot is, never inside its open: what makes
            // room looks at the slot. One being opened ahead is waited
            // for first: should that open fail, this one is asked for.
            if !slot.wait_open(&path, OPEN_WAIT) {
                self.room(part, size, ask)?;
            }
            let mut lease = slot.acquire(&path, || self.open(part, size, &path))?;
            let load = t.elapsed().as_secs_f64();
            let out = f(lease.value().as_mut());
            drop(lease);
            if !keep && slot.let_go_unless(|_| false) {
                log::info!("remove: the UNet held for a queue of fills let go after its last");
            }
            return Ok((out?, load));
        }
        let kept = if keep {
            if self.resident.as_ref().is_some_and(|r| r.size != size) {
                self.resident = None;
            }
            let r = self.resident.get_or_insert(Resident {
                size,
                encoder: None,
                decoder: None,
            });
            r.slot(part).take()
        } else {
            None
        };
        if kept.is_none() {
            self.room(part, size, ask)?;
        }
        let t = Instant::now();
        let mut session = match kept {
            Some(s) => s,
            None => self.open(part, size, &path)?,
        };
        let load = t.elapsed().as_secs_f64();
        let out = f(session.as_mut());
        if let Some(r) = self.resident.as_mut().filter(|r| keep && r.size == size) {
            *r.slot(part) = Some(session);
        }
        Ok((out?, load))
    }

    fn run(
        &mut self,
        image: &Rgbf,
        hole: &[f32],
        noise: &[f32],
        pipeline: Pipeline,
        told: &mut dyn FnMut(usize, usize),
        ask: &mut Ask,
    ) -> Result<Rgbf> {
        let (w, h) = (image.width, image.height);
        let total = Instant::now();
        let (decoded, mut times) = self.generate(image, hole, noise, pipeline, told, ask)?;
        times.drift = drift(image, hole, &decoded);
        let out = leveled(image, hole, &decoded).map(|(out, level, under)| {
            times.level = level;
            times.under = under;
            out
        });
        times.total = total.elapsed().as_secs_f64();
        self.times = times;
        log::info!(
            "remove {w}x{h} at {}: loads {:.2}s, encode {:.2}s, {} UNet calls {:.2}s, decode {:.2}s, {:.2}s in all ({:?}, decoder {}); outside the hole off by {:.4} where its detail is {:.4}, correlation {}; matched to the picture round the hole by gains {:.4?} and offsets {:.4?}",
            times.size,
            times.loads,
            times.encode,
            times.unet_calls,
            times.steps,
            times.decode,
            times.total,
            self.memory,
            if times.tiled { "in tiles" } else { "whole" },
            times.drift.off,
            times.drift.detail,
            times
                .drift
                .correlation
                .map_or("not asked (flat)".to_string(), |r| format!("{r:.3}")),
            times.level.gain,
            times.level.offset
        );
        out
    }

    /// The decoder's answer for the window, and the parts' times but
    /// the drift and the total.
    fn generate(
        &mut self,
        image: &Rgbf,
        hole: &[f32],
        noise: &[f32],
        pipeline: Pipeline,
        told: &mut dyn FnMut(usize, usize),
        ask: &mut Ask,
    ) -> Result<(Rgbf, Times)> {
        let (w, h) = (image.width, image.height);
        let size = self.check(image, hole)?;
        self.ran = Some((self.steps, size, self.way()));
        let l = size / 8;
        // A UNet a queue held at another size or sampler goes before
        // this removal's encoder opens, so it is never on the card
        // beside this removal's parts.
        if self.lets_unet_go() {
            // Nor one opened ahead, or kept by a removal that had the
            // room; one being opened is let land first, at whatever side
            // and sampler: opened ahead it is a 1024 one, and left to
            // land later it would stay open beside this removal's own.
            for steps in [Steps::Euler25, Steps::Lcm4] {
                for side in SIZES {
                    unet_slot().wait_open(&unet_path(&self.store, steps, side), OPEN_WAIT);
                }
            }
            if unet_slot().let_go_unless(|_| false) {
                log::info!("remove: the UNet held open let go before the encoder, for its memory");
            }
        } else if !self.memory.keeps(Part::Unet) {
            let want = self.path(Part::Unet, size);
            if unet_slot().let_go_unless(|p| p == want) {
                log::info!("remove: the UNet held for a queue of fills let go for another size");
            }
        }
        let mut times = Times {
            size,
            factor: 1.0,
            tiled: self.tiles(size),
            ..Times::default()
        };
        noise_fits(self.steps, 4 * l * l, noise)?;
        let steps = self.steps;
        let sampler = Sampler::new(steps);
        let of = sampler.calls();
        // Only where one may be put aside or was: an export's never is.
        let print = (self.pause.is_some() || self.partway.is_some()).then(|| {
            let unet = self.path(Part::Unet, size);
            print_of(image, hole, noise, pipeline, &unet, self.provider)
        });
        let resumed = self.partway.take_if(|p| Some(p.of) == print);
        let (picture, masked, square) = inputs(image, hole, size, pipeline);
        let mask = latent_mask(&square, size, pipeline.pool());

        let (mut x, masked_lat, begun) = match resumed {
            Some(p) => {
                log::info!("remove: goes on after {} of its {of} UNet calls", p.done);
                (p.x, p.masked, p.done)
            }
            None => {
                let t = Instant::now();
                let ((image_lat, masked_lat), load) = self.with(Part::Encoder, size, ask, |s| {
                    let shape = [1, 3, size, size];
                    Ok((s.vae(shape, &picture)?, s.vae(shape, &masked)?))
                })?;
                times.loads += load;
                times.encode = t.elapsed().as_secs_f64() - load;
                if image_lat.len() != 4 * l * l || masked_lat.len() != 4 * l * l {
                    return Err(Error::Shape(format!(
                        "the encoder gave {} latents for {size}",
                        image_lat.len()
                    )));
                }
                let latents: Vec<f32> = image_lat.iter().map(|z| z * SCALE).collect();
                (sampler.start(&latents, noise), masked_lat, 0)
            }
        };

        let mask16: Vec<f16> = mask.iter().map(|&v| f16::from_f32(v)).collect();
        let masked16: Vec<f16> = masked_lat
            .iter()
            .map(|&v| f16::from_f32(v * SCALE))
            .collect();
        let px = size as f32 / 1024.0;
        let ids: Vec<f16> = self
            .time_ids
            .iter()
            .map(|&v| f16::from_f32(v * px))
            .collect();
        let with = Conditions {
            prompt: self.prompt.clone(),
            pooled: self.pooled.clone(),
            ids,
        };
        // Out of `self`, which the UNet's run borrows.
        let (stop, pause) = (self.stop.take(), self.pause.take());
        let asked = || stop.as_ref().is_some_and(|s| s());
        let aside = |made: usize| pause.as_ref().is_some_and(|p| p(made));
        let mut done = begun;
        // Each call's seconds, and the card's memory after the first,
        // for the log: a card that reads its weights from the system's
        // memory is many times slower, and nothing else says so.
        let mut took: Vec<f64> = Vec::new();
        let mut card = None;
        told(done, of);
        let t = Instant::now();
        // One with only its decode left opens no UNet, and one put aside
        // before its first call here opens none either.
        let mut put_aside = !asked() && aside(0);
        let sampled = if done == of || put_aside {
            Ok(((), 0.0))
        } else {
            self.with(Part::Unet, size, ask, |s| {
                while done < of {
                    if asked() {
                        return Err(Error::Stopped);
                    }
                    if aside(done - begun) {
                        put_aside = true;
                        return Ok(());
                    }
                    sampler.step(done, &mut x, noise, |input, timestep| {
                        let mut sample: Vec<f16> = Vec::with_capacity(9 * l * l);
                        sample.extend(input.iter().map(|&v| f16::from_f32(v)));
                        sample.extend_from_slice(&mask16);
                        sample.extend_from_slice(&masked16);
                        let call = Instant::now();
                        let eps = s.unet(l, sample, timestep, &with)?;
                        took.push(call.elapsed().as_secs_f64());
                        if took.len() == 1 {
                            card = runtime::webgpu_memory_said();
                        }
                        Ok(eps)
                    })?;
                    done += 1;
                    told(done, of);
                }
                Ok(())
            })
        };
        let stopped = asked();
        put_aside |= sampled.is_ok() && aside(done - begun);
        (self.stop, self.pause) = (stop, pause);
        // Said of a removal stopped or failed part way as well.
        if !took.is_empty() {
            log::info!("remove: {}", calls_said(size, of, &took, card.as_deref()));
        }
        // One the card fell short of as its UNet was opened again is asked
        // for again, and goes on too.
        let short = done > 0 && matches!(sampled, Err(Error::Short(_)));
        if !stopped && (put_aside || short) {
            log::info!("remove: put aside after {done} of its {of} UNet calls");
            self.partway = print.map(|print| Partway {
                of: print,
                masked: masked_lat,
                x,
                done,
                calls: of,
            });
            sampled?;
            return Err(Error::Stopped);
        }
        let ((), load) = sampled?;
        if stopped {
            return Err(Error::Stopped);
        }
        times.loads += load;
        times.steps = t.elapsed().as_secs_f64() - load;
        times.unet_calls = done - begun;
        if x.iter().any(|v| !v.is_finite()) {
            return Err(Error::Implausible("the latents are not finite".into()));
        }

        let t = Instant::now();
        let unscaled: Vec<f32> = x.iter().map(|v| v / SCALE).collect();
        let (planes, load) = self.decode_planes(&unscaled, size, w, h, ask)?;
        times.loads += load;
        times.decode = t.elapsed().as_secs_f64() - load;
        Ok((cut(&planes, size, w, h)?, times))
    }
}

/// What the log says of a removal's UNet calls at `size`: how many of
/// `of` were made, the seconds each `took`, and the `card`'s memory
/// after the first.
fn calls_said(size: usize, of: usize, took: &[f64], card: Option<&str>) -> String {
    let each: Vec<String> = took.iter().map(|s| format!("{s:.2}")).collect();
    format!(
        "{} of {of} UNet calls at {size}, seconds each: {}; after the first, {}",
        took.len(),
        each.join(" "),
        card.unwrap_or("the card's memory not known")
    )
}

/// The registry's file of that name.
fn file(name: &str) -> &'static File {
    REMOVE
        .files
        .iter()
        .find(|f| f.name == name)
        .unwrap_or_else(|| panic!("{name} is not one of {}'s files", REMOVE.id))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The log's line of a removal's calls has each one's time, the
    /// first's slower load of its shaders with them.
    #[test]
    fn the_log_says_each_unet_calls_time() {
        assert_eq!(
            calls_said(1024, 24, &[5.5, 0.414], Some("a card: 1.00 GiB free")),
            "2 of 24 UNet calls at 1024, seconds each: 5.50 0.41; after the first, a card: 1.00 GiB free"
        );
        assert_eq!(
            calls_said(512, 3, &[0.1], None),
            "1 of 3 UNet calls at 512, seconds each: 0.10; after the first, the card's memory not known"
        );
    }

    /// A window is taken down to the side it runs at when past it: at
    /// [`MAX`] however far, at 512 by [`FACTOR`] at most; a side past
    /// [`MAX`] is [`MAX`].
    #[test]
    fn a_window_is_taken_to_its_side() {
        assert_eq!(taken_to(400, 300, 512).unwrap(), None);
        assert_eq!(taken_to(1000, 800, 512).unwrap(), Some(512));
        assert_eq!(taken_to(1000, 800, MAX).unwrap(), None);
        assert_eq!(taken_to(800, 2048, 512).unwrap(), Some(512));
        assert!(taken_to(800, 2049, 512).is_err());
        assert_eq!(taken_to(4096, 3000, MAX).unwrap(), Some(MAX));
        assert_eq!(taken_to(4096, 3000, 2 * MAX).unwrap(), Some(MAX));
        assert_eq!(taken_to(6928, 4856, MAX).unwrap(), Some(MAX));
        assert!(taken_to(0, 300, 512).is_err());
    }

    /// diffusers' `EulerDiscreteScheduler` from RORem's own config,
    /// `set_timesteps(25)` and the inpainting pipeline's cut at
    /// strength 0.99, dumped in float32 by diffusers 0.41.0 (the config
    /// was written by 0.30.0).
    const TIMESTEPS: [f32; 24] = [
        921.0, 881.0, 841.0, 801.0, 761.0, 721.0, 681.0, 641.0, 601.0, 561.0, 521.0, 481.0, 441.0,
        401.0, 361.0, 321.0, 281.0, 241.0, 201.0, 161.0, 121.0, 81.0, 41.0, 1.0,
    ];
    const SIGMAS: [f32; 25] = [
        9.338_079,
        7.562_391,
        6.197_038,
        5.134_433,
        4.297_55,
        3.630_654_3,
        3.093_010_2,
        2.654_545,
        2.292_854_8,
        1.991_091_8,
        1.736_474_4,
        1.519_217_6,
        1.331_763_6,
        1.168_216_5,
        1.023_925_8,
        0.895_172_36,
        0.778_923_8,
        0.672_633_2,
        0.574_050_8,
        0.481_003_28,
        0.391_038_36,
        0.300_580_95,
        0.201_793_57,
        0.041_314_48,
        0.0,
    ];

    #[test]
    fn the_schedule_is_diffusers_own() {
        let (ts, sigmas) = schedule(STEPS, STRENGTH);
        assert_eq!(ts, TIMESTEPS);
        assert_eq!(sigmas.len(), SIGMAS.len());
        for (i, (a, b)) in sigmas.iter().zip(SIGMAS).enumerate() {
            assert!(
                (a - b).abs() <= 1e-6 * b.max(1.0),
                "sigma {i}: {a} against {b}"
            );
        }
        // At full strength the whole schedule runs.
        assert_eq!(schedule(STEPS, 1.0).0.len(), STEPS);
    }

    /// diffusers' `LCMScheduler` from RORem's Euler config,
    /// `set_timesteps(4)` and the cut at strength 0.99 (diffusers
    /// 0.41.0, float32): the timesteps and their cumulative alphas.
    const LCM_ALL: [usize; 4] = [999, 759, 499, 259];
    const LCM_ALPHAS: [f64; 4] = [
        4.660_095_088e-3,
        5.221_289_024e-2,
        2.776_694_298e-1,
        6.589_752_436e-1,
    ];

    #[test]
    fn the_lcm_schedule_is_diffusers_own() {
        let lcm = Lcm::new(LCM_STEPS, STRENGTH);
        assert_eq!(lcm.timesteps, LCM_ALL[1..]);
        assert_eq!(Lcm::new(LCM_STEPS, 1.0).timesteps, LCM_ALL);
        let all = Lcm::new(LCM_STEPS, 1.0);
        for (i, want) in LCM_ALPHAS.iter().enumerate() {
            let got = all.alpha(i);
            assert!(
                (got - want).abs() <= 1e-6 * want,
                "{i}: {got} against {want}"
            );
        }
        assert_eq!(Steps::Lcm4.noises(), 3);
        assert_eq!(Steps::Euler25.noises(), 1);
    }

    /// One LCM step on a known input, sin(0.7 i) for the latents and
    /// cos(0.3 i) for the UNet's noise, i from 0 to 15, against
    /// diffusers' `LCMScheduler.step`: at 759 with the noise its
    /// generator drew (torch's seed 0), and at 259, the last, with none.
    #[test]
    fn an_lcm_step_is_diffusers_own() {
        let sample: Vec<f32> = (0..16).map(|i| (i as f32 * 0.7).sin()).collect();
        let eps: Vec<f32> = (0..16).map(|i| (i as f32 * 0.3).cos()).collect();
        let noise = [
            -1.125_839_8,
            -1.152_360_2,
            -0.250_578_58,
            -0.433_878_8,
            0.848_710_36,
            0.692_009_15,
            -0.316_012_77,
            -2.115_219_4,
            0.322_274_92,
            -1.263_334_8,
            0.349_983_2,
            0.308_133_93,
            0.119_841_51,
            1.237_657_9,
            1.116_777_2,
            -0.247_278_15,
        ];
        let next = [
            -3.201_925,
            -1.638_571_9,
            0.206_624_18,
            0.226_319_94,
            0.680_310_6,
            -0.379_607_08,
            -1.768_420_6,
            -2.929_927_3,
            0.473_650_7,
            0.994_773_5,
            4.035_123_3,
            4.757_647,
            4.085_919_4,
            3.417_526_2,
            1.204_688_2,
            -1.765_562_3,
        ];
        let last = [
            -0.719_38,
            0.106_343_45,
            0.620_217_56,
            0.616_189_4,
            0.151_989_56,
            -0.483_006_83,
            -0.910_224_6,
            -0.847_079_16,
            -0.247_173_19,
            0.671_083_7,
            1.521_503_9,
            1.927_669_5,
            1.697_866_4,
            0.915_309_97,
            -0.098_771_8,
            -0.932_03,
        ];
        let lcm = Lcm::new(LCM_STEPS, STRENGTH);
        for (i, noise, want) in [(0, Some(&noise[..]), next), (2, None, last)] {
            let mut x = sample.clone();
            lcm.step(i, &mut x, &eps, noise);
            for (k, (a, b)) in x.iter().zip(want).enumerate() {
                assert!(
                    (a - b).abs() <= 1e-5 * b.abs().max(1.0),
                    "step {i}, {k}: {a} against {b}"
                );
            }
        }
    }

    /// Four steps on a stand-in UNet that answers its input as the
    /// noise: the same seed makes the same latents, another seed others,
    /// and every call sees one of the schedule's timesteps.
    #[test]
    fn four_steps_are_the_seeds() {
        let n = 4 * 8 * 8;
        let latents: Vec<f32> = (0..n).map(|i| (i as f32 * 0.37).sin()).collect();
        let run = |seed| {
            let mut seen = Vec::new();
            let noise = normals(Steps::Lcm4.noises() * n, seed);
            let x = sample(Steps::Lcm4, &latents, &noise, |input, t| {
                seen.push(t);
                Ok(input.to_vec())
            })
            .unwrap();
            (x, seen)
        };
        let (a, seen) = run(7);
        assert_eq!(seen, [759.0, 499.0, 259.0]);
        assert!(a.iter().all(|v| v.is_finite()));
        assert_eq!(a, run(7).0);
        assert_ne!(a, run(8).0);
        // Too little noise is refused.
        assert!(matches!(
            sample(Steps::Lcm4, &latents, &normals(n, 7), |i, _| Ok(i.to_vec())),
            Err(Error::Shape(_))
        ));
    }

    /// A load runs 25 steps whatever the store holds; four are taken
    /// only with the four-step files beside the remove's, and refused
    /// as missing otherwise. Nothing is opened: the files are blanks
    /// of their published sizes.
    #[test]
    fn four_steps_are_asked_for_and_want_their_files() {
        let root = std::env::temp_dir().join(format!(
            "greycard-remove-steps-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        greycard_core::testing::remove_dir_retry(&root);
        let store = Store::at(&root);
        let lay = |m: &crate::Model| {
            for f in m.files {
                let path = store.path(m, f);
                std::fs::create_dir_all(path.parent().unwrap()).unwrap();
                std::fs::File::create(&path)
                    .unwrap()
                    .set_len(f.bytes)
                    .unwrap();
            }
        };
        lay(&REMOVE);
        let mut remove = Remove::load(&store, &[Provider::WebGpu]).expect("load");
        assert_eq!(remove.steps(), Steps::Euler25);
        assert!(!remove.has_fast());
        assert!(matches!(
            remove.set_steps(Steps::Lcm4),
            Err(Error::Missing(_))
        ));
        assert_eq!(remove.steps(), Steps::Euler25);
        lay(&REMOVE_FAST);
        let mut remove = Remove::load(&store, &[Provider::WebGpu]).expect("load");
        assert_eq!(remove.steps(), Steps::Euler25, "not chosen by the store");
        assert!(remove.has_fast());
        remove.set_steps(Steps::Lcm4).expect("four steps");
        assert_eq!(remove.steps(), Steps::Lcm4);
        remove.set_steps(Steps::Euler25).expect("25 steps");
        assert_eq!(remove.steps(), Steps::Euler25);
        greycard_core::testing::remove_dir_retry(&root);
    }

    #[test]
    fn the_steps_are_read_from_the_environment() {
        assert_eq!(Steps::from_env(None), None);
        assert_eq!(Steps::from_env(Some("4")), Some(Steps::Lcm4));
        assert_eq!(Steps::from_env(Some("25")), Some(Steps::Euler25));
        assert_eq!(Steps::from_env(Some("8")), None);
    }

    #[test]
    fn the_window_is_run_at_the_smaller_square_that_holds_it() {
        assert_eq!(size_for(1, 1), Some(512));
        assert_eq!(size_for(512, 300), Some(512));
        assert_eq!(size_for(513, 8), Some(1024));
        assert_eq!(size_for(300, 900), Some(1024));
        assert_eq!(size_for(1024, 1024), Some(1024));
        assert_eq!(size_for(1025, 10), None);
        assert_eq!(size_for(0, 10), None);
        assert_eq!(run_size(300, 200), Some(512));
        assert_eq!(run_size(600, 200), Some(1024));
        assert_eq!(run_size(1800, 900), Some(1024));
        assert_eq!(run_size(FACTOR * MAX + 1, 10), Some(1024));
        assert_eq!(run_size(15000, 10000), Some(1024));
        assert_eq!(run_size(0, 10), None);
    }

    #[test]
    fn the_noise_is_the_seeds_and_standard() {
        let a = normals(65_536, 7);
        assert_eq!(a, normals(65_536, 7));
        assert_ne!(a, normals(65_536, 8));
        let mean = a.iter().map(|&v| f64::from(v)).sum::<f64>() / a.len() as f64;
        let var = a
            .iter()
            .map(|&v| (f64::from(v) - mean).powi(2))
            .sum::<f64>()
            / a.len() as f64;
        assert!(mean.abs() < 0.02, "{mean}");
        assert!((var - 1.0).abs() < 0.03, "{var}");
    }

    #[test]
    fn a_thin_stroke_reaches_the_latents() {
        // A stroke 3 pixels wide at rows 10 to 12: no block's top left
        // pixel is in it, but every block it crosses is in the hole.
        let size = 512;
        let hole: Vec<bool> = (0..size * size)
            .map(|i| (10..13).contains(&(i / size)))
            .collect();
        let any = latent_mask(&hole, size, Pool::Any);
        let top = latent_mask(&hole, size, Pool::TopLeft);
        assert_eq!(any.len(), 64 * 64);
        assert!(top.iter().all(|&v| v == 0.0));
        assert!(any[64..128].iter().all(|&v| v == 1.0));
        assert_eq!(any.iter().sum::<f32>(), 64.0);
        // A block wholly in the hole is in it either way.
        let hole: Vec<bool> = (0..size * size)
            .map(|i| (16..24).contains(&(i / size)))
            .collect();
        assert_eq!(
            latent_mask(&hole, size, Pool::Any),
            latent_mask(&hole, size, Pool::TopLeft)
        );
    }

    #[test]
    fn a_small_window_is_mirrored_out_with_its_hole() {
        let (w, h) = (5, 3);
        let image = Rgbf::new(
            w,
            h,
            (0..w * h * 3).map(|i| (i / 3) as f32 / 20.0).collect(),
        );
        let mut hole = vec![0.0; w * h];
        hole[w + 4] = 1.0;
        let (picture, masked, mask) = squared(&image, &hole, 512);
        let n = 512 * 512;
        // Pixel (4, 1) is the hole, and its mirror at (4, 3) and (4,
        // 5), and (4 + 8 = 12, 1) on the next fold.
        for (x, y) in [(4, 1), (4, 3), (12, 1)] {
            assert!(mask[y * 512 + x], "({x}, {y})");
            assert_eq!(masked[y * 512 + x], 0.0);
        }
        assert!(!mask[0]);
        // Mirrored: column 5 is column 3, row 3 is row 1.
        assert_eq!(picture[512 + 5], picture[512 + 3]);
        assert_eq!(picture[3 * 512], picture[512]);
        // In -1 to 1.
        assert_eq!(picture[0], -1.0);
        assert!((picture[2 * n + 2 * 512 + 3] - ((13.0 / 20.0) * 2.0 - 1.0)).abs() < 1e-6);
    }

    /// What the sampler starts from: ours has nothing of an orange
    /// object under the hole in it, not in the window nor in its
    /// mirrored copies past the window's edges, which the object runs
    /// off; the reference's has it. The conditioning, the hole blanked,
    /// is the same either way, and outside the hole so is the start.
    #[test]
    fn the_start_has_nothing_of_what_the_hole_covers() {
        let (w, h) = (300, 200);
        let orange = [0.95f32, 0.42, 0.06];
        // Water: blue-green with a ripple, no red past 0.35.
        let water = |x: usize, y: usize| {
            let r = 0.05 * ((x as f32 * 0.21).sin() + (y as f32 * 0.13).cos());
            [0.2 + r, 0.4 + r, 0.5 + r]
        };
        // An object in the bottom right corner, off both edges, and a
        // hole well past it.
        let inside = |x: usize, y: usize, r: f32| {
            let (dx, dy) = ((x as f32 - 280.0) / r, (y as f32 - 185.0) / (0.6 * r));
            dx * dx + dy * dy <= 1.0
        };
        let mut data = Vec::with_capacity(w * h * 3);
        let mut hole = Vec::with_capacity(w * h);
        for y in 0..h {
            for x in 0..w {
                data.extend_from_slice(&if inside(x, y, 120.0) {
                    orange
                } else {
                    water(x, y)
                });
                hole.push(f32::from(u8::from(inside(x, y, 150.0))));
            }
        }
        let image = Rgbf::new(w, h, data);
        let size = size_for(w, h).expect("a size");
        let (ours, masked, square) = inputs(&image, &hole, size, Pipeline::Ours);
        let (theirs, reference_masked, reference_square) =
            inputs(&image, &hole, size, Pipeline::Reference);
        assert_eq!((&masked, &square), (&reference_masked, &reference_square));
        let n = size * size;
        let red = |planes: &[f32], d: usize| (planes[d] + 1.0) / 2.0;
        let (mut most, mut orange_in_theirs, mut mirrored) = (0.0f32, 0, 0);
        for (d, &m) in square.iter().enumerate() {
            if !m {
                for c in 0..3 {
                    assert_eq!(ours[c * n + d], theirs[c * n + d]);
                }
                continue;
            }
            most = most.max(red(&ours, d));
            orange_in_theirs += usize::from(red(&theirs, d) > 0.9);
            let (x, y) = (d % size, d / size);
            mirrored += usize::from(x >= w || y >= h);
        }
        assert!(mirrored > 0, "the hole runs off the window into its mirror");
        assert!(orange_in_theirs > 0);
        assert!(most < 0.35, "red up to {most} in the start under the hole");
    }

    fn flat(w: usize, h: usize, v: f32) -> Rgbf {
        Rgbf::new(w, h, vec![v; w * h * 3])
    }

    #[test]
    fn the_answer_is_the_picture_outside_and_the_removal_under_the_hole() {
        let (w, h) = (16, 16);
        let image = Rgbf::new(w, h, (0..w * h * 3).map(|i| (i % 7) as f32 / 6.0).collect());
        let mut hole = vec![0.0; w * h];
        hole[5 * w + 5] = 1.0;
        hole[5 * w + 6] = 0.5;
        // The decoder the picture outside, 0.9 inside (one off by a
        // level is matched first: the test above).
        let mut decoded = image.clone();
        for c in 0..3 {
            decoded.data[(5 * w + 5) * 3 + c] = 0.9;
            decoded.data[(5 * w + 6) * 3 + c] = 0.9;
        }
        let out = composite(&image, &hole, &decoded).unwrap();
        assert_eq!(out.at(0, 0), image.at(0, 0));
        for v in out.at(5, 5) {
            assert!((v - 0.9).abs() < 1e-5, "{v}");
        }
        // Half way where the hole is half.
        let p = image.at(6, 5);
        for (got, p) in out.at(6, 5).iter().zip(p) {
            assert!((got - (p + 0.9) / 2.0).abs() < 1e-5);
        }
        // Past 1 outside: clamped, as the fill gives it.
        let bright = flat(w, h, 1.5);
        let out = composite(&bright, &hole, &flat(w, h, 1.0)).unwrap();
        assert_eq!(out.at(0, 0), [1.0; 3]);
    }

    #[test]
    fn a_decoder_answer_far_from_the_picture_is_refused() {
        let (w, h) = (16, 16);
        let image = flat(w, h, 0.5);
        let hole: Vec<f32> = (0..w * h).map(|i| if i < 20 { 1.0 } else { 0.0 }).collect();
        assert!(matches!(
            composite(&image, &hole, &flat(w, h, 0.9)),
            Err(Error::Implausible(_))
        ));
        let mut nan = flat(w, h, 0.5);
        nan.data[0] = f32::NAN;
        assert!(matches!(
            composite(&image, &hole, &nan),
            Err(Error::Implausible(_))
        ));
        // Near the picture is a removal.
        assert!(composite(&image, &hole, &flat(w, h, 0.51)).is_ok());
        // A busy window may stray further: stripes a pixel wide, 0.2
        // apart, have a detail of 0.1 and allow 0.22.
        let stripes = Rgbf::new(
            w,
            h,
            (0..w * h * 3)
                .map(|i| if (i / 3) % 2 == 0 { 0.4 } else { 0.6 })
                .collect(),
        );
        let d = drift(&stripes, &hole, &flat(w, h, 0.5));
        assert!((d.off - 0.1).abs() < 1e-5, "{d:?}");
        assert!((d.detail - 0.1).abs() < 0.01, "{d:?}");
        // Stripes a pixel wide are grain to the latents' grid: their
        // blocks are flat, so a smooth answer is not asked to follow.
        assert_eq!(d.correlation, None);
        assert!(composite(&stripes, &hole, &flat(w, h, 0.5)).is_ok());
        assert!(composite(&image, &hole, &flat(w, h, 0.6)).is_err());
        assert_eq!(drift(&image, &hole, &flat(w, h, 0.51)).correlation, None);
    }

    /// Stripes 8 pixels wide under a fine checker: the drift bound
    /// passes a flat answer on them and the stripes shifted a stripe
    /// over, both off by about 0.1 where the checker allows 0.4; the
    /// correlation of the blocks refuses both, and passes the stripes
    /// smoothed of their checker.
    #[test]
    fn an_answer_that_does_not_follow_the_picture_is_refused() {
        let (w, h) = (32, 32);
        let hole: Vec<f32> = (0..w * h).map(|i| if i < 20 { 1.0 } else { 0.0 }).collect();
        let picture = |shift: usize, checker: f32| {
            Rgbf::new(
                w,
                h,
                (0..w * h * 3)
                    .map(|i| {
                        let (x, y) = ((i / 3) % w, (i / 3) / w);
                        let stripe = if ((x + shift) / 8).is_multiple_of(2) {
                            0.4
                        } else {
                            0.6
                        };
                        stripe + if (x + y) % 2 == 0 { checker } else { -checker }
                    })
                    .collect(),
            )
        };
        let stripes = picture(0, 0.15);
        let d = drift(&stripes, &hole, &flat(w, h, 0.5));
        assert!(d.off < 0.02 + 2.0 * d.detail, "inside the bound: {d:?}");
        assert_eq!(d.correlation, Some(0.0), "{d:?}");
        assert!(matches!(
            composite(&stripes, &hole, &flat(w, h, 0.5)),
            Err(Error::Implausible(_))
        ));
        let shifted = picture(8, 0.15);
        let d = drift(&stripes, &hole, &shifted);
        assert!(d.off < 0.02 + 2.0 * d.detail, "inside the bound: {d:?}");
        assert!(d.correlation.is_some_and(|r| r < -0.9), "{d:?}");
        assert!(composite(&stripes, &hole, &shifted).is_err());
        let smooth = picture(0, 0.0);
        assert!(
            drift(&stripes, &hole, &smooth)
                .correlation
                .is_some_and(|r| r > 0.99)
        );
        assert!(composite(&stripes, &hole, &smooth).is_ok());
    }

    /// A flat sky with grain: structure of 0.002 under grain of 0.005,
    /// and the VAE's smooth answer. Taken pixel by pixel the two
    /// correlate at about 0.37, grain against none; on the blocks the
    /// picture is flat and no correlation is asked. A gentle gradient
    /// under the same grain is asked, and the smooth answer follows it.
    #[test]
    fn a_smooth_answer_on_a_grainy_sky_is_taken() {
        let (w, h) = (256, 256);
        let mut state = 0x5ca1_ab1e_u64;
        let mut gauss = move || {
            let mut u = || {
                state ^= state << 13;
                state ^= state >> 7;
                state ^= state << 17;
                ((state >> 11) as f32 + 0.5) / (1u64 << 53) as f32
            };
            let (u1, u2) = (u(), u());
            (-2.0 * u1.ln()).sqrt() * (std::f32::consts::TAU * u2).cos()
        };
        let hole: Vec<f32> = (0..w * h)
            .map(|i| {
                let (x, y) = (i % w, i / w);
                f32::from(u8::from((96..160).contains(&x) && (96..160).contains(&y)))
            })
            .collect();
        for (slope, asked) in [(0.002f32 * 3.46, false), (0.05, true)] {
            // A ramp from top to bottom whose standard deviation is
            // about `slope` / 3.46.
            let smooth = |y: usize| 0.5 + slope * (y as f32 / h as f32 - 0.5);
            let mut grainy = Vec::with_capacity(w * h * 3);
            let mut answer = Vec::with_capacity(w * h * 3);
            for i in 0..w * h {
                let v = smooth(i / w);
                let g = 0.005 * gauss();
                grainy.extend([v + g; 3]);
                answer.extend([v; 3]);
            }
            let (grainy, answer) = (Rgbf::new(w, h, grainy), Rgbf::new(w, h, answer));
            let d = drift(&grainy, &hole, &answer);
            assert_eq!(d.correlation.is_some(), asked, "{slope}: {d:?}");
            assert!(d.correlation.is_none_or(|r| r > 0.9), "{slope}: {d:?}");
            assert!(composite(&grainy, &hole, &answer).is_ok(), "{slope}: {d:?}");
        }
    }

    #[test]
    fn it_is_not_offered_without_webgpu() {
        let store = Store::at("/nonexistent/greycard-models");
        assert!(matches!(
            Remove::load(&store, &[Provider::Cpu]),
            Err(Error::Unsupported(_))
        ));
        assert!(matches!(
            Remove::load(&store, &[Provider::WebGpu, Provider::Cpu]),
            Err(Error::Missing(_))
        ));
    }

    #[test]
    fn the_tiles_cover_the_square_and_overlap() {
        assert_eq!(starts(1024, TILE, OVERLAP), [0, 256, 512]);
        assert_eq!(starts(1024, TILE, 0), [0, 512]);
        assert_eq!(starts(1024, TILE, 384), [0, 128, 256, 384, 512]);
        assert_eq!(starts(512, TILE, OVERLAP), [0]);
        // On the latents' grid even where the spacing is not.
        let at = starts(1000, 512, 100);
        assert_eq!((at[0], *at.last().unwrap()), (0, 488));
        assert!(at.iter().all(|s| s % 8 == 0));
        assert!(at.windows(2).all(|p| p[0] + 512 - p[1] >= 100));
    }

    #[test]
    fn the_ramps_sum_to_one_across_an_overlap() {
        let at = starts(1024, TILE, OVERLAP);
        for p in 0..1024 {
            let sum: f32 = at
                .iter()
                .enumerate()
                .filter(|(_, s)| (**s..**s + TILE).contains(&p))
                .map(|(k, s)| ramp(&at, k, TILE, p - s))
                .sum();
            assert!((sum - 1.0).abs() < 1e-6, "{p}: {sum}");
        }
        // Outside any overlap a tile is itself.
        assert_eq!(ramp(&at, 0, TILE, 100), 1.0);
        assert_eq!(ramp(&at, 2, TILE, 500), 1.0);
    }

    /// Tiles cut from a square and blended back give the square, to
    /// rounding; tiles that each answer a constant of their own blend
    /// with no step between them.
    #[test]
    fn the_blend_puts_tiles_back_together() {
        let (side, tile, channels) = (64, 32, 2);
        let square: Vec<f32> = (0..channels * side * side)
            .map(|i| ((i * 37) % 101) as f32 / 100.0)
            .collect();
        let at = starts(side, tile, 16);
        assert_eq!(at, [0, 16, 32]);
        let back = blend(side, channels, tile, &at, &at, |x, y| {
            Ok(crop(&square, channels, side, x, y, tile))
        })
        .unwrap();
        for (a, b) in back.iter().zip(&square) {
            assert!((a - b).abs() < 1e-5, "{a} against {b}");
        }
        let steps = blend(side, 1, tile, &at, &at, |x, y| {
            Ok(vec![(x + y) as f32; tile * tile])
        })
        .unwrap();
        for row in steps.chunks(side) {
            assert!(row.windows(2).all(|p| (p[1] - p[0]).abs() <= 1.0 + 1e-4));
        }
        // Tiles kept only as far as a narrower window leave the rest
        // empty and the window whole.
        let back = blend(side, channels, tile, &at[..2], &at, |x, y| {
            Ok(crop(&square, channels, side, x, y, tile))
        })
        .unwrap();
        for y in 0..side {
            for x in 0..side {
                let i = y * side + x;
                if x < 48 {
                    assert!((back[i] - square[i]).abs() < 1e-5);
                } else {
                    assert_eq!(back[i], 0.0);
                }
            }
        }
    }

    /// A `w` × `h` picture of `f` at each pixel's place, the same in
    /// every channel, a hole of radius 40 in its middle, and the
    /// decoder's answer the picture times `gain` plus `offset`.
    fn leveled_case(
        f: impl Fn(f32, f32, usize) -> f32,
        gain: f32,
        offset: f32,
    ) -> (Rgbf, Vec<f32>, Rgbf) {
        let (w, h) = (256, 192);
        let image = Rgbf::new(
            w,
            h,
            (0..w * h)
                .flat_map(|i| [f((i % w) as f32, (i / w) as f32, i); 3])
                .collect(),
        );
        let hole = (0..w * h)
            .map(|i| {
                let (x, y) = ((i % w) as f32 - 120.0, (i / w) as f32 - 90.0);
                f32::from(u8::from(x * x + y * y < 40.0 * 40.0))
            })
            .collect();
        let decoded = Rgbf::new(
            w,
            h,
            image.data.iter().map(|&v| v * gain + offset).collect(),
        );
        (image, hole, decoded)
    }

    /// The mean of `d` less `image` over the ring round `hole`.
    fn ring_off(image: &Rgbf, hole: &[f32], d: &Rgbf) -> [f64; 3] {
        let ring = ring(hole, image.width, image.height, RING);
        let n = ring.iter().filter(|&&r| r).count() as f64;
        let mut s = [0.0f64; 3];
        for (i, _) in ring.iter().enumerate().filter(|(_, r)| **r) {
            for (c, v) in s.iter_mut().enumerate() {
                *v += f64::from(d.data[i * 3 + c] - image.data[i * 3 + c]) / n;
            }
        }
        s
    }

    /// The composite of `decoded` is the picture to the bit outside
    /// the hole and within `inside` of it under the hole after the
    /// ring's match alone, within `under` after the match across the
    /// hole's edge too (which reads the texture at the edge, so is
    /// looser on a picture of strong patches).
    fn composite_within(image: &Rgbf, hole: &[f32], decoded: &Rgbf, inside: f32, under: f32) {
        let ringed = level(image, hole, decoded).apply(decoded);
        let out = composite(image, hole, decoded).expect("an honest answer");
        for (i, &m) in hole.iter().enumerate() {
            for c in 0..3 {
                let (a, b) = (out.data[i * 3 + c], image.data[i * 3 + c]);
                if m <= 0.0 {
                    assert_eq!(a.to_bits(), b.to_bits());
                } else {
                    let r = ringed.data[i * 3 + c];
                    assert!((r - b).abs() < inside, "{r} against {b}");
                    assert!((a - b).abs() < under, "{a} against {b}");
                }
            }
        }
    }

    /// A decoder's answer a little dark and flat, the picture times
    /// 0.99 less 0.003, on a ring of grain round a flat grey: too
    /// even for a gain, so the offset alone, which brings the ring's
    /// mean back and leaves under the hole a hundredth of the grain.
    #[test]
    fn an_even_ring_is_matched_by_its_offset() {
        let grain = |i: usize| ((i * 7919) % 101) as f32 / 101.0 * 0.04;
        let (image, hole, decoded) = leveled_case(|_, _, i| 0.4 + grain(i), 0.99, -0.003);
        assert!(
            ring_off(&image, &hole, &decoded)
                .iter()
                .all(|v| *v < -0.006)
        );
        let l = level(&image, &hole, &decoded);
        assert_eq!(l.gain, [1.0; 3]);
        for o in l.offset {
            assert!((o - (0.01 * 0.42 + 0.003)).abs() < 2e-4, "{o}");
        }
        for v in ring_off(&image, &hole, &l.apply(&decoded)) {
            assert!(v.abs() < 1e-4, "{v}");
        }
        composite_within(&image, &hole, &decoded, 5e-4, 2e-3);
        // No hole, or nothing round it: nothing to match by.
        let (w, h) = (image.width, image.height);
        assert_eq!(level(&image, &vec![0.0; w * h], &decoded), Level::NONE);
        assert_eq!(level(&image, &vec![1.0; w * h], &decoded), Level::NONE);
    }

    /// The same answer on a ring of wide range, light and dark
    /// patches: the gain is fitted, 1 / 0.99, and the ring and the hole
    /// come back to the picture.
    #[test]
    fn a_wide_ring_is_matched_by_a_gain() {
        let patches = |x: f32, y: f32, _| 0.5 + 0.4 * (x / 10.0).sin() * (y / 12.0).sin();
        let (image, hole, decoded) = leveled_case(patches, 0.99, -0.003);
        let l = level(&image, &hole, &decoded);
        for (g, o) in l.gain.iter().zip(l.offset) {
            assert!((g - 1.0 / 0.99).abs() < 1e-3, "{g}");
            assert!((o - 0.003 / 0.99).abs() < 1e-3, "{o}");
        }
        for v in ring_off(&image, &hole, &l.apply(&decoded)) {
            assert!(v.abs() < 1e-4, "{v}");
        }
        composite_within(&image, &hole, &decoded, 1e-4, 5e-3);
        // A gain past what a decoder gives is a bad fit: the offset
        // alone.
        let (image, hole, decoded) = leveled_case(patches, 0.8, 0.0);
        let l = level(&image, &hole, &decoded);
        assert_eq!(l.gain, [1.0; 3]);
        for v in ring_off(&image, &hole, &l.apply(&decoded)) {
            assert!(v.abs() < 1e-3, "{v}");
        }
    }

    #[test]
    fn the_ring_is_the_band_round_the_hole() {
        let (w, h) = (20, 10);
        let hole: Vec<f32> = (0..w * h)
            .map(|i| f32::from(u8::from(i % w == 5 && i / w == 5)))
            .collect();
        let r = ring(&hole, w, h, 2);
        assert_eq!(r.iter().filter(|&&v| v).count(), 24);
        assert!(!r[5 * w + 5] && r[3 * w + 3] && r[7 * w + 7] && !r[2 * w + 5]);
    }

    /// A machine of `gib` GiB as the system reports it: a Mac's
    /// `hw.memsize` is the GiB it is sold as, a Linux box's a little
    /// under.
    fn machine(gib: f64, unified: bool) -> Option<Machine> {
        Some(Machine {
            memory: Some((gib * (1u64 << 30) as f64) as u64),
            unified: Some(unified),
            source: (!unified).then_some("Vulkan's largest device-local heap"),
        })
    }

    fn chosen(machine: Option<Machine>) -> (Memory, Vae) {
        let p = policy(machine, None, None);
        (p.memory, p.vae)
    }

    #[test]
    fn unified_memory_keeps_more_open_as_it_grows() {
        let one = (Memory::OneAtATime, Vae::Tiled);
        let unet = (Memory::UnetResident, Vae::Tiled);
        let whole = (Memory::UnetResident, Vae::Whole);
        let all = (Memory::Resident, Vae::Whole);
        assert_eq!(chosen(machine(8.0, true)), one);
        assert_eq!(chosen(machine(14.0, true)), one);
        assert_eq!(chosen(machine(15.4, true)), unet);
        assert_eq!(chosen(machine(16.0, true)), unet);
        assert_eq!(chosen(machine(18.0, true)), unet);
        assert_eq!(chosen(machine(22.4, true)), unet);
        assert_eq!(chosen(machine(22.6, true)), whole);
        assert_eq!(chosen(machine(24.0, true)), whole);
        assert_eq!(chosen(machine(31.2, true)), all);
        assert_eq!(chosen(machine(36.0, true)), all);
        assert_eq!(chosen(machine(128.0, true)), all);
    }

    #[test]
    fn a_discrete_card_read_or_misread_keeps_to_one_at_a_time() {
        let one = (Memory::OneAtATime, Vae::Tiled);
        let card = |memory: Option<u64>| {
            Some(Machine {
                memory,
                unified: Some(false),
                source: memory.map(|_| "DXGI's dedicated video memory"),
            })
        };
        for memory in [
            None,
            Some(0),
            Some(1),
            Some(12 << 30),
            Some(24 << 30),
            Some(u64::MAX),
        ] {
            assert_eq!(chosen(card(memory)), one, "{memory:?}");
        }
        assert_eq!(
            policy(card(None), None, None).why,
            "a discrete card, its memory not known"
        );
        assert_eq!(
            policy(card(Some(0)), None, None).why,
            "a discrete card's 0.0 GiB from DXGI's dedicated video memory, held to one at a time"
        );
        // A card's memory with no source still names one.
        let bare = Some(Machine {
            memory: Some(12 << 30),
            unified: Some(false),
            source: None,
        });
        assert_eq!(
            policy(bare, None, None).why,
            "a discrete card's 12.0 GiB from the backend, held to one at a time"
        );
    }

    #[test]
    fn a_discrete_card_or_an_unknown_machine_keeps_to_one_at_a_time() {
        let one = (Memory::OneAtATime, Vae::DEFAULT);
        assert_eq!(chosen(machine(64.0, false)), one);
        assert_eq!(chosen(None), one);
        let silent = Some(Machine {
            memory: None,
            unified: Some(true),
            source: None,
        });
        assert_eq!(chosen(silent), one);
        let no_adapter = Some(Machine {
            memory: Some(64 << 30),
            unified: None,
            source: None,
        });
        assert_eq!(chosen(no_adapter), one);
    }

    #[test]
    fn the_environment_wins_over_the_machine() {
        let big = machine(64.0, true);
        let small = machine(8.0, false);
        let p = policy(big, Some("0"), None);
        assert_eq!((p.memory, p.vae), (Memory::OneAtATime, Vae::Whole));
        assert_eq!(policy(big, Some("unet"), None).memory, Memory::UnetResident);
        assert_eq!(policy(big, None, Some("1")).vae, Vae::Tiled);
        let p = policy(small, Some("1"), Some("0"));
        assert_eq!((p.memory, p.vae), (Memory::Resident, Vae::Whole));
        assert_eq!(
            policy(small, Some("unet"), None).memory,
            Memory::UnetResident
        );
        // Anything else leaves it to the machine.
        assert_eq!(policy(big, Some("yes"), Some("")).memory, Memory::Resident);
        assert_eq!(policy(big, Some("yes"), Some("")).vae, Vae::Whole);
    }

    #[test]
    fn the_log_says_what_chose() {
        assert_eq!(
            policy(machine(24.0, true), None, None).why,
            "24 GiB unified"
        );
        assert_eq!(
            policy(machine(24.0, true), Some("1"), None).why,
            "24 GiB unified, GREYCARD_REMOVE_RESIDENT=1"
        );
        assert_eq!(
            policy(machine(15.9, false), None, Some("0")).why,
            "a discrete card's 15.9 GiB from Vulkan's largest device-local heap, held to one at a time, GREYCARD_REMOVE_TILED=0"
        );
        let unread = Some(Machine {
            memory: None,
            unified: Some(false),
            source: None,
        });
        assert_eq!(
            policy(unread, Some("unet"), None).why,
            "a discrete card, its memory not known, GREYCARD_REMOVE_RESIDENT=unet"
        );
        let no_adapter = Some(Machine {
            memory: Some(64 << 30),
            unified: None,
            source: None,
        });
        assert_eq!(
            policy(no_adapter, None, None).why,
            "no GPU adapter named, its memory not known"
        );
    }

    #[test]
    fn each_mode_keeps_its_parts() {
        let parts = [Part::Encoder, Part::Unet, Part::Decoder];
        let kept = |m: Memory| parts.map(|p| m.keeps(p));
        assert_eq!(kept(Memory::Resident), [true; 3]);
        assert_eq!(kept(Memory::UnetResident), [false, true, false]);
        assert_eq!(kept(Memory::OneAtATime), [false; 3]);
        // A queue keeps the UNet in every mode up to its size, and
        // nothing more.
        let queued = |m: Memory, size| parts.map(|p| m.keeps_queued(p, true, size, 512));
        assert_eq!(queued(Memory::Resident, 512), [true; 3]);
        assert_eq!(queued(Memory::UnetResident, 512), [false, true, false]);
        assert_eq!(queued(Memory::OneAtATime, 512), [false, true, false]);
        assert_eq!(queued(Memory::OneAtATime, 1024), [false; 3]);
        assert_eq!(queued(Memory::UnetResident, 1024), [false, true, false]);
        let none = |size| parts.map(|p| Memory::OneAtATime.keeps_queued(p, true, size, 0));
        assert_eq!(none(512), [false; 3]);
        let all = |size| parts.map(|p| Memory::OneAtATime.keeps_queued(p, true, size, 1024));
        assert_eq!(all(1024), [false, true, false]);
        for m in [Memory::Resident, Memory::UnetResident, Memory::OneAtATime] {
            for size in SIZES {
                assert_eq!(parts.map(|p| m.keeps_queued(p, false, size, 1024)), kept(m));
            }
        }
    }

    /// A queue keeps the UNet at 512 from a card of 12 GB and never at
    /// 1024 on a card, however large; on unified memory at 512 from 16
    /// GB and at 1024 from 24; and never where the memory is not known.
    #[test]
    fn a_queue_holds_its_unet_by_the_machines_memory() {
        assert_eq!(queued_up_to(machine(7.8, false)), 0);
        assert_eq!(queued_up_to(machine(11.4, false)), 0);
        assert_eq!(queued_up_to(machine(11.8, false)), 512);
        assert_eq!(queued_up_to(machine(13.6, false)), 512);
        assert_eq!(queued_up_to(machine(15.9, false)), 512);
        assert_eq!(queued_up_to(machine(31.5, false)), 512);
        assert_eq!(queued_up_to(machine(47.5, false)), 512);
        assert_eq!(queued_up_to(machine(14.0, true)), 0);
        assert_eq!(queued_up_to(machine(15.6, true)), 512);
        assert_eq!(queued_up_to(machine(23.4, true)), 1024);
        assert_eq!(queued_up_to(None), 0);
        let unread = Some(Machine {
            memory: None,
            unified: Some(false),
            source: None,
        });
        assert_eq!(queued_up_to(unread), 0);
        let no_adapter = Some(Machine {
            memory: Some(64 << 30),
            unified: None,
            source: None,
        });
        assert_eq!(queued_up_to(no_adapter), 0);
    }

    /// On unified memory the way steps down from the machine's to the
    /// first that fits the room at the run's side, down to one session at
    /// a time where the machine's way runs the decoder whole, never under
    /// the UNet kept where it runs it in tiles, never above the machine's;
    /// off it, unknown, or chosen by the environment, it is the
    /// machine's whatever the room. A run at 512 takes less of every
    /// way, so it steps down less.
    #[test]
    fn the_way_fits_the_room_on_unified_memory() {
        const GIB: u64 = 1 << 30;
        let [all, whole, tiled, one] = Way::LADDER;
        assert_eq!(one, Way::FRUGAL);
        for pair in Way::LADDER.windows(2) {
            assert!(pair[0].peak(MAX) > pair[1].peak(MAX), "{pair:?}");
            // At 512 the decoder is one tile, whole or not.
            assert!(pair[0].peak(512) >= pair[1].peak(512), "{pair:?}");
        }
        for way in Way::LADDER {
            assert!(way.peak(512) < way.peak(MAX), "{way:?}");
        }
        for size in SIZES {
            for machine in Way::LADDER {
                let fit = |room| fitted(machine, true, false, room, size);
                assert_eq!(fit(Some(64 * GIB)), machine);
                assert_eq!(fit(Some(machine.peak(size))), machine);
                assert_eq!(fit(None), machine);
                let lowest = if machine == tiled { tiled } else { one };
                assert_eq!(fit(Some(0)).peak(size), lowest.peak(size));
                for room in [0, 7 * GIB, 9 * GIB, 64 * GIB] {
                    assert_eq!(fitted(machine, false, false, Some(room), size), machine);
                    assert_eq!(fitted(machine, true, true, Some(room), size), machine);
                    let way = fit(Some(room));
                    let at = |w| Way::LADDER.iter().position(|&l| l == w).unwrap();
                    assert!(at(way) >= at(machine), "{machine:?} at {room}: {way:?}");
                    // The UNet goes only where keeping it does not fit.
                    assert!(
                        !machine.memory.keeps(Part::Unet)
                            || way.memory.keeps(Part::Unet)
                            || tiled.peak(size) > room,
                        "{machine:?} at {room}: {way:?}"
                    );
                }
            }
        }
        assert_eq!(
            fitted(all, true, false, Some(all.peak(MAX) - 1), MAX),
            whole
        );
        assert_eq!(
            fitted(all, true, false, Some(whole.peak(MAX) - 1), MAX),
            tiled
        );
        assert_eq!(
            fitted(all, true, false, Some(tiled.peak(MAX) - 1), MAX),
            one
        );
        // 8 GiB free: at 1024 the UNet in tiles is past it, at 512 the
        // machine's own way fits.
        assert_eq!(fitted(whole, true, false, Some(8 * GIB), MAX), one);
        assert_eq!(fitted(tiled, true, false, Some(8 * GIB), MAX), tiled);
        assert_eq!(fitted(whole, true, false, Some(8 * GIB), 512), whole);
        let odd = Way {
            memory: Memory::OneAtATime,
            vae: Vae::Whole,
        };
        assert_eq!(fitted(odd, true, false, Some(0), MAX), odd);
    }

    /// The room is fitted on unified memory, a Mac's or an integrated
    /// GPU's elsewhere; a discrete card and an adapter that will not say
    /// keep the machine's way.
    #[test]
    fn the_room_is_fitted_on_unified_memory() {
        assert!(fits_room(Some(true)));
        assert!(!fits_room(Some(false)));
        assert!(!fits_room(None));
        assert_eq!(APPLE, cfg!(target_vendor = "apple"));
    }

    /// The UNet is opened ahead of its removal on unified memory only
    /// while the system could give its weights; on a card, or with no
    /// adapter asked, as before.
    #[test]
    fn the_unet_opens_ahead_on_unified_memory_only_with_room() {
        let need = UNET_ON_CARD + CARD_MARGIN;
        assert!(opens_ahead(Some(true), Some(need)));
        assert!(opens_ahead(Some(true), None));
        assert!(!opens_ahead(Some(true), Some(need - 1)));
        for unified in [Some(false), None] {
            assert!(opens_ahead(unified, Some(0)), "{unified:?}");
        }
    }

    /// What a machine counts as the GPU's for the remove, and the way and
    /// the queue's bound that follow, as `Machine::here` reads each: the
    /// memory as the system reports it (a little under what was sold off
    /// a Mac). A discrete card, a Mac, and a machine no adapter answered
    /// for are what they were before the share; unified memory off
    /// Apple's is sized from half of it, compared with the bounds as it
    /// is, not rounded up to them.
    #[test]
    fn a_machine_s_way_before_and_after_the_share() {
        const G: f64 = (1u64 << 30) as f64;
        let b = |gib: f64| (gib * G) as u64;
        let one = (Memory::OneAtATime, Vae::Tiled);
        let unet = (Memory::UnetResident, Vae::Tiled);
        let whole = (Memory::UnetResident, Vae::Whole);
        let all = (Memory::Resident, Vae::Whole);
        let way = |m: Machine| {
            let p = policy(Some(m), None, None);
            ((p.memory, p.vae), queued_up_to(Some(m)))
        };
        // The whole machine as the remove read it before.
        let before = |gib: f64, unified: Option<bool>| Machine {
            memory: Some(b(gib)),
            unified,
            source: None,
        };
        // (reported GiB, before, after)
        let unified: [(f64, _, _); 7] = [
            (7.6, (one, 0), (one, 0)),
            (15.3, (unet, 512), (one, 0)),
            // A 32 GB machine whose firmware keeps 2 GB or more for its
            // integrated GPU: a share of 14.65 or 14.45 GiB, under 15.
            (29.3, (whole, 1024), (one, 0)),
            (28.9, (whole, 1024), (one, 0)),
            (30.0, (all, 1024), (unet, 512)),
            (30.5, (all, 1024), (unet, 512)),
            (62.5, (all, 1024), (all, 1024)),
        ];
        for (gib, was, now) in unified {
            assert_eq!(way(before(gib, Some(true))), was, "{gib} before");
            let m = Machine::sized(Some(b(gib)), Some(true), false);
            assert_eq!(m.memory, Some(b(gib) / 2), "{gib}");
            assert_eq!(m.share(), m.memory);
            assert_eq!(way(m), now, "{gib} after");
        }
        // A Mac, 8 to 64 GB: the whole, as before; its way is fitted to
        // the room at each fill instead.
        for gib in [8.0, 16.0, 24.0, 32.0, 64.0] {
            let mac = Machine::sized(Some(b(gib)), Some(true), true);
            assert_eq!(mac, before(gib, Some(true)), "{gib}");
            assert_eq!(mac.share(), None);
        }
        // 16 GB of memory beside a discrete card of 8 or 16 GB: the
        // card's own memory, as `Machine::here` reads it, and its way,
        // untouched by the share.
        for card in [7.8, 15.9] {
            let m = Machine {
                memory: Some(b(card)),
                unified: Some(false),
                source: Some("Vulkan's largest device-local heap"),
            };
            assert_eq!(m.share(), None);
            assert_eq!(way(m).0, one, "{card}");
            assert_eq!(way(m).1, if card > 12.0 { 512 } else { 0 }, "{card}");
            assert_eq!(
                Machine::sized(Some(b(card)), Some(false), false),
                before(card, Some(false))
            );
        }
        // No adapter: the whole, as before.
        assert_eq!(
            Machine::sized(Some(b(16.0)), None, false),
            before(16.0, None)
        );
        assert_eq!(Machine::sized(None, Some(true), false).memory, None);
        // The log names the share, as it is.
        let m = Machine::sized(Some(b(30.5)), Some(true), false);
        assert_eq!(
            policy(Some(m), None, None).why,
            format!("15.2 GiB unified ({UNIFIED_SHARE_SAID})")
        );
    }

    /// The environment wins over the share as over the whole machine:
    /// a forced way is the way, and a fill's room leaves it alone.
    #[test]
    fn the_environment_wins_over_the_share() {
        const GIB: u64 = 1 << 30;
        let m = Machine::sized(Some(16 * GIB), Some(true), false);
        assert_eq!(policy(Some(m), None, None).memory, Memory::OneAtATime);
        let p = policy(Some(m), Some("1"), Some("0"));
        assert_eq!((p.memory, p.vae), (Memory::Resident, Vae::Whole));
        assert!(
            p.why
                .ends_with("GREYCARD_REMOVE_RESIDENT=1, GREYCARD_REMOVE_TILED=0")
        );
        let mut forced = Remove::for_test(Some(m), false);
        forced.memory = Memory::Resident;
        forced.vae = Vae::Whole;
        forced.forced = true;
        forced.fit_to(Some(0), MAX);
        assert_eq!((forced.memory, forced.vae), (Memory::Resident, Vae::Whole));
    }

    /// What the last removal left counts against the next only where
    /// the next runs other graphs: all of its peak for another sampler,
    /// all but the UNet's weights for another side; and nothing once the
    /// context is known gone.
    #[test]
    fn what_the_last_removal_left_is_counted_for_other_graphs() {
        let mut r = Remove::for_test(machine(16.0, true), false);
        assert_eq!(r.left_for_other(Steps::Lcm4, MAX), None);
        let tiled = Way::LADDER[2];
        r.set_ran_by_test(Steps::Euler25, MAX, tiled);
        assert_eq!(r.left_for_other(Steps::Euler25, MAX), None);
        assert_eq!(r.left_for_other(Steps::Lcm4, MAX), Some(tiled.peak(MAX)));
        assert_eq!(r.left_for_other(Steps::Lcm4, 512), Some(tiled.peak(MAX)));
        assert_eq!(
            r.left_for_other(Steps::Euler25, 512),
            Some(tiled.peak(MAX) - UNET_ON_CARD)
        );
        r.forget_ran();
        assert_eq!(r.left_for_other(Steps::Lcm4, MAX), None);
    }

    /// Best, then Fast chosen, then the Fast fill, through the opening
    /// ahead: on unified memory the Fast UNet is not opened ahead beside
    /// the Best one held (nor one being opened or lent), so it is never
    /// in memory beside it; the fill's fit lets the Best one go and then
    /// opens the Fast one. On a card the opening ahead lets the Best one
    /// go before it opens, as before. Short of what the system could
    /// give, nothing is opened ahead on unified memory.
    #[test]
    fn the_unet_is_not_opened_ahead_beside_another_on_unified_memory() {
        use std::sync::Arc;
        use std::sync::atomic::{AtomicU64, Ordering};
        #[derive(Default)]
        struct Held {
            now: AtomicU64,
            peak: AtomicU64,
        }
        struct Fake(u64, Arc<Held>);
        impl Drop for Fake {
            fn drop(&mut self) {
                self.1.now.fetch_sub(self.0, Ordering::SeqCst);
            }
        }
        let opener = |held: &Arc<Held>, bytes: u64| {
            let held = held.clone();
            move || {
                let now = held.now.fetch_add(bytes, Ordering::SeqCst) + bytes;
                held.peak.fetch_max(now, Ordering::SeqCst);
                Ok::<_, ()>(Fake(bytes, held))
            }
        };
        let best = std::path::Path::new("unet-1024.onnx");
        let fast = std::path::Path::new("unet-lcm-1024.onnx");
        let plenty = Some(64u64 << 30);
        let (euler, lcm) = (UNET_ON_CARD, UNET_ON_CARD + (UNET_ON_CARD / 12));
        for unified in [Some(true), Some(false)] {
            let held = Arc::new(Held::default());
            let slot: held::Slot<Fake> = held::Slot::new();
            // The Best fill's UNet, opened ahead and kept.
            let first = ahead_in(&slot, best, unified, plenty, opener(&held, euler));
            assert_eq!(first, Ok(Ahead::Opened));
            drop(slot.acquire(best, opener(&held, euler)).unwrap());
            // Fast chosen: opened ahead on a card only.
            let ahead = ahead_in(&slot, fast, unified, plenty, opener(&held, lcm));
            if unified == Some(true) {
                assert_eq!(ahead, Ok(Ahead::Other));
                assert!(slot.holds(best) && !slot.holds(fast));
                // The fill's fit lets the Best one go, then the removal
                // opens its own.
                assert!(slot.let_go_unless(|_| false));
                drop(slot.acquire(fast, opener(&held, lcm)).unwrap());
            } else {
                assert_eq!(ahead, Ok(Ahead::Opened));
            }
            assert!(slot.holds(fast) && !slot.holds(best));
            assert_eq!(held.now.load(Ordering::SeqCst), lcm, "{unified:?}");
            assert_eq!(held.peak.load(Ordering::SeqCst), lcm, "{unified:?}");
            // Held or being opened at the same path: nothing more.
            let again = ahead_in(&slot, fast, unified, plenty, opener(&held, lcm));
            assert_eq!(again, Ok(Ahead::Already));
        }
        // Lent for a removal: not opened ahead beside it on unified
        // memory.
        let held = Arc::new(Held::default());
        let slot: held::Slot<Fake> = held::Slot::new();
        let lease = slot.acquire(best, opener(&held, euler)).unwrap();
        let ahead = ahead_in(&slot, fast, Some(true), plenty, opener(&held, lcm));
        assert_eq!(ahead, Ok(Ahead::Other));
        drop(lease);
        // Short of the weights on unified memory: nothing opened.
        let empty: held::Slot<Fake> = held::Slot::new();
        let short = ahead_in(&empty, fast, Some(true), Some(0), opener(&held, lcm));
        assert_eq!(short, Ok(Ahead::Short));
        assert!(!empty.holds_any());
    }

    /// The held UNet's slot lets the one held go before it opens
    /// another, so a Best fill's UNet then a Fast fill's, of the
    /// registry's sizes, are never both in memory: the peak is the
    /// larger of the two, never their sum.
    #[test]
    fn the_slot_lets_the_held_unet_go_before_the_next_opens() {
        use std::sync::atomic::{AtomicU64, Ordering};
        static NOW: AtomicU64 = AtomicU64::new(0);
        static PEAK: AtomicU64 = AtomicU64::new(0);
        struct Fake(u64);
        impl Drop for Fake {
            fn drop(&mut self) {
                NOW.fetch_sub(self.0, Ordering::SeqCst);
            }
        }
        let open = |bytes: u64| {
            let now = NOW.fetch_add(bytes, Ordering::SeqCst) + bytes;
            PEAK.fetch_max(now, Ordering::SeqCst);
            Ok::<_, ()>(Fake(bytes))
        };
        let size = |model: &crate::registry::Model, name: &str| {
            model.files.iter().find(|f| f.name == name).unwrap().bytes
        };
        let euler = size(&REMOVE, "unet.onnx_data");
        let lcm = euler + size(&REMOVE_FAST, "unet-lora.onnx_data");
        let slot: held::Slot<Fake> = held::Slot::new();
        let best = std::path::Path::new("unet-1024.onnx");
        let fast = std::path::Path::new("unet-lcm-1024.onnx");
        drop(slot.acquire(best, || open(euler)).unwrap());
        assert!(slot.holds(best));
        assert_eq!(NOW.load(Ordering::SeqCst), euler);
        drop(slot.acquire(fast, || open(lcm)).unwrap());
        assert!(slot.holds(fast) && !slot.holds(best));
        assert_eq!(NOW.load(Ordering::SeqCst), lcm);
        assert_eq!(PEAK.load(Ordering::SeqCst), euler.max(lcm));
        assert!(slot.let_go_unless(|_| false));
        assert_eq!(NOW.load(Ordering::SeqCst), 0);
    }

    /// A fill's room sets the way on unified memory, held to the models'
    /// share off Apple's hardware, and nothing on a discrete card, an
    /// unknown machine, or where the environment chose; the room back, the machine's way
    /// returns; the VAE's sessions go where the new way does not keep
    /// them; the queue's bound is the machine's throughout; what is held
    /// after is the peak of the way and side last run.
    #[test]
    fn a_fill_s_room_sets_the_way() {
        const GIB: u64 = 1 << 30;
        let mut mac = Remove::for_test(machine(24.0, true), true);
        assert!(mac.fits());
        assert_eq!(mac.way(), Way::LADDER[1]);
        mac.fit_to(Some(9 * GIB), MAX);
        assert_eq!(mac.way(), Way::LADDER[2]);
        assert_eq!(mac.held(), Way::LADDER[2].peak(MAX));
        assert!(!mac.lets_unet_go());
        mac.fit_to(Some(5 * GIB), MAX);
        assert_eq!(mac.way(), Way::FRUGAL);
        assert!(mac.lets_unet_go());
        assert_eq!(mac.queued_up_to, 1024);
        mac.fit_to(Some(64 * GIB), MAX);
        assert_eq!(mac.way(), Way::LADDER[1]);
        mac.fit_to(Some(5 * GIB), MAX);
        mac.fit_to(None, MAX);
        assert_eq!(mac.way(), Way::LADDER[1]);
        // A run at 512 with 7 GiB free keeps the machine's way.
        mac.fit_to(Some(7 * GIB), 512);
        assert_eq!(mac.way(), Way::LADDER[1]);
        assert_eq!(mac.held(), Way::LADDER[1].peak(512));

        // A 16 GB Mac keeps its UNet however short.
        let mut small = Remove::for_test(machine(16.0, true), true);
        small.fit_to(Some(0), MAX);
        assert_eq!((small.way(), small.queued_up_to), (Way::LADDER[2], 512));
        let mut least = Remove::for_test(machine(8.0, true), true);
        least.fit_to(Some(0), MAX);
        assert_eq!((least.way(), least.queued_up_to), (Way::FRUGAL, 0));

        let mut big = Remove::for_test(machine(32.0, true), true);
        big.resident = Some(Resident {
            size: 1024,
            encoder: None,
            decoder: None,
        });
        big.fit_to(Some(Way::LADDER[0].peak(MAX)), MAX);
        assert!(big.resident.is_some());
        big.fit_to(Some(Way::LADDER[1].peak(MAX)), MAX);
        assert_eq!(big.way(), Way::LADDER[1]);
        assert!(big.resident.is_none());

        let mut forced = Remove::for_test(machine(24.0, true), true);
        forced.forced = true;
        forced.fit_to(Some(0), MAX);
        assert_eq!(forced.way(), Way::LADDER[1]);

        // Unified memory off Apple's hardware: fitted as a Mac's, and
        // never past the models' share, here the 12 GiB its machine was
        // sized to.
        let mut shared = Remove::for_test(machine(12.0, true), false);
        assert!(shared.fits());
        assert_eq!(shared.share(), Some(12 * GIB));
        assert_eq!(shared.way(), Way::FRUGAL);
        shared.fit_to(Some(64 * GIB), MAX);
        assert_eq!(shared.way(), Way::FRUGAL);
        let mut wide = Remove::for_test(machine(31.0, true), false);
        assert_eq!(wide.way(), Way::LADDER[0]);
        wide.fit_to(Some(64 * GIB), MAX);
        assert_eq!(wide.way(), Way::LADDER[0]);
        // A room past the share is fitted to the share.
        let mut capped = Remove::for_test(machine(31.0, true), false);
        capped.share = Some(10 * GIB);
        capped.fit_to(Some(64 * GIB), MAX);
        assert_eq!(capped.way(), Way::LADDER[1]);
        capped.fit_to(None, MAX);
        assert_eq!(capped.way(), Way::LADDER[1]);
        // A Mac's has no share: the room alone.
        let mut mac = Remove::for_test(machine(31.0, true), true);
        assert_eq!(mac.share(), None);
        mac.fit_to(Some(64 * GIB), MAX);
        assert_eq!(mac.way(), Way::LADDER[0]);

        // A discrete card, and an unknown machine: their way, untouched.
        let cases = [
            (machine(16.0, false), true),
            (machine(64.0, false), true),
            (machine(16.0, false), false),
            (None, true),
            (None, false),
        ];
        for (m, apple) in cases {
            let mut card = Remove::for_test(m, apple);
            assert!(!card.fits());
            let before = (card.way(), card.queued_up_to);
            for room in [Some(0), Some(64 * GIB), None] {
                for size in SIZES {
                    card.fit_to(room, size);
                    assert_eq!((card.way(), card.queued_up_to), before, "{m:?}");
                }
            }
        }
    }

    /// The UNet is not opened ahead where a removal at 1024 would let it
    /// go, though the last ran at 512, whose own UNet the room keeps; a
    /// machine whose way keeps none, or keeps it however short, says
    /// nothing of it.
    #[test]
    fn a_small_fill_does_not_open_a_large_unet_ahead_without_room() {
        const GIB: u64 = 1 << 30;
        let [all, whole, tiled, one] = Way::LADDER;
        let room = Some(7 * GIB);
        assert!(
            fitted(whole, true, false, room, 512)
                .memory
                .keeps(Part::Unet)
        );
        assert!(no_room_ahead(whole, room));
        assert!(no_room_ahead(all, room));
        assert!(!no_room_ahead(whole, Some(tiled.peak(MAX))));
        assert!(!no_room_ahead(whole, None));
        assert!(!no_room_ahead(tiled, Some(0)));
        assert!(!no_room_ahead(one, Some(0)));
    }

    /// A UNet being opened ahead at 1024 as a removal at 512 begins with
    /// no room to keep one: waited for and let go before the encoder,
    /// never left open beside the removal's own.
    #[test]
    fn a_unet_opening_at_another_side_goes_before_a_short_removal() {
        use std::sync::{Arc, Mutex, mpsc};
        let image = Rgbf::new(400, 300, vec![0.461; 400 * 300 * 3]);
        let mut hole = vec![0.0; 400 * 300];
        hole[150 * 400 + 200] = 1.0;
        let slot_held = Arc::new(Mutex::new(Vec::new()));
        let seen = slot_held.clone();
        let mut remove =
            Remove::for_test(machine(24.0, true), true).loading_by_test(Arc::new(move |_| {
                seen.lock().unwrap().push(unet_slot().holds_any());
                Box::new(())
            }));
        let slot = unet_slot();
        let ahead = unet_path(&remove.store, Steps::Euler25, PREPARED);
        let (opening, begun) = mpsc::channel();
        let opener = std::thread::spawn(move || {
            slot.prepare(&ahead, || {
                opening.send(()).unwrap();
                std::thread::sleep(std::time::Duration::from_millis(300));
                Ok::<Loaded, ()>(Box::new(Flat {
                    part: Part::Unet,
                    varying: None,
                    _held: Box::new(()),
                }))
            })
        });
        begun.recv().unwrap();
        remove.fit_to(Some(0), 512);
        assert!(remove.lets_unet_go());
        remove.remove_window(&image, &hole, 1).expect("made");
        assert_eq!(opener.join().unwrap(), Ok(true));
        assert_eq!(*slot_held.lock().unwrap(), [false; 3]);
        assert!(!slot.holds_any());
    }

    /// A removal's progress counts the UNet calls its sampler makes.
    #[test]
    fn the_calls_counted_are_the_samplers_own() {
        for steps in [Steps::Euler25, Steps::Lcm4] {
            let latents = vec![0.5f32; 16];
            let noise = vec![0.1f32; 16 * steps.noises()];
            let mut made = 0;
            sample(steps, &latents, &noise, |x, _| {
                made += 1;
                Ok(vec![0.0; x.len()])
            })
            .unwrap();
            assert_eq!(steps.calls(), made, "{steps:?}");
        }
        assert_eq!(Steps::Euler25.calls(), 24);
        assert_eq!(Steps::Lcm4.calls(), 3);
    }

    /// A removal nobody asks for any more ends between its UNet calls,
    /// in [`Error::Stopped`], its decoder never loaded; one after it,
    /// told of no stop, runs through.
    #[test]
    fn a_removal_told_to_stop_ends_at_the_next_unet_call() {
        use std::sync::{Arc, Mutex};
        let image = Rgbf::new(600, 520, vec![0.461; 600 * 520 * 3]);
        let mut hole = vec![0.0; 600 * 520];
        hole[260 * 600 + 300] = 1.0;
        let loads = Arc::new(Mutex::new(Vec::new()));
        let seen = loads.clone();
        let mut remove =
            Remove::for_test(None, true).loading_by_test(Arc::new(move |load: Load| {
                seen.lock().unwrap().push(load.part);
                Box::new(())
            }));
        let calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let made = calls.clone();
        remove.stop_when(Some(Box::new(move || {
            made.load(std::sync::atomic::Ordering::SeqCst) >= 3
        })));
        let out = remove.remove_window_told(&image, &hole, 1, &mut |n, _| {
            calls.store(n, std::sync::atomic::Ordering::SeqCst)
        });
        assert!(matches!(out, Err(Error::Stopped)), "{:?}", out.map(|_| ()));
        assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 3);
        assert_eq!(*loads.lock().unwrap(), [Part::Encoder, Part::Unet]);
        remove.stop_when(None);
        remove.remove_window(&image, &hole, 1).expect("made");
    }

    /// Whatever a removal's answer is made from makes it another one to go
    /// on with: a value of the window or the hole by its last bit, the
    /// window's shape, the seed, the sampler, the side, the store, the
    /// pipeline, and the provider.
    #[test]
    fn a_removal_is_known_by_all_its_answer_is_made_from() {
        let image = Rgbf::new(6, 4, vec![0.25; 72]);
        let hole = vec![0.5; 24];
        let noise = normals(64, 1);
        let store = Store::at("models");
        let unet = unet_path(&store, Steps::Euler25, 512);
        let gpu = Provider::WebGpu;
        let ours = Pipeline::Ours;
        let mut prints = vec![print_of(&image, &hole, &noise, ours, &unet, gpu)];
        assert_eq!(prints[0], print_of(&image, &hole, &noise, ours, &unet, gpu));
        let up = |v: f32| f32::from_bits(v.to_bits() + 1);
        for at in [0, 71] {
            let mut moved = image.clone();
            moved.data[at] = up(moved.data[at]);
            prints.push(print_of(&moved, &hole, &noise, ours, &unet, gpu));
        }
        let mut moved = hole.clone();
        moved[23] = up(moved[23]);
        prints.push(print_of(&image, &moved, &noise, ours, &unet, gpu));
        let turned = Rgbf::new(4, 6, image.data.clone());
        prints.push(print_of(&turned, &hole, &noise, ours, &unet, gpu));
        prints.push(print_of(&image, &hole, &normals(64, 2), ours, &unet, gpu));
        for other in [
            unet_path(&store, Steps::Lcm4, 512),
            unet_path(&store, Steps::Euler25, 1024),
            unet_path(&Store::at("others"), Steps::Euler25, 512),
        ] {
            prints.push(print_of(&image, &hole, &noise, ours, &other, gpu));
        }
        let reference = Pipeline::Reference;
        prints.push(print_of(&image, &hole, &noise, reference, &unet, gpu));
        prints.push(print_of(&image, &hole, &noise, ours, &unet, Provider::Cpu));
        let all: std::collections::HashSet<_> = prints.iter().collect();
        assert_eq!(all.len(), prints.len());
    }

    /// A removal put aside after any of its UNet calls, and again after
    /// each one from there, ends as one never put aside to the bit, by
    /// either sampler and with the window taken down; the encoder is not
    /// run again, nor the UNet opened for one with its decode alone left.
    /// Another picture's, seed's, or sampler's passes it by, and it is
    /// still there after.
    #[test]
    fn a_removal_put_aside_goes_on_to_the_same_bits() {
        use std::sync::{Arc, Mutex, atomic::AtomicUsize, atomic::Ordering::SeqCst};
        // Put aside after so many calls: the ends and the middle, and one
        // with the window taken down.
        let cases: [(Steps, (usize, usize), &[usize]); 3] = [
            (Steps::Euler25, (300, 260), &[0, 1, 12, 24]),
            (Steps::Lcm4, (300, 260), &[0, 1, 2, 3]),
            (Steps::Lcm4, (1100, 700), &[1]),
        ];
        for (steps, (w, h), ats) in cases {
            let wave = |i: usize| ((i % w) as f32 * 0.05).sin() * ((i / w) as f32 * 0.07).cos();
            let data = (0..w * h).flat_map(|i| [0.46 + 0.2 * wave(i); 3]).collect();
            let image = Rgbf::new(w, h, data);
            let mut hole = vec![0.0; w * h];
            for y in h / 2 - 20..h / 2 + 20 {
                hole[y * w + w / 2 - 20..y * w + w / 2 + 20].fill(1.0);
            }
            let loads = Arc::new(Mutex::new(Vec::new()));
            let calls = Arc::new(AtomicUsize::new(0));
            let (seen, made) = (loads.clone(), calls.clone());
            let mut remove = Remove::for_test(None, true)
                .loading_by_test(Arc::new(move |load: Load| {
                    seen.lock().unwrap().push(load.part);
                    Box::new(())
                }))
                .varying_by_test(Arc::new(move || {
                    made.fetch_add(1, SeqCst);
                }));
            remove.steps = steps;
            let bits = |out: Rgbf| out.data.iter().map(|v| v.to_bits()).collect::<Vec<_>>();
            let whole = bits(remove.remove_window(&image, &hole, 1).expect("made"));
            assert!(whole != bits(remove.remove_window(&image, &hole, 2).expect("made")));
            let of = steps.calls();

            for &at in ats {
                calls.store(0, SeqCst);
                loads.lock().unwrap().clear();
                remove.pause_when(Some(Box::new(move |made| made >= at)));
                let mut told = Vec::new();
                let mut tell = |n: usize, _: usize| told.push(n);
                let out = remove.remove_window_told(&image, &hole, 1, &mut tell);
                assert!(matches!(out, Err(Error::Stopped)), "{steps:?} {at}");
                assert_eq!(calls.load(SeqCst), at);
                assert!(!loads.lock().unwrap().contains(&Part::Decoder));
                let aside = remove.take_partway().expect("put aside");
                assert_eq!(aside.calls(), (at, of));
                remove.pause_when(None);

                // Others pass it by.
                remove.set_partway(Some(aside));
                assert!(bits(remove.remove_window(&image, &hole, 2).expect("made")) != whole);
                let mut moved = image.clone();
                moved.data[0] += 1.0 / 255.0;
                remove.remove_window(&moved, &hole, 1).expect("made");
                assert_eq!(remove.partway.as_ref().map(Partway::calls), Some((at, of)));

                calls.store(0, SeqCst);
                loads.lock().unwrap().clear();
                let mut tell = |n: usize, _: usize| told.push(n);
                let out = remove.remove_window_told(&image, &hole, 1, &mut tell);
                assert!(bits(out.expect("made")) == whole, "{steps:?} after {at}");
                assert_eq!(calls.load(SeqCst), of - at);
                assert_eq!(told, (0..=at).chain(at..=of).collect::<Vec<_>>());
                assert_eq!(loads.lock().unwrap().contains(&Part::Unet), at < of);
                assert!(!loads.lock().unwrap().contains(&Part::Encoder));
                assert!(remove.partway.is_none(), "gone on with");
            }

            // Put aside after every call.
            calls.store(0, SeqCst);
            remove.pause_when(Some(Box::new(|made| made > 0)));
            let mut runs = 0;
            let out = loop {
                runs += 1;
                match remove.remove_window(&image, &hole, 1) {
                    Err(Error::Stopped) => assert!(runs <= of),
                    out => break out.expect("made"),
                }
            };
            assert_eq!((runs, calls.load(SeqCst)), (of + 1, of));
            assert!(bits(out) == whole, "{steps:?} after every call");

            // One nobody wants any more leaves nothing to go on with.
            remove.stop_when(Some(Box::new(|| true)));
            let out = remove.remove_window(&image, &hole, 1);
            assert!(matches!(out, Err(Error::Stopped)));
            assert!(remove.partway.is_none());
        }
    }

    /// Every graph is asked for right before it is loaded, by its part
    /// and side, and one refused is not loaded: the VAE's sessions kept
    /// open are let go and it is asked once more, then the removal ends.
    #[test]
    fn a_graph_refused_is_not_loaded() {
        use std::sync::{Arc, Mutex};
        let image = Rgbf::new(600, 520, vec![0.461; 600 * 520 * 3]);
        let mut hole = vec![0.0; 600 * 520];
        hole[260 * 600 + 300] = 1.0;
        let seen = Arc::new(Mutex::new(Vec::new()));
        let run = |machine, refuse: Option<Part>| {
            seen.lock().unwrap().clear();
            let (loads, asks) = (seen.clone(), seen.clone());
            let mut remove =
                Remove::for_test(machine, true).loading_by_test(Arc::new(move |load: Load| {
                    loads.lock().unwrap().push(("load", load));
                    Box::new(())
                }));
            let out =
                remove.remove_window_asking(&image, &hole, 1, MAX, &mut |_, _| {}, &mut |l| {
                    asks.lock().unwrap().push(("ask", l));
                    if Some(l.part) == refuse {
                        Err("short".into())
                    } else {
                        Ok(())
                    }
                });
            (out, remove.holds_vae(), seen.lock().unwrap().clone())
        };
        let of = |part, graph| Load {
            part,
            size: MAX,
            graph,
        };
        let (encoder, unet, decoder) = (
            of(Part::Encoder, MAX),
            of(Part::Unet, MAX),
            of(Part::Decoder, TILE),
        );
        let (out, _, all) = run(machine(8.0, false), None);
        out.expect("made");
        assert_eq!(
            all,
            [encoder, unet, decoder]
                .into_iter()
                .flat_map(|l| [("ask", l), ("load", l)])
                .collect::<Vec<_>>()
        );
        let (out, _, all) = run(machine(8.0, false), Some(Part::Unet));
        assert!(matches!(out, Err(Error::Short(why)) if why == "short"));
        assert_eq!(all, [("ask", encoder), ("load", encoder), ("ask", unet)]);
        // All three kept open: the encoder goes before the second ask.
        let (out, held, all) = run(machine(64.0, true), Some(Part::Unet));
        assert!(matches!(out, Err(Error::Short(_))));
        assert_eq!(
            all,
            [
                ("ask", encoder),
                ("load", encoder),
                ("ask", unet),
                ("ask", unet)
            ]
        );
        assert!(!held);
    }

    #[test]
    fn every_graph_is_a_registered_file() {
        for size in SIZES {
            for part in [Part::Encoder, Part::Unet, Part::Decoder] {
                assert!(Remove::graph(part, size).name.ends_with(".onnx"));
            }
        }
        for name in [
            "prompt_embeds.f16",
            "text_embeds.f16",
            "time_ids.f16",
            "unet.onnx_data",
        ] {
            file(name);
        }
        assert_eq!(file("prompt_embeds.f16").bytes, 2 * PROMPT as u64);
        assert_eq!(file("text_embeds.f16").bytes, 2 * POOLED as u64);
        assert_eq!(file("time_ids.f16").bytes, 12);
    }
}
