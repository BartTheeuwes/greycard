//! Learned models for greycard: the runtime, the model store, and the
//! masks. Nothing in `greycard-core` depends on this crate; the editor
//! wires it in.
//!
//! The runtime is ONNX Runtime through `ort`, on the first execution
//! provider that runs a given model (see [`runtime`]). Models are data,
//! fetched on first use into the [`store`] after their license has
//! been shown, and are never redistributed by greycard (see
//! [`registry`]). The design and its reasons are in the notes, §34.
//! The one exception is the learned highlight fill's small network,
//! greycard's own, whose weights are built in ([`highlight`], §719).

pub mod borrow;
pub mod cache;
pub mod denoise;
pub mod depth;
pub mod fill;
mod graph;
pub mod hair;
pub mod highlight;
pub mod image;
pub mod landscape;
pub mod matte;
pub mod moving;
pub mod npu;
pub mod object;
pub mod peaks;
pub mod ram;
pub mod refine;
pub mod registry;
pub mod remove;
pub mod runtime;
pub mod sam;
pub mod sam3;
pub mod sky;
pub mod store;
pub mod subject;
mod unpack;
pub mod whole;

pub use cache::Cache as DenoiseCache;
pub use denoise::Denoiser;
pub use depth::Depth;
pub use fill::Fill;
pub use image::{Mask, Rgb8, Rgbf};
pub use refine::refine;
pub use registry::{
    DENOISE_BALANCED, DENOISE_BEST, DENOISE_FAST, DENOISE_XTRANS_BALANCED, DENOISE_XTRANS_BEST,
    DENOISE_XTRANS_FAST, DENOISERS, DEPTH, FILL, Kind, MODELS, Model, REMOVE, REMOVE_FAST, RETIRED,
    Retired, Runtime, SAM, SAM3, SKY, SUBJECT, SUBJECT_WEBGPU, UNLISTED, XTRANS_DENOISERS,
    cpu_runtime, denoiser, denoiser_for, for_mosaic, model, openvino_npu, takes_xtrans, tier_of,
};
pub use remove::Remove;
pub use runtime::Provider;
pub use sam::{Prompt, Sam};
pub use sam3::{Encodings, Person, Piece, Presets, Route, Sam3, Signature};
pub use sky::Sky;
pub use store::{Progress, Store};
pub use subject::Subject;
