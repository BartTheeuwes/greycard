//! Where a model's weights go on a card the CPU sees only a part of.
//!
//! On an AMD card under Linux, ONNX Runtime puts them in the memory that
//! is on the card and visible to the CPU. Without Resizable BAR that is
//! 256 MiB, and the rest is system RAM, read over PCIe on every run
//! (`crates/ort-dylib/src/withhold.rs` has how). Put on the card, they
//! run some eight times quicker, where the card has the room; where it
//! has not, what a run works in is what spills, and it is three times
//! slower than it was. So they are put there only where the kernel's
//! count says the model fits with its margin, and in every other case,
//! not known among them, all is left as ONNX Runtime has it.
//!
//! This reading decides that and nothing else: the checks before a run
//! never see it ([`super::webgpu_free_memory`]).

use std::ffi::{CString, c_void};
use std::fmt;
use std::os::unix::ffi::OsStrExt as _;
use std::path::Path;
use std::sync::OnceLock;

use super::vram::Reading;
use crate::peaks;
use crate::remove::CARD_MARGIN;

/// Where a model's weights go, and why.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Weights {
    /// On the card: `free` of it covers the `asks` of the model.
    OnCard { free: u64, asks: u64 },
    /// As ONNX Runtime has it.
    AsItWould(Why),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Why {
    /// No adapter, or one on the system's own memory.
    NoCard,
    /// No count of the card's memory from the kernel: another driver's
    /// (NVIDIA's, whose weights go on the card anyway), an old kernel,
    /// or a container without the files.
    NotKnown,
    /// The CPU sees the whole card.
    Visible,
    Short {
        free: u64,
        asks: u64,
    },
}

/// `card` is what the kernel counts of a card of its own, none where the
/// adapter is not one; `asks` the model's peak with its margin.
pub(super) fn decide(card: Option<Option<Reading>>, asks: u64) -> Weights {
    let why = match card {
        None => Why::NoCard,
        Some(None) => Why::NotKnown,
        Some(Some(reading)) => match reading.visible {
            None => Why::NotKnown,
            Some((seen, _)) if seen >= reading.total => Why::Visible,
            Some(_) => {
                let free = reading.total.saturating_sub(reading.used);
                if free >= asks {
                    return Weights::OnCard { free, asks };
                }
                Why::Short { free, asks }
            }
        },
    };
    Weights::AsItWould(why)
}

/// What the model in the file `model` asks of the card, its margin in
/// it. None for the denoisers, whose weights fit the part the CPU sees,
/// and for a graph with no figure of its own.
pub(super) fn asks(model: &Path) -> Option<u64> {
    let name = model.file_name()?.to_str()?;
    let peak = match name {
        "unet-1024.onnx" | "unet-512.onnx" | "unet-lcm-1024.onnx" | "unet-lcm-512.onnx" => {
            peaks::REMOVE
        }
        "model_fp16.onnx" | "model_fp16_webgpu.onnx" => peaks::SUBJECT,
        "sam3_image_encoder_fp16.onnx" | "sam3_decoder.onnx" => peaks::PEOPLE,
        "vision_encoder.onnx" | "prompt_encoder_mask_decoder.onnx" => peaks::SAM,
        "da3-metric-large.onnx" | "da3-metric-large-fp16.onnx" => peaks::DEPTH,
        "big-lama-dynamic-fp32.onnx" | "lama_fp32.onnx" => peaks::LAMA,
        "eomt-s-coco-640.onnx" => peaks::SKY,
        _ => return None,
    };
    Some(peak + CARD_MARGIN)
}

impl fmt::Display for Weights {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let gib = |b: u64| b as f64 / (1u64 << 30) as f64;
        match *self {
            Weights::OnCard { free, asks } => write!(
                f,
                "its weights go on the card, {:.2} GiB free of the {:.2} asked",
                gib(free),
                gib(asks)
            ),
            Weights::AsItWould(why) => {
                f.write_str("its weights go where ONNX Runtime puts them: ")?;
                match why {
                    Why::NoCard => f.write_str("not a card of its own"),
                    Why::NotKnown => f.write_str("the kernel does not say what the card has free"),
                    Why::Visible => f.write_str("the CPU sees the whole card"),
                    Why::Short { free, asks } => write!(
                        f,
                        "{:.2} GiB free, short of the {:.2} asked",
                        gib(free),
                        gib(asks)
                    ),
                }
            }
        }
    }
}

/// The library's `greycard_weights_on_card`, whose answer is whether a
/// session was told since the last call.
type Tell = extern "C" fn(bool) -> bool;

static TELL: OnceLock<Option<Tell>> = OnceLock::new();

/// Finds the export in the library at `path`, already loaded. A library
/// that is not ours (one named by hand, Microsoft's for the CPU) has
/// none, and nothing is ever told.
pub(super) fn find(path: &Path) {
    TELL.get_or_init(|| {
        let name = CString::new(path.as_os_str().as_bytes()).ok()?;
        // SAFETY: the library is `ort`'s, which never closes it; this
        // only finds it again, and gives back the one hold it took. The
        // export is ours, with this signature.
        unsafe {
            let library = libc::dlopen(name.as_ptr(), libc::RTLD_LAZY | libc::RTLD_NOLOAD);
            if library.is_null() {
                return None;
            }
            let export = libc::dlsym(library, c"greycard_weights_on_card".as_ptr());
            libc::dlclose(library);
            (!export.is_null()).then(|| std::mem::transmute::<*mut c_void, Tell>(export))
        }
    });
}

/// `build`'s session with its weights where `weights` says, and whether
/// ONNX Runtime was told to put them on the card. The word it is told by
/// is the process's, so the caller holds the device's turn
/// ([`super::gate`]), as every session on WebGPU is made in one: no
/// other session is made between the word and its taking back, which is
/// done however `build` ends.
pub(super) fn with<T>(weights: Weights, build: impl FnOnce() -> T) -> (T, bool) {
    struct Back(Tell);
    impl Drop for Back {
        fn drop(&mut self) {
            (self.0)(false);
        }
    }
    let tell = TELL.get().copied().flatten();
    let tell = tell.filter(|_| matches!(weights, Weights::OnCard { .. }));
    let (built, told) = match tell {
        None => (build(), false),
        Some(tell) => {
            tell(true);
            let _back = Back(tell);
            let built = build();
            (built, tell(false))
        }
    };
    #[cfg(test)]
    TOLD_BY_TEST.set(Some(told));
    (built, told)
}

#[cfg(test)]
thread_local! {
    /// Whether ONNX Runtime was told in this thread's last build.
    static TOLD_BY_TEST: std::cell::Cell<Option<bool>> = const { std::cell::Cell::new(None) };
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runtime::vram::Card;
    use crate::runtime::{
        AdapterKind, CARD_BY_TEST, ExternalWeights, Provider, absent_in_test, build_session, dylib,
        gate, init, probed, webgpu_budget_last, webgpu_free_memory,
    };
    use greycard_core::testing::Scratch;
    use ort::session::builder::GraphOptimizationLevel;
    use std::path::PathBuf;

    const GIB: u64 = 1 << 30;
    const BAR: u64 = GIB / 4;

    fn card(total: u64, used: u64, visible: Option<u64>) -> Option<Option<Reading>> {
        Some(Some(Reading {
            total,
            used,
            own: None,
            system: None,
            visible: visible.map(|v| (v, 0)),
        }))
    }

    #[test]
    fn they_go_on_the_card_only_where_they_are_known_to_fit() {
        let need = 66 * (GIB / 10) + GIB / 2;
        assert_eq!(asks(Path::new("/a/store/unet-1024.onnx")), Some(need));
        // The denoisers' weights fit what the CPU sees.
        assert_eq!(asks(Path::new("/a/store/denoise-v20.onnx")), None);
        let on = Weights::OnCard {
            free: need,
            asks: need,
        };
        let short = |free| Weights::AsItWould(Why::Short { free, asks: need });
        let as_is = Weights::AsItWould;
        for (what, card, expected) in [
            (
                "fits, to the byte",
                card(12 * GIB, 12 * GIB - need, Some(BAR)),
                on,
            ),
            (
                "a byte short",
                card(12 * GIB, 12 * GIB - need + 1, Some(BAR)),
                short(need - 1),
            ),
            (
                "8 GB with a desktop",
                card(8 * GIB, 26 * GIB / 10, Some(BAR)),
                short(8 * GIB - 26 * GIB / 10),
            ),
            (
                "a 6 GB card, empty",
                card(6 * GIB, 0, Some(BAR)),
                short(6 * GIB),
            ),
            (
                "Resizable BAR on",
                card(12 * GIB, 0, Some(12 * GIB)),
                as_is(Why::Visible),
            ),
            (
                "what the CPU sees not known",
                card(12 * GIB, 0, None),
                as_is(Why::NotKnown),
            ),
            (
                "no count: NVIDIA, an old kernel, a container",
                Some(None),
                as_is(Why::NotKnown),
            ),
            (
                "integrated, software, or no adapter",
                None,
                as_is(Why::NoCard),
            ),
        ] {
            assert_eq!(decide(card, need), expected, "{what}");
        }
        assert_eq!(
            on.to_string(),
            "its weights go on the card, 7.10 GiB free of the 7.10 asked"
        );
        assert_eq!(
            short(5 * GIB).to_string(),
            "its weights go where ONNX Runtime puts them: 5.00 GiB free, short of the 7.10 asked"
        );
    }

    /// Every file a figure is for is one the registry has.
    #[test]
    fn the_figures_are_for_the_registrys_files() {
        use crate::registry::*;
        for (model, peak) in [
            (&REMOVE, peaks::REMOVE),
            (&REMOVE_FAST, peaks::REMOVE),
            (&SUBJECT, peaks::SUBJECT),
            (&SUBJECT_WEBGPU, peaks::SUBJECT),
            (&SAM3, peaks::PEOPLE),
            (&SAM, peaks::SAM),
            (&DEPTH, peaks::DEPTH),
            (&FILL, peaks::LAMA),
            (&SKY, peaks::SKY),
        ] {
            let graphs: Vec<&str> = model
                .files
                .iter()
                .map(|f| f.name)
                .filter(|n| n.ends_with(".onnx") && !n.starts_with("vae-"))
                .collect();
            assert!(!graphs.is_empty(), "{}", model.name);
            for name in graphs {
                assert_eq!(asks(Path::new(name)), Some(peak + CARD_MARGIN), "{name}");
            }
        }
    }

    /// Whether the library is ours and can be told, for a test: skipped
    /// where there is none, failed where it is an older one.
    fn ours() -> bool {
        if let Err(why) = init() {
            absent_in_test(why);
            return false;
        }
        if !matches!(probed(), Ok(found) if found.from == dylib::Source::Shipped) {
            eprintln!("skipped: not the library greycard ships");
            return false;
        }
        assert!(
            TELL.get().copied().flatten().is_some(),
            "the library was made before this source: run scripts/ort-dylib.sh"
        );
        true
    }

    /// `made`, or none where WebGPU opens nothing here and need not.
    fn opened<T>(made: ort::Result<T>) -> Option<T> {
        match made {
            Ok(made) => Some(made),
            Err(e) => {
                let must = std::env::var_os("GREYCARD_REQUIRE_GPU").is_some_and(|v| v == "1");
                assert!(!must, "WebGPU does not open the fixture: {e}");
                eprintln!("skipped: WebGPU does not open the fixture here: {e}");
                None
            }
        }
    }

    fn fixture() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/external/named/add.onnx")
    }

    /// ONNX Runtime asks where to put a session's weights as the session
    /// is made, and hears our answer; the next one, untold, does not.
    /// On whatever adapter WebGPU has, lavapipe included.
    #[test]
    fn weights_go_on_the_card_when_told() {
        if !ours() {
            return;
        }
        let on = Weights::OnCard { free: 1, asks: 1 };
        let not = Weights::AsItWould(Why::NotKnown);
        let made = |weights| {
            let _turn = gate::turn(Provider::WebGpu);
            let (session, told) = with(weights, || {
                build_session(
                    &fixture(),
                    None,
                    GraphOptimizationLevel::Level1,
                    Provider::WebGpu,
                    &[],
                    &ExternalWeights::default(),
                    None,
                )
            });
            session.map(|_| told)
        };
        let Some(told) = opened(made(on)) else {
            return;
        };
        assert!(told, "ONNX Runtime no longer asks what we answer");
        assert!(!made(not).unwrap());
        // Taken back when a build ends in a panic too: a session made
        // after it, by a caller that says nothing, asks and is not told.
        let _turn = gate::turn(Provider::WebGpu);
        let ended = std::panic::catch_unwind(|| with(on, || panic!("a build")));
        assert!(ended.is_err());
        made(not).unwrap();
        assert!(!TELL.get().unwrap().unwrap()(false));
    }

    /// From the kernel's files to what ONNX Runtime hears, by the way
    /// every model is opened: a card with the room and 256 MiB visible
    /// has the weights, and one short of it, seen whole, integrated, or
    /// not counted keeps today's way. The checks' own figure is what it
    /// was with none of it.
    #[test]
    fn a_model_opened_reads_the_kernel_and_tells_onnx_runtime() {
        if !ours() {
            return;
        }
        let dir = Scratch::new("weights-chain");
        let model = dir.join("eomt-s-coco-640.onnx");
        std::fs::copy(fixture(), &model).unwrap();
        for file in std::fs::read_dir(fixture().parent().unwrap())
            .unwrap()
            .flatten()
        {
            if file.path() != fixture() {
                std::fs::copy(file.path(), dir.join(file.file_name())).unwrap();
            }
        }
        let before = (
            webgpu_free_memory().is_some(),
            webgpu_budget_last().is_some(),
        );
        let told = |kind, files: Option<(u64, u64, u64)>| {
            if let Some((total, used, visible)) = files {
                for (name, bytes) in [
                    ("mem_info_vram_total", total),
                    ("mem_info_vram_used", used),
                    ("mem_info_vis_vram_total", visible),
                    ("mem_info_vis_vram_used", 0),
                ] {
                    std::fs::write(dir.join(name), format!("{bytes}\n")).unwrap();
                }
            }
            let card = files.map(|_| Card::at(&dir));
            CARD_BY_TEST.with(|c| *c.borrow_mut() = Some((kind, card)));
            TOLD_BY_TEST.set(None);
            let made = crate::runtime::try_open(
                &model,
                None,
                GraphOptimizationLevel::Level1,
                Provider::WebGpu,
                &[],
                true,
                false,
                &mut |_| Ok(()),
            );
            CARD_BY_TEST.with(|c| *c.borrow_mut() = None);
            made.map(|_| TOLD_BY_TEST.get().expect("the build asked"))
        };
        let card = Some(AdapterKind::Card);
        let Some(fits) = opened(told(card, Some((12 * GIB, GIB, BAR)))) else {
            return;
        };
        assert!(fits, "room, and not told");
        for (what, kind, files) in [
            ("short", card, Some((12 * GIB, 11 * GIB, BAR))),
            ("seen whole", card, Some((12 * GIB, GIB, 12 * GIB))),
            ("not counted", card, None),
            (
                "integrated",
                Some(AdapterKind::Integrated),
                Some((12 * GIB, GIB, BAR)),
            ),
            ("software", None, Some((12 * GIB, GIB, BAR))),
        ] {
            assert!(!told(kind, files).unwrap(), "{what}");
        }
        let after = (
            webgpu_free_memory().is_some(),
            webgpu_budget_last().is_some(),
        );
        assert_eq!(before, after);
    }
}
