//! The edit's files from elsewhere, read and written: Lightroom presets
//! and catalog settings, RawTherapee profiles, the XMP beside a frame,
//! and preset files brought into a store, and GPX tracks to geotag
//! frames by; and the user's camera profile
//! and look directories, listed, read, and handed to a develop as
//! [`Stores`]. The edit itself, its sidecar, and its migrations are
//! `greycard-edit`'s; this crate reads files into them.

pub mod disk;
pub mod geotag;
pub mod gpx;
pub mod kept;
pub mod key;
pub mod lightroom;
pub mod looks;
pub mod on_disk;
pub mod ours;
pub mod pp3;
pub mod preset;
pub mod profiles;
mod stores;
// XMP interop for the meta section (§72): read and write the
// standard fields in an `.xmp` beside the frame.
pub mod xmp;

// Any encoding's bytes as text, for the XMP.
mod encoding;

pub use stores::Stores;
