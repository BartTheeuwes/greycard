//! Film simulation: a port of spektrafilm's model of color film, its
//! print, and its scan (https://github.com/andreavolpato/spektrafilm,
//! copyright 2026 Andrea Volpato, GPL-3.0-or-later).
//!
//! The data side: the pack of film and paper profiles read and checked
//! ([`pack`]), where a pack is kept and what it must hold ([`store`]),
//! and the spectra the model works in ([`spectra`], on the CIE's
//! tables in [`cie`]). The profiles are CC BY-SA 4.0 and fetched,
//! never shipped: nothing of them is in this repository.
//!
//! The model per pixel ([`pixel`]), without its spatial and random
//! parts: exposing ([`upsample`]), developing ([`curves`]), printing
//! and scanning, exact or from baked tables ([`lut3`]), and the color
//! science at both ends ([`color`], [`gamut`]); the parts of it that
//! cost the build, cached by what each reads ([`parts`]).
//!
//! The spatial and random passes between those stages, in upstream's
//! order, over a whole frame or a rectangle of it ([`frame`]): the
//! scatter and halation, the couplers' diffusion, the grain
//! ([`grain`]), the viewing glare, and the scanner's unsharp mask, on
//! fixed separable blurs ([`spatial`]).
//!
//! How bright the film is exposed and printed ([`exposure`]): upstream's
//! auto exposure, and the print exposure that lands a scene grey where
//! greycard's own develop puts it.
//!
//! A tone-mapping choice, so not in `greycard-core`, which never
//! depends on this crate.
//!
//! # What checks the port
//!
//! Upstream's shipped regression baselines (`tests/baselines.rs`) are
//! five arrays: Portra 400 on Endura and Pro 400H on Crystal Archive,
//! a 16-step grey ramp and a mid-saturation green patch, at the film's
//! log exposure, its density, and the encoded output. They were made
//! with upstream's earlier output compression, so they match only
//! with [`gamut::OutputCompress::baselines`] (OkLCh, the two-sided
//! lightness knee), ProPhoto in, sRGB out, encoded, the print exposure
//! compensated ([`Params::upstream`]), on the exact path. There we meet
//! them to 3.1e-7 in log exposure and density and 1.9e-7 in the linear
//! output.
//!
//! Reference renders made once by upstream's own pipeline (0.3.4,
//! `tests/refs.rs`) check the rest of the per-pixel model, at every
//! tap: Portra 400 on Endura and Gold 200 on Crystal Archive, ProPhoto
//! in and sRGB out; Velvia 100, a slide, scanned; and Portra 400 on
//! Endura in linear Rec.2020 both ends; each with the CAM16-UCS
//! compression (upstream's default, and ours,
//! [`gamut::OutputCompress::default`]) and with OkLCh, linear and
//! encoded, over a 17³ cube across the input gamut (its saturated
//! corners included) and a grey ramp from 8 stops under mid grey to 4
//! over. On the exact path we meet them to 3.3e-6 in log exposure and
//! density, 1.2e-6 in the output, ΔE 1e-4. Against them, at 33³, the
//! tables ([`Path::Table`]) measure ΔE 0.017 at most and the fold
//! ([`Path::Folded`]) 0.19, and for OkLCh, whose compression creases
//! the sharpest, 1.6 on one cube color of the scanned slide.
//!
//! Against our exact path, over the tests' colors, the tables measure
//! ΔE 0.015 at most, asserted under 0.05; the fold against the tables
//! 0.19, asserted under 0.25, and for OkLCh into sRGB 0.55, asserted
//! under 0.8. Between those colors, on one crease, the fold reaches
//! 1.7 at 33³ and 0.27 at 65³.
//!
//! Still unchecked against upstream: other stocks (the renders hold
//! three films and two papers), the filter shifts, an exposure
//! compensation, the print exposure, the density curve gamma, the
//! couplers' amount, the window off, ProPhoto as an output, and
//! upstream's own LUT path (its renders ran exact); and the spatial
//! and random passes, checked so far against closed forms only.

use std::path::PathBuf;

pub mod baked;
mod bw_print;
pub mod cie;
pub mod color;
pub mod curves;
pub mod exposure;
pub mod frame;
pub mod gamut;
pub mod grain;
pub mod lens_filter;
mod light_sources;
pub mod lut3;
mod npy;
pub mod pack;
pub mod parts;
pub mod pixel;
pub mod spatial;
pub mod spectra;
pub mod store;
#[cfg(any(test, feature = "testing"))]
pub mod testing;
pub mod upsample;

pub use frame::{Film, Image, SpatialParams};
pub use lens_filter::LensFilter;
pub use pack::{NeutralFilters, Pack, Profile, SpectraTable};
pub use parts::ModelCache;
pub use pixel::{Model, Params, Path, Taps};
pub use spectra::{BANDS, Illuminant, Spectrum};
pub use store::{
    COUPLERS, EXTRA_PROFILES, FileLicense, License, NEGS, PACKS, PackEntry, PackFile, SPEKTRAFILM,
    SPEKTRAFILM_BW, Store, Upstream,
};

/// The environment variable that names a pack directory, laid out as
/// upstream's `src/spektrafilm/data`, for the tests that read real
/// data. Those tests are ignored, and fail when run without it.
pub const DATA_ENV: &str = "GREYCARD_FILM_DATA";

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("no cache directory: XDG_CACHE_HOME is not set and the platform names none")]
    NoCacheDir,
    #[error("{}: {source}", path.display())]
    Io {
        path: PathBuf,
        source: std::io::Error,
    },
    #[error("{}: {bytes} bytes, over the {limit} we read", path.display())]
    TooLarge {
        path: PathBuf,
        bytes: u64,
        limit: u64,
    },
    #[error("film pack, {file}: {message}")]
    Json { file: String, message: String },
    #[error("film pack, {file}: {why}")]
    Invalid { file: String, why: String },
    #[error("film pack, {file}: {why}")]
    Mismatch { file: String, why: String },
    #[error("illuminant {0:?} is not one we know")]
    Illuminant(String),
    #[error("illuminant {0:?} needs data we do not have")]
    IlluminantData(String),
    #[error("film stock {id:?}: {why}")]
    Stock { id: String, why: String },
    #[error("film model settings: {0}")]
    Params(String),
}
