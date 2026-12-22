//! The pack: spektrafilm's data directory as upstream lays it out
//! (`src/spektrafilm/data`), read and checked. The film and paper
//! profiles, the enlarger's neutral filter values, the KG3 heat
//! filter's curve, and the spectral upsampling table.
//!
//! The profile schema is ported from spektrafilm
//! (https://github.com/andreavolpato/spektrafilm),
//! `src/spektrafilm/profiles/io.py` (`ProfileInfo`, `ProfileData`,
//! `DensityCurvesModel`, `profile_from_dict`, `_validate_profile`), and
//! the neutral filter lookup from `runtime/params_builder.py`
//! (`apply_database_neutral_print_filters`), and the DIR-coupler preset
//! lookup from `experimental` at `28bf883` (`data/presets_loader.py`
//! `read_coupler_presets`, `runtime/params_builder.py`
//! `_apply_couplers_preset`), copyright 2026 Andrea Volpato,
//! GPL-3.0-or-later as the project's CITATION.cff states it. The
//! files themselves are not ours and are not in this repository: the
//! profiles are CC BY-SA 4.0, copyright Andrea Volpato.
//!
//! A black and white stock (`channel_model` "bw") is one emulsion, and
//! the data darktable's pack carries for one (darktable-spektrafilm,
//! pack 0.3.3) may hold a family of developments: a curve, a base, a
//! sublayer split, and a curve model row a development time. We pick
//! one ([`Development`], the middle by default, as upstream's
//! `select_development_time(None)` does and darktable's
//! `sf_profile_load` in `src/common/spektra_sim.c` follows) and widen
//! the emulsion to three identical channels, so the model downstream
//! stays three-channel; the reading of those shapes follows that
//! darktable file (© darktable developers, GPL-3.0-or-later).
//!
//! The pack is untrusted input. Every file is read whole under a size
//! cap, every array's shape is checked before it is used, and a
//! malformed file is an error naming it, never a panic. Upstream writes
//! a NaN as JSON `null`; we read it back as NaN where upstream's data
//! has them (the spectral densities, at bands a datasheet does not
//! cover) and refuse it where a NaN would mean a broken file.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use serde::Deserialize;
use sha2::{Digest, Sha256};

use crate::Error;
use crate::npy;
use crate::spectra::{self, BANDS, Illuminant, Spectrum};

/// Where each part of the pack lives, relative to its root.
pub mod layout {
    pub const PROFILES: &str = "profiles";
    pub const NEUTRAL_FILTERS: &str = "filters/neutral_print_filters.json";
    pub const KG3: &str = "filters/heat_absorbing/schott/KG3.csv";
    pub const SPECTRA: &str = "luts/spectral_upsampling/irradiance_xy_tc.npy";
    pub const LICENSE: &str = "license/SPEKTRAFILM_LICENSE.txt";
    pub const COUPLERS_PRESETS: &str = "presets/couplers.toml";
}

/// The caps on what we read. Upstream's own files are far under each:
/// a profile is about 206 KB, the table 6 MB, the filters 22 KB.
pub mod limits {
    pub const PROFILE_BYTES: u64 = 4 << 20;
    pub const PROFILES: usize = 256;
    pub const NEUTRAL_BYTES: u64 = 4 << 20;
    pub const NEUTRAL_ENTRIES: usize = 100_000;
    pub const CSV_BYTES: u64 = 1 << 20;
    pub const PRESETS_BYTES: u64 = 1 << 20;
    pub const SPECTRA_BYTES: u64 = 64 << 20;
    /// The upsampling table's side, at most.
    pub const SPECTRA_SIDE: usize = 1024;
    /// The longest density curve.
    pub const CURVE_POINTS: usize = 4096;
    /// The most development times a black and white stock lists.
    pub const DEVELOPMENTS: usize = 16;
    pub const ID_CHARS: usize = 128;
}

/// The neutral filters upstream uses when the database has none for a
/// pair: cyan 0, magenta 65, yellow 55, Kodak CC.
pub const NEUTRAL_DEFAULT: [f64; 3] = [0.0, 65.0, 55.0];

/// Negative or positive (a slide film, or a print film from a slide).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Polarity {
    Negative,
    Positive,
}

/// Film or paper.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Support {
    Film,
    Paper,
}

/// Which stage a profile serves: taking the picture, or printing it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stage {
    Filming,
    Printing,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Use {
    Still,
    Cine,
}

/// How strongly the stock's backing stops halation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Antihalation {
    Strong,
    Weak,
    No,
}

/// Three dye layers, or one black and white emulsion widened to three
/// identical channels.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Channels {
    Color,
    Bw,
}

/// Which development of a black and white stock's family is read.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub enum Development {
    /// The middle time, the lower of the two for an even count:
    /// upstream's and darktable's default.
    #[default]
    Middle,
    /// The time nearest this many minutes, the first of a tie.
    Minutes(f64),
}

impl Development {
    /// The index among `times` this picks; `times` is not empty.
    fn pick(self, times: &[f64]) -> usize {
        match self {
            Self::Minutes(m) if m.is_finite() => {
                let mut best = 0;
                for (i, t) in times.iter().enumerate() {
                    if (t - m).abs() < (times[best] - m).abs() {
                        best = i;
                    }
                }
                best
            }
            _ => (times.len() - 1) / 2,
        }
    }
}

/// A profile's provenance, as its file states it.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Metadata {
    /// The spektrafilm version that wrote it.
    pub version: String,
    pub copyright: String,
    pub created: String,
    pub license: String,
}

/// The parametric density curves, a sum of normal CDFs per channel:
/// `centers`, `amplitudes`, and `sigmas`, each channels by layers.
#[derive(Debug, Clone, PartialEq)]
pub struct CurvesModel {
    pub centers: Vec<Vec<f64>>,
    pub amplitudes: Vec<Vec<f64>>,
    pub sigmas: Vec<Vec<f64>>,
}

/// One film or paper stock.
#[derive(Debug, Clone, PartialEq)]
pub struct Profile {
    /// Upstream's id, `kodak_portra_400`, which is also its file's stem.
    pub id: String,
    /// The stock's name, `Kodak Portra 400`.
    pub name: String,
    pub polarity: Polarity,
    pub support: Support,
    pub stage: Stage,
    pub use_: Use,
    pub antihalation: Antihalation,
    /// The print stock the film is meant for, an id; None for a slide
    /// film and a print stock.
    pub target_print: Option<String>,
    pub channels: Channels,
    /// A black and white stock's development times, minutes, when it
    /// carries a family of them; empty otherwise.
    pub development_times: Vec<f64>,
    /// The development time read of [`Profile::development_times`].
    pub development_time: Option<f64>,
    /// `status_M` or `status_A`.
    pub densitometer: String,
    pub log_sensitivity_density_over_min: f64,
    /// The light the stock is balanced for.
    pub reference_illuminant: Illuminant,
    /// The light its result is viewed under.
    pub viewing_illuminant: Illuminant,
    pub metadata: Metadata,
    /// Per band, the log10 sensitivity of each layer, red, green, blue.
    /// NaN at bands the data does not cover, read as no sensitivity.
    pub log_sensitivity: Box<[[f64; 3]; BANDS]>,
    /// Per band, each dye's spectral density, cyan, magenta, yellow.
    /// NaN at bands the data does not cover.
    pub channel_density: Box<[[f64; 3]; BANDS]>,
    /// The base's (and fog's) spectral density. NaN where uncovered.
    pub base_density: Box<Spectrum>,
    /// The spectral density of a mid-scale neutral. NaN where uncovered,
    /// and throughout for a stock that gives none.
    pub midscale_neutral_density: Box<Spectrum>,
    /// The density curves' log10 exposures, increasing.
    pub log_exposure: Vec<f64>,
    /// Per log exposure, each channel's density.
    pub density_curves: Vec<[f64; 3]>,
    /// Per log exposure, each sublayer's density per channel,
    /// `[sublayer][channel]`; None when the profile has none.
    pub density_curves_layers: Option<Vec<[[f64; 3]; 3]>>,
    pub curves_model: CurvesModel,
    /// The spectral upsampling's band-pass window, four numbers; None
    /// for a print stock.
    pub window: Option<[f64; 4]>,
    /// The surface adaptation's parameters, rows of numbers; empty for a
    /// print stock.
    pub surface: Vec<Vec<f64>>,
}

impl Profile {
    /// A profile from its JSON, named `stem` for the errors and checked
    /// against its own id.
    pub fn from_json(bytes: &[u8], stem: &str) -> Result<Self, Error> {
        Self::from_json_at(bytes, stem, Development::Middle)
    }

    /// [`Profile::from_json`] with a black and white stock's family of
    /// developments read at `development`; a stock without one reads as
    /// it would anyway.
    pub fn from_json_at(bytes: &[u8], stem: &str, development: Development) -> Result<Self, Error> {
        let file = format!("{}/{stem}.json", layout::PROFILES);
        let raw: RawProfile = serde_json::from_slice(bytes).map_err(|e| Error::Json {
            file: file.clone(),
            message: e.to_string(),
        })?;
        let invalid = |why: String| Error::Invalid {
            file: file.clone(),
            why,
        };
        convert(raw, stem, development).map_err(invalid)
    }

    pub fn is_film(&self) -> bool {
        self.support == Support::Film && self.stage == Stage::Filming
    }

    /// A stock prints are made on: a paper, or a cine print film.
    pub fn is_print(&self) -> bool {
        self.stage == Stage::Printing
    }

    /// A film that is the picture itself, scanned rather than printed:
    /// a slide.
    pub fn is_slide(&self) -> bool {
        self.is_film() && self.polarity == Polarity::Positive
    }

    pub fn is_bw(&self) -> bool {
        self.channels == Channels::Bw
    }
}

/// The enlarger's neutral filter values, by print stock, then lamp,
/// then film.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct NeutralFilters {
    by_print: BTreeMap<String, BTreeMap<String, BTreeMap<String, [f64; 3]>>>,
}

impl NeutralFilters {
    pub fn from_json(bytes: &[u8]) -> Result<Self, Error> {
        let file = layout::NEUTRAL_FILTERS.to_string();
        type Raw = BTreeMap<String, BTreeMap<String, BTreeMap<String, Vec<f64>>>>;
        let raw: Raw = serde_json::from_slice(bytes).map_err(|e| Error::Json {
            file: file.clone(),
            message: e.to_string(),
        })?;
        let mut count = 0usize;
        let mut by_print = BTreeMap::new();
        for (print, lamps) in raw {
            let mut by_lamp = BTreeMap::new();
            for (lamp, films) in lamps {
                let mut by_film = BTreeMap::new();
                for (film, cmy) in films {
                    count += 1;
                    let ok = cmy.len() == 3 && cmy.iter().all(|v| v.is_finite());
                    if !ok || count > limits::NEUTRAL_ENTRIES {
                        return Err(Error::Invalid {
                            file,
                            why: format!("{print}, {lamp}, {film}: three finite numbers wanted"),
                        });
                    }
                    by_film.insert(film, [cmy[0], cmy[1], cmy[2]]);
                }
                by_lamp.insert(lamp, by_film);
            }
            by_print.insert(print, by_lamp);
        }
        Ok(Self { by_print })
    }

    /// The cyan, magenta, and yellow values, Kodak CC, that print `film`
    /// neutral on `print` under `lamp`; None when the database has no
    /// such triple, and the caller falls back to [`NEUTRAL_DEFAULT`] as
    /// upstream does.
    pub fn get(&self, print: &str, lamp: &str, film: &str) -> Option<[f64; 3]> {
        self.by_print.get(print)?.get(lamp)?.get(film).copied()
    }

    /// How many triples there are.
    pub fn len(&self) -> usize {
        self.by_print
            .values()
            .flat_map(|l| l.values())
            .map(|f| f.len())
            .sum()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

/// The spectral upsampling table: for each of `side` by `side` points
/// in its triangular chromaticity coordinates, an irradiance spectrum
/// on the bands.
#[derive(Debug, Clone, PartialEq)]
pub struct SpectraTable {
    pub side: usize,
    data: Vec<f32>,
}

impl SpectraTable {
    pub fn from_npy(bytes: &[u8]) -> Result<Self, Error> {
        let invalid = |why: String| Error::Invalid {
            file: layout::SPECTRA.into(),
            why,
        };
        let max = limits::SPECTRA_SIDE * limits::SPECTRA_SIDE * BANDS;
        let a = npy::parse(bytes, max).map_err(invalid)?;
        let side = match a.shape[..] {
            [i, j, b] if i == j && b == BANDS && (2..=limits::SPECTRA_SIDE).contains(&i) => i,
            _ => {
                return Err(invalid(format!(
                    "shape {:?}, n by n by {BANDS} wanted",
                    a.shape
                )));
            }
        };
        if let Some(bad) = a.data.iter().position(|v| !v.is_finite()) {
            return Err(invalid(format!("value {bad} is not finite")));
        }
        Ok(Self { side, data: a.data })
    }

    /// The spectrum at row `i`, column `j`; both under [`SpectraTable::side`],
    /// or it panics.
    pub fn at(&self, i: usize, j: usize) -> &[f32] {
        assert!(
            i < self.side && j < self.side,
            "({i}, {j}) is off the table"
        );
        let k = (i * self.side + j) * BANDS;
        &self.data[k..k + BANDS]
    }
}

/// Per-stock DIR-coupler gamma presets from `presets/couplers.toml`
/// (upstream `spektrafilm` `experimental` `28bf883`, CC BY-SA 4.0).
/// Lookup follows `_apply_couplers_preset`:
/// `defaults.<color|bw>.<positive|negative>`, then
/// `defaults.color.negative.cine.<tungsten|daylight>` for color cine
/// negatives, then `[<stock_id>]`.
#[derive(Debug, Clone, PartialEq)]
pub struct CouplersPresets {
    root: toml::Table,
}

impl CouplersPresets {
    pub fn from_toml(bytes: &[u8]) -> Result<Self, Error> {
        let text = std::str::from_utf8(bytes).map_err(|e| Error::Invalid {
            file: layout::COUPLERS_PRESETS.into(),
            why: format!("not UTF-8: {e}"),
        })?;
        let root: toml::Table = toml::from_str(text).map_err(|e| Error::Invalid {
            file: layout::COUPLERS_PRESETS.into(),
            why: format!("TOML: {e}"),
        })?;
        for (ch, pol) in [
            ("color", "positive"),
            ("color", "negative"),
            ("bw", "positive"),
            ("bw", "negative"),
        ] {
            if sub_table(&root, &["defaults", ch, pol]).is_none() {
                return Err(Error::Invalid {
                    file: layout::COUPLERS_PRESETS.into(),
                    why: format!("missing [defaults.{ch}.{pol}]"),
                });
            }
        }
        Ok(Self { root })
    }

    /// The DIR-coupler parameters for `p` from this table, with
    /// upstream `experimental`'s Langmuir saturation enabled. Only the
    /// stocks in [`Pack::preset_stocks`] take them
    /// ([`Pack::couplers_for`]).
    pub fn for_profile(&self, p: &Profile) -> crate::curves::Couplers {
        let mut out = crate::curves::Couplers::for_profile(p);
        out.langmuir = true;
        let ch = if p.is_bw() { "bw" } else { "color" };
        let pol = if p.is_slide() { "positive" } else { "negative" };
        let mut apply = |t: Option<&toml::Table>| {
            let Some(t) = t else { return };
            if let Some(v) = toml_arr::<3>(t, "gamma_samelayer_rgb") {
                out.samelayer = v;
            }
            if let Some(v) = toml_arr::<2>(t, "gamma_interlayer_r_to_gb") {
                out.r_to_gb = v;
            }
            if let Some(v) = toml_arr::<2>(t, "gamma_interlayer_g_to_rb") {
                out.g_to_rb = v;
            }
            if let Some(v) = toml_arr::<2>(t, "gamma_interlayer_b_to_rg") {
                out.b_to_rg = v;
            }
        };
        let defaults = sub_table(&self.root, &["defaults", ch, pol]);
        apply(defaults);
        if !p.is_bw() && !p.is_slide() && p.use_ == Use::Cine {
            let branch = match p.reference_illuminant {
                Illuminant::Incandescent | Illuminant::TungstenKg3 => "tungsten",
                Illuminant::BlackBody(k) if k < 4000.0 => "tungsten",
                _ => "daylight",
            };
            apply(defaults.and_then(|d| sub_table(d, &["cine", branch])));
        }
        apply(sub_table(&self.root, &[p.id.as_str()]));
        if p.is_bw() {
            out = out.single_emulsion();
        }
        out
    }
}

fn sub_table<'a>(root: &'a toml::Table, path: &[&str]) -> Option<&'a toml::Table> {
    path.iter().try_fold(root, |t, key| t.get(*key)?.as_table())
}

fn toml_arr<const N: usize>(t: &toml::Table, key: &str) -> Option<[f64; N]> {
    let arr = t.get(key)?.as_array()?;
    if arr.len() != N {
        return None;
    }
    let mut out = [0.0; N];
    for (dst, v) in out.iter_mut().zip(arr) {
        let x = v.as_float().or_else(|| v.as_integer().map(|i| i as f64))?;
        if !x.is_finite() {
            return None;
        }
        *dst = x.max(0.0);
    }
    Some(out)
}

/// A pack read whole.
#[derive(Debug, Clone)]
pub struct Pack {
    /// By id.
    pub profiles: BTreeMap<String, Profile>,
    pub neutral_filters: NeutralFilters,
    /// The Schott KG3 heat filter's transmittance on the bands.
    pub kg3: Spectrum,
    pub spectra: SpectraTable,
    /// Per-stock DIR-coupler presets (`presets/couplers.toml`), when
    /// shipped by the pack or an overlay entry.
    pub couplers: Option<CouplersPresets>,
    /// The stocks that take [`Pack::couplers`]'s gammas and Langmuir
    /// saturation, by id: the color slides added beside the base pack's
    /// ([`Pack::add_profiles_pinned`]).
    pub preset_stocks: BTreeSet<String>,
    /// Each file read, by its path in the pack, with its SHA-256.
    pub hashes: BTreeMap<String, String>,
}

impl Pack {
    /// Read the pack at `root`: every `profiles/*.json`, and the other
    /// parts at their places in [`layout`]. The license file is not
    /// read here; the store checks it. Nothing is checked against a
    /// pin: for the store's checked read, see [`Pack::open_pinned`].
    pub fn open(root: &Path) -> Result<Self, Error> {
        Self::read(root, None)
    }

    /// [`Pack::open`] against a pin of every file's path and SHA-256:
    /// the directory must hold exactly the pinned files, and each
    /// file's hash is compared as soon as it is read, before any file
    /// is parsed. A corrupt or tampered file is a [`Error::Mismatch`]
    /// naming it, and never reaches a parser.
    pub fn open_pinned(root: &Path, pin: &BTreeMap<String, String>) -> Result<Self, Error> {
        Self::read(root, Some(pin))
    }

    fn read(root: &Path, pin: Option<&BTreeMap<String, String>>) -> Result<Self, Error> {
        let stems = profile_stems(root)?;
        if stems.is_empty() {
            return Err(Error::Invalid {
                file: layout::PROFILES.into(),
                why: "no profiles".into(),
            });
        }

        // Every file the pack is made of, with its cap.
        let mut files: Vec<(String, u64)> = stems
            .iter()
            .map(|stem| {
                (
                    format!("{}/{stem}.json", layout::PROFILES),
                    limits::PROFILE_BYTES,
                )
            })
            .collect();
        files.push((layout::NEUTRAL_FILTERS.into(), limits::NEUTRAL_BYTES));
        files.push((layout::KG3.into(), limits::CSV_BYTES));
        files.push((layout::SPECTRA.into(), limits::SPECTRA_BYTES));
        let want_couplers = pin.is_none() && root.join(layout::COUPLERS_PRESETS).is_file();
        if want_couplers {
            files.push((layout::COUPLERS_PRESETS.into(), limits::PRESETS_BYTES));
        }

        if let Some(pin) = pin {
            exactly_pinned(&files, pin)?;
        }
        let (hashes, bytes) = read_hashed(root, files, pin)?;
        let take = |rel: &str| bytes.get(rel).map(Vec::as_slice).unwrap_or_default();

        let mut profiles = BTreeMap::new();
        for stem in &stems {
            let rel = format!("{}/{stem}.json", layout::PROFILES);
            let p = Profile::from_json(take(&rel), stem)?;
            profiles.insert(p.id.clone(), p);
        }
        let neutral_filters = NeutralFilters::from_json(take(layout::NEUTRAL_FILTERS))?;
        let kg3 = curve_from_csv(take(layout::KG3), 1.0).map_err(|why| Error::Invalid {
            file: layout::KG3.into(),
            why,
        })?;
        let spectra = SpectraTable::from_npy(take(layout::SPECTRA))?;
        let couplers = if want_couplers {
            Some(CouplersPresets::from_toml(take(layout::COUPLERS_PRESETS))?)
        } else {
            None
        };
        Ok(Self {
            profiles,
            neutral_filters,
            kg3,
            spectra,
            couplers,
            preset_stocks: BTreeSet::new(),
            hashes,
        })
    }

    /// Profiles from another source added to the pack: every
    /// `profiles/*.json` under `root`, which must be exactly the pinned
    /// files, each of its hash, read and hashed before any is parsed, as
    /// [`Pack::open_pinned`] reads. None may be a stock the pack has
    /// already. All or nothing: on an error the pack is as it was. The
    /// files' hashes join [`Pack::hashes`], so the pack's id moves with
    /// them. The color slides among them take the coupler presets
    /// ([`Pack::preset_stocks`]): their steep curves fold under the
    /// `spektrafilm` `main` gammas, which the base pack's stocks and the
    /// black and white ones are rendered with.
    pub fn add_profiles_pinned(
        &mut self,
        root: &Path,
        pin: &BTreeMap<String, String>,
    ) -> Result<(), Error> {
        let prefix = format!("{}/", layout::PROFILES);
        if let Some(other) = pin
            .keys()
            .find(|p| !p.starts_with(&prefix) || !p.ends_with(".json"))
        {
            return Err(Error::Mismatch {
                file: other.clone(),
                why: "not a profile".into(),
            });
        }
        let stems = profile_stems(root)?;
        if self.profiles.len() + stems.len() > limits::PROFILES {
            return Err(Error::Invalid {
                file: layout::PROFILES.into(),
                why: format!("over {} profiles", limits::PROFILES),
            });
        }
        let files: Vec<(String, u64)> = stems
            .iter()
            .map(|stem| (format!("{prefix}{stem}.json"), limits::PROFILE_BYTES))
            .collect();
        exactly_pinned(&files, pin)?;
        let (hashes, bytes) = read_hashed(root, files, Some(pin))?;
        let mut added = BTreeMap::new();
        for stem in &stems {
            let rel = format!("{prefix}{stem}.json");
            let p = Profile::from_json(&bytes[&rel], stem)?;
            if self.profiles.contains_key(&p.id) || self.hashes.contains_key(&rel) {
                return Err(Error::Mismatch {
                    file: rel,
                    why: "a stock the pack has already".into(),
                });
            }
            added.insert(p.id.clone(), p);
        }
        self.preset_stocks.extend(
            added
                .values()
                .filter(|p| p.is_film() && p.is_slide() && !p.is_bw())
                .map(|p| p.id.clone()),
        );
        self.profiles.extend(added);
        self.hashes.extend(hashes);
        Ok(())
    }

    /// Required `presets/couplers.toml` read into the pack against a
    /// pin of that single file: hashed before parsing, all or nothing.
    /// Its hash joins [`Pack::hashes`], so the pack's id moves with it.
    pub fn add_couplers_pinned(
        &mut self,
        root: &Path,
        pin: &BTreeMap<String, String>,
    ) -> Result<(), Error> {
        let files = vec![(layout::COUPLERS_PRESETS.into(), limits::PRESETS_BYTES)];
        exactly_pinned(&files, pin)?;
        let (hashes, bytes) = read_hashed(root, files, Some(pin))?;
        let couplers = CouplersPresets::from_toml(&bytes[layout::COUPLERS_PRESETS])?;
        self.couplers = Some(couplers);
        self.hashes.extend(hashes);
        Ok(())
    }

    /// The DIR-coupler parameters for `p`: the hardcoded `spektrafilm`
    /// `main` gammas with no Langmuir saturation, or for a stock in
    /// [`Pack::preset_stocks`] the pack's `presets/couplers.toml`, when
    /// present, with it. The presets retune every stock, and we find
    /// skin on the color negatives worse under them, so only the stocks
    /// that need them take them.
    pub fn couplers_for(&self, p: &Profile) -> crate::curves::Couplers {
        match &self.couplers {
            Some(presets) if self.preset_stocks.contains(&p.id) => presets.for_profile(p),
            _ => crate::curves::Couplers::for_profile(p),
        }
    }

    pub fn profile(&self, id: &str) -> Option<&Profile> {
        self.profiles.get(id)
    }

    /// The films, in id order.
    pub fn films(&self) -> impl Iterator<Item = &Profile> {
        self.profiles.values().filter(|p| p.is_film())
    }

    /// The print stocks, papers and print films, in id order.
    pub fn prints(&self) -> impl Iterator<Item = &Profile> {
        self.profiles.values().filter(|p| p.is_print())
    }

    /// An illuminant's spectrum, with the pack's KG3 curve for the lamp.
    pub fn illuminant(&self, illuminant: Illuminant) -> Result<Spectrum, Error> {
        illuminant.spectrum(Some(&self.kg3))
    }

    /// The pack's identity: the first 16 hex digits of the SHA-256 of
    /// every file's path and hash, one line each in path order. Another
    /// pack's files give another id.
    pub fn id(&self) -> String {
        pack_id(&self.hashes)
    }
}

/// The stems of the `profiles/*.json` under `root`, sorted, no more
/// than [`limits::PROFILES`].
fn profile_stems(root: &Path) -> Result<Vec<String>, Error> {
    let dir = root.join(layout::PROFILES);
    let mut stems = Vec::new();
    let entries = std::fs::read_dir(&dir).map_err(|e| Error::io(&dir, e))?;
    for entry in entries {
        let entry = entry.map_err(|e| Error::io(&dir, e))?;
        let name = entry.file_name();
        let Some(stem) = name.to_str().and_then(|n| n.strip_suffix(".json")) else {
            continue;
        };
        stems.push(stem.to_string());
        if stems.len() > limits::PROFILES {
            return Err(Error::Invalid {
                file: layout::PROFILES.into(),
                why: format!("over {} profiles", limits::PROFILES),
            });
        }
    }
    stems.sort();
    Ok(stems)
}

/// `files` are exactly the pinned ones: none more, none fewer.
fn exactly_pinned(files: &[(String, u64)], pin: &BTreeMap<String, String>) -> Result<(), Error> {
    if let Some((extra, _)) = files.iter().find(|(rel, _)| !pin.contains_key(rel)) {
        return Err(Error::Mismatch {
            file: extra.clone(),
            why: "not a file of the pack".into(),
        });
    }
    if let Some(missing) = pin.keys().find(|p| !files.iter().any(|(rel, _)| rel == *p)) {
        return Err(Error::Mismatch {
            file: missing.clone(),
            why: "missing".into(),
        });
    }
    Ok(())
}

/// Every file read under its cap and hashed, each compared with its pin
/// (if any) as soon as it is read, before any is parsed: the hashes,
/// and the bytes, by path.
#[allow(clippy::type_complexity)]
fn read_hashed(
    root: &Path,
    files: Vec<(String, u64)>,
    pin: Option<&BTreeMap<String, String>>,
) -> Result<(BTreeMap<String, String>, BTreeMap<String, Vec<u8>>), Error> {
    let mut hashes = BTreeMap::new();
    let mut bytes = BTreeMap::new();
    for (rel, cap) in files {
        let b = read_capped(&root.join(&rel), cap)?;
        let sha = sha256_hex(&b);
        if let Some(want) = pin.and_then(|p| p.get(&rel))
            && *want != sha
        {
            return Err(Error::Mismatch {
                file: rel,
                why: format!("SHA-256 {sha}, {want} wanted"),
            });
        }
        hashes.insert(rel.clone(), sha);
        bytes.insert(rel, b);
    }
    Ok((hashes, bytes))
}

/// [`Pack::id`] for a list of files and their hashes.
pub fn pack_id(hashes: &BTreeMap<String, String>) -> String {
    let mut h = Sha256::new();
    for (path, sha) in hashes {
        h.update(path.as_bytes());
        h.update(b"\t");
        h.update(sha.as_bytes());
        h.update(b"\n");
    }
    hex(&h.finalize())[..16].to_string()
}

/// Bytes' SHA-256 in lower-case hex, as an entry pins a file.
pub fn sha256_hex(bytes: &[u8]) -> String {
    hex(&Sha256::digest(bytes))
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// A file read whole, refused past `cap` bytes before and while it is
/// read.
pub(crate) fn read_capped(path: &Path, cap: u64) -> Result<Vec<u8>, Error> {
    use std::io::Read;
    let file = std::fs::File::open(path).map_err(|e| Error::io(path, e))?;
    let too_large = |bytes| Error::TooLarge {
        path: path.to_path_buf(),
        bytes,
        limit: cap,
    };
    let len = file.metadata().map_err(|e| Error::io(path, e))?.len();
    if len > cap {
        return Err(too_large(len));
    }
    let mut out = Vec::with_capacity(len as usize);
    file.take(cap + 1)
        .read_to_end(&mut out)
        .map_err(|e| Error::io(path, e))?;
    if out.len() as u64 > cap {
        return Err(too_large(out.len() as u64));
    }
    Ok(out)
}

/// A filter's curve from upstream's CSV, wavelength and value a line,
/// resampled to the bands ([`spectra::akima_resample`]).
pub fn curve_from_csv(bytes: &[u8], scale: f64) -> Result<Spectrum, String> {
    let text = std::str::from_utf8(bytes).map_err(|_| "not text".to_string())?;
    let mut points = Vec::new();
    for (n, line) in text.lines().enumerate() {
        let line = line.split('#').next().unwrap_or("").trim();
        if line.is_empty() {
            continue;
        }
        let mut cols = line.split(',').map(str::trim);
        let (Some(x), Some(y), None) = (cols.next(), cols.next(), cols.next()) else {
            return Err(format!("line {}: two columns wanted", n + 1));
        };
        let (Ok(x), Ok(y)) = (x.parse::<f64>(), y.parse::<f64>()) else {
            return Err(format!("line {}: not numbers", n + 1));
        };
        points.push((x, y));
    }
    spectra::akima_resample(&points, scale)
}

// The JSON as upstream writes it. Missing fields take upstream's
// dataclass defaults; unknown fields are ignored.

#[derive(Deserialize)]
struct RawProfile {
    #[serde(default)]
    metadata: RawMetadata,
    info: RawInfo,
    data: RawData,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct RawMetadata {
    version: Option<String>,
    copyright: Option<String>,
    created: Option<String>,
    license: Option<String>,
}

#[derive(Deserialize)]
struct RawInfo {
    stock: Option<String>,
    name: Option<String>,
    #[serde(rename = "type", default = "d_negative")]
    polarity: String,
    #[serde(default = "d_film")]
    support: String,
    #[serde(default = "d_filming")]
    stage: String,
    #[serde(rename = "use", default = "d_still")]
    use_: String,
    #[serde(default = "d_weak")]
    antihalation: String,
    #[serde(default)]
    target_print: Option<String>,
    #[serde(default = "d_color")]
    channel_model: String,
    #[serde(default = "d_status_m")]
    densitometer: String,
    #[serde(default = "d_over_min")]
    log_sensitivity_density_over_min: f64,
    #[serde(default = "d_d55")]
    reference_illuminant: String,
    #[serde(default = "d_d50")]
    viewing_illuminant: String,
}

fn d_negative() -> String {
    "negative".into()
}
fn d_film() -> String {
    "film".into()
}
fn d_filming() -> String {
    "filming".into()
}
fn d_still() -> String {
    "still".into()
}
fn d_weak() -> String {
    "weak".into()
}
fn d_color() -> String {
    "color".into()
}
fn d_status_m() -> String {
    "status_M".into()
}
fn d_over_min() -> f64 {
    0.2
}
fn d_d55() -> String {
    "D55".into()
}
fn d_d50() -> String {
    "D50".into()
}

/// A number, or `null` for upstream's NaN.
type Num = Option<f64>;

/// The window, the surface, and the mid-scale neutral are `null` in a
/// black and white profile; a field `null` reads as one left out.
#[derive(Deserialize)]
struct RawData {
    wavelengths: Vec<Num>,
    log_sensitivity: Vec<Vec<Num>>,
    #[serde(default)]
    hanatos2025_adaptation_window_params: Option<Vec<Num>>,
    #[serde(default)]
    hanatos2025_adaptation_surface_params: Option<Vec<Vec<Num>>>,
    channel_density: Vec<Vec<Num>>,
    base_density: RawBands,
    midscale_neutral_density: Option<Vec<Num>>,
    log_exposure: Vec<Num>,
    density_curves: Vec<Vec<Num>>,
    #[serde(default)]
    density_curves_layers: Vec<Vec<Vec<Num>>>,
    density_curves_model: RawModel,
    #[serde(default)]
    default_development_time: Num,
    /// A black and white stock's development times, minutes.
    #[serde(default)]
    development_time: Option<Vec<Num>>,
}

/// A spectrum, or per band a row: one number a development time.
#[derive(Deserialize)]
#[serde(untagged)]
enum RawBands {
    Flat(Vec<Num>),
    Rows(Vec<Vec<Num>>),
}

#[derive(Deserialize)]
struct RawModel {
    #[serde(default = "d_cdfs")]
    model_type: String,
    centers: Vec<Vec<Num>>,
    amplitudes: Vec<Vec<Num>>,
    sigmas: Vec<Vec<Num>>,
}

fn d_cdfs() -> String {
    "cdfs".into()
}

/// How a row of per-channel numbers is read: three dyes' own, or one
/// emulsion's, widened to three. For the emulsion, a row holds one
/// number (or three, written widened already), or, for a stock with a
/// family of developments, one a development time, of which `at` is
/// read.
#[derive(Debug, Clone, Copy)]
enum Width {
    Color,
    Mono { family: usize, at: usize },
}

impl Width {
    fn read(self, what: &str, row: &[Num], nan_ok: bool) -> Result<[f64; 3], String> {
        let one = |v: Num| match v {
            Some(x) => Ok([x; 3]),
            None if nan_ok => Ok([f64::NAN; 3]),
            None => Err(format!("{what} has a NaN")),
        };
        match self {
            Self::Color => triple(what, row, nan_ok),
            Self::Mono { family, at } if family > 1 => {
                if row.len() != family {
                    return Err(format!(
                        "{what}: a row of {}, one a development time ({family}) wanted",
                        row.len()
                    ));
                }
                one(row[at])
            }
            // Written as three, the first is the emulsion's, as
            // upstream's `match_channels` takes it: three different
            // numbers never make three channels of one emulsion.
            Self::Mono { .. } => match row.len() {
                1 | 3 => one(row[0]),
                k => Err(format!("{what}: a row of {k}, 1 or 3 wanted")),
            },
        }
    }
}

fn convert(raw: RawProfile, stem: &str, development: Development) -> Result<Profile, String> {
    let info = raw.info;
    let id = info.stock.ok_or("no info.stock")?;
    check_id(&id)?;
    if id != stem {
        return Err(format!("info.stock is {id:?}, the file is {stem:?}"));
    }
    let target_print = match info.target_print {
        Some(t) => {
            check_id(&t).map_err(|e| format!("target_print: {e}"))?;
            Some(t)
        }
        None => None,
    };
    let pick = |what: &str, v: &str, of: &[&str]| -> Result<usize, String> {
        of.iter()
            .position(|o| *o == v)
            .ok_or_else(|| format!("{what} {v:?}, one of {of:?} wanted"))
    };
    let polarity = [Polarity::Negative, Polarity::Positive]
        [pick("type", &info.polarity, &["negative", "positive"])?];
    let support =
        [Support::Film, Support::Paper][pick("support", &info.support, &["film", "paper"])?];
    let stage =
        [Stage::Filming, Stage::Printing][pick("stage", &info.stage, &["filming", "printing"])?];
    let use_ = [Use::Still, Use::Cine][pick("use", &info.use_, &["still", "cine"])?];
    let antihalation = [Antihalation::Strong, Antihalation::Weak, Antihalation::No][pick(
        "antihalation",
        &info.antihalation,
        &["strong", "weak", "no"],
    )?];
    let channels = [Channels::Color, Channels::Bw]
        [pick("channel_model", &info.channel_model, &["color", "bw"])?];
    let illuminant = |what: &str, label: &str| {
        Illuminant::parse(label)
            .map_err(|_| format!("{what} {label:?} is not an illuminant we know"))
    };
    let reference_illuminant = illuminant("reference_illuminant", &info.reference_illuminant)?;
    let viewing_illuminant = illuminant("viewing_illuminant", &info.viewing_illuminant)?;
    if !info.log_sensitivity_density_over_min.is_finite() {
        return Err("log_sensitivity_density_over_min is not finite".into());
    }
    if info.densitometer.len() > limits::ID_CHARS {
        return Err("densitometer is too long".into());
    }

    let d = raw.data;
    let wl = finite_vec("wavelengths", &d.wavelengths)?;
    let on_grid = wl.len() == BANDS
        && wl
            .iter()
            .enumerate()
            .all(|(i, w)| (w - spectra::wavelength(i)).abs() < 1e-6);
    if !on_grid {
        return Err(format!(
            "wavelengths are not {} to {} nm in {} nm steps",
            spectra::FIRST_NM,
            spectra::wavelength(BANDS - 1),
            spectra::STEP_NM
        ));
    }
    // A black and white stock's family of developments, and the one
    // read.
    let development_times = finite_vec(
        "development_time",
        d.development_time.as_deref().unwrap_or_default(),
    )?;
    if development_times.len() > limits::DEVELOPMENTS {
        return Err(format!(
            "{} development times, at most {}",
            development_times.len(),
            limits::DEVELOPMENTS
        ));
    }
    let family = development_times.len();
    if family > 1 && channels != Channels::Bw {
        return Err("a family of developments on a color stock".into());
    }
    let at = if family > 1 {
        match (development, d.default_development_time) {
            (Development::Middle, Some(t)) if t.is_finite() => {
                Development::Minutes(t).pick(&development_times)
            }
            _ => development.pick(&development_times),
        }
    } else {
        0
    };
    let development_time = (family > 1).then(|| development_times[at]);
    let width = match channels {
        Channels::Color => Width::Color,
        Channels::Bw => Width::Mono { family, at },
    };

    // A band the data does not cover is NaN, read downstream as no
    // sensitivity; but every layer must see some light.
    // One emulsion's spectra, written as one column or three, are
    // widened to three.
    let spectra_width = match channels {
        Channels::Color => Width::Color,
        Channels::Bw => Width::Mono { family: 1, at: 0 },
    };
    let log_sensitivity = bands_with("log_sensitivity", &d.log_sensitivity, spectra_width, true)?;
    if (0..3).any(|c| log_sensitivity.iter().all(|r| !r[c].is_finite())) {
        return Err("log_sensitivity: a layer with no number".into());
    }
    let mut channel_density =
        bands_with("channel_density", &d.channel_density, spectra_width, true)?;
    // A single-column B&W `channel_density` holds the whole emulsion's
    // spectral density (e.g. `[1.0]` per band). Downstream sums all
    // three channels (`d0*cd0 + d1*cd1 + d2*cd2`), so widening 1 -> 3
    // splits it equally (`v / 3.0`), matching darktable's pre-widened
    // `[1/3, 1/3, 1/3]` three-column B&W profiles.
    if channels == Channels::Bw {
        for (dst, raw_row) in channel_density.iter_mut().zip(&d.channel_density) {
            if raw_row.len() == 1 {
                *dst = dst.map(|v| v / 3.0);
            }
        }
    }
    let base_density = match &d.base_density {
        RawBands::Flat(v) if family <= 1 => bands("base_density", v)?,
        RawBands::Flat(_) => {
            return Err("base_density: one spectrum for a family of developments".into());
        }
        RawBands::Rows(rows) if channels == Channels::Bw => {
            if rows.len() != BANDS {
                return Err(format!("base_density: {} rows, {BANDS} wanted", rows.len()));
            }
            let mut out = Box::new([0.0; BANDS]);
            for (o, row) in out.iter_mut().zip(rows) {
                *o = width.read("base_density", row, true)?[0];
            }
            out
        }
        RawBands::Rows(_) => return Err("base_density: rows on a color stock".into()),
    };
    let midscale_neutral_density = match &d.midscale_neutral_density {
        Some(v) => bands("midscale_neutral_density", v)?,
        None => Box::new([f64::NAN; BANDS]),
    };

    let log_exposure = finite_vec("log_exposure", &d.log_exposure)?;
    let n = log_exposure.len();
    if !(2..=limits::CURVE_POINTS).contains(&n) {
        return Err(format!(
            "{n} log exposures, 2 to {} wanted",
            limits::CURVE_POINTS
        ));
    }
    if log_exposure.windows(2).any(|w| w[1] <= w[0]) {
        return Err("log_exposure does not increase".into());
    }
    if d.density_curves.len() != n {
        return Err(format!(
            "{} density curve rows for {n} log exposures",
            d.density_curves.len()
        ));
    }
    let density_curves = d
        .density_curves
        .iter()
        .map(|row| width.read("density_curves", row, true))
        .collect::<Result<Vec<_>, _>>()?;
    let density_curves_layers = if d.density_curves_layers.is_empty() {
        None
    } else {
        if d.density_curves_layers.len() != n {
            return Err(format!(
                "{} density_curves_layers rows for {n} log exposures",
                d.density_curves_layers.len()
            ));
        }
        let rows = d
            .density_curves_layers
            .iter()
            .map(|layers| {
                // Each sublayer is its own grain layer downstream.
                // Color profiles must carry exactly three; black and
                // white profiles written with four components (as
                // Negs's ported B&W stocks are) fold the extra
                // sublayers into the third slot, approximating their
                // grain into three layers.
                let ok = match channels {
                    Channels::Color => layers.len() == 3,
                    Channels::Bw => layers.len() >= 3,
                };
                if !ok {
                    return Err("density_curves_layers: three sublayers a row wanted".to_string());
                }
                let l0 = width.read("density_curves_layers", &layers[0], true)?;
                let l1 = width.read("density_curves_layers", &layers[1], true)?;
                let mut l2 = width.read("density_curves_layers", &layers[2], true)?;
                for extra in &layers[3..] {
                    let e = width.read("density_curves_layers", extra, true)?;
                    for c in 0..3 {
                        l2[c] += e[c];
                    }
                }
                Ok([l0, l1, l2])
            })
            .collect::<Result<Vec<_>, _>>()?;
        Some(rows)
    };

    // Upstream's main writes "cdfs"; darktable's pack, the same sum of
    // normal distribution functions, "norm_cdfs".
    let m = d.density_curves_model;
    if !matches!(m.model_type.as_str(), "cdfs" | "norm_cdfs") {
        return Err(format!(
            "density_curves_model.model_type {:?}, \"cdfs\" or \"norm_cdfs\" wanted",
            m.model_type
        ));
    }
    let mut centers = matrix("density_curves_model.centers", &m.centers)?;
    let mut amplitudes = matrix("density_curves_model.amplitudes", &m.amplitudes)?;
    let mut sigmas = matrix("density_curves_model.sigmas", &m.sigmas)?;
    let shape = |a: &Vec<Vec<f64>>| (a.len(), a.first().map_or(0, Vec::len));
    let (c, l) = shape(&centers);
    let rows_ok = match channels {
        Channels::Color => (1..=3).contains(&c),
        Channels::Bw => (1..=limits::DEVELOPMENTS).contains(&c),
    };
    if !rows_ok || !(1..=8).contains(&l) || shape(&amplitudes) != (c, l) || shape(&sigmas) != (c, l)
    {
        return Err("density_curves_model: centers, amplitudes, and sigmas must share a shape of 1 to 3 channels (a black and white stock's: 1 to 16 developments) by 1 to 8 layers".into());
    }
    // A black and white stock's rows are its developments, not its
    // channels (darktable's `dev_major`): the one read, or the middle
    // where the times are not given, widened to three channels.
    if channels == Channels::Bw {
        let row = if family > 1 {
            if c != family {
                return Err(format!(
                    "density_curves_model: {c} rows for {family} development times"
                ));
            }
            at
        } else {
            (c - 1) / 2
        };
        for a in [&mut centers, &mut amplitudes, &mut sigmas] {
            *a = vec![a[row].clone(); 3];
        }
    }

    let window = finite_vec(
        "hanatos2025_adaptation_window_params",
        d.hanatos2025_adaptation_window_params
            .as_deref()
            .unwrap_or_default(),
    )?;
    let window = match window.len() {
        0 => None,
        4 => Some([window[0], window[1], window[2], window[3]]),
        k => return Err(format!("{k} window parameters, 0 or 4 wanted")),
    };
    let surface_raw = d.hanatos2025_adaptation_surface_params.unwrap_or_default();
    let surface = if surface_raw.is_empty() {
        Vec::new()
    } else {
        let s = matrix("hanatos2025_adaptation_surface_params", &surface_raw)?;
        if s.len() > 8 || s[0].len() > 64 {
            return Err("hanatos2025_adaptation_surface_params is too large".into());
        }
        s
    };

    let md = raw.metadata;
    Ok(Profile {
        name: info.name.unwrap_or_else(|| id.clone()),
        id,
        polarity,
        support,
        stage,
        use_,
        antihalation,
        target_print,
        channels,
        development_times,
        development_time,
        densitometer: info.densitometer,
        log_sensitivity_density_over_min: info.log_sensitivity_density_over_min,
        reference_illuminant,
        viewing_illuminant,
        metadata: Metadata {
            version: md.version.unwrap_or_default(),
            copyright: md.copyright.unwrap_or_default(),
            created: md.created.unwrap_or_default(),
            license: md.license.unwrap_or_default(),
        },
        log_sensitivity,
        channel_density,
        base_density,
        midscale_neutral_density,
        log_exposure,
        density_curves,
        density_curves_layers,
        curves_model: CurvesModel {
            centers,
            amplitudes,
            sigmas,
        },
        window,
        surface,
    })
}

/// An id is upstream's file stem: letters, digits, `_`, `-`, and `.`,
/// not starting with a dot, and short.
fn check_id(id: &str) -> Result<(), String> {
    let ok = !id.is_empty()
        && id.len() <= limits::ID_CHARS
        && !id.starts_with('.')
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.'));
    if ok {
        Ok(())
    } else {
        Err(format!("id {id:?}"))
    }
}

fn finite_vec(what: &str, v: &[Num]) -> Result<Vec<f64>, String> {
    v.iter()
        .map(|x| {
            x.filter(|x| x.is_finite())
                .ok_or_else(|| format!("{what} has a NaN"))
        })
        .collect()
}

fn bands(what: &str, v: &[Num]) -> Result<Box<Spectrum>, String> {
    if v.len() != BANDS {
        return Err(format!("{what}: {} values, {BANDS} wanted", v.len()));
    }
    Ok(Box::new(std::array::from_fn(|i| v[i].unwrap_or(f64::NAN))))
}

fn triple(what: &str, row: &[Num], nan_ok: bool) -> Result<[f64; 3], String> {
    if row.len() != 3 {
        return Err(format!("{what}: a row of {}, 3 wanted", row.len()));
    }
    let mut out = [0.0; 3];
    for (o, v) in out.iter_mut().zip(row) {
        *o = match v {
            Some(x) => *x,
            None if nan_ok => f64::NAN,
            None => return Err(format!("{what} has a NaN")),
        };
    }
    Ok(out)
}

fn bands_with(
    what: &str,
    v: &[Vec<Num>],
    width: Width,
    nan_ok: bool,
) -> Result<Box<[[f64; 3]; BANDS]>, String> {
    if v.len() != BANDS {
        return Err(format!("{what}: {} rows, {BANDS} wanted", v.len()));
    }
    let mut out = Box::new([[0.0; 3]; BANDS]);
    for (o, row) in out.iter_mut().zip(v) {
        *o = width.read(what, row, nan_ok)?;
    }
    Ok(out)
}

/// A rectangular matrix of finite numbers.
fn matrix(what: &str, v: &[Vec<Num>]) -> Result<Vec<Vec<f64>>, String> {
    let cols = v.first().map_or(0, Vec::len);
    if v.is_empty() || cols == 0 || v.iter().any(|r| r.len() != cols) {
        return Err(format!("{what} is not a matrix"));
    }
    v.iter().map(|r| finite_vec(what, r)).collect()
}

impl Error {
    pub(crate) fn io(path: &Path, source: std::io::Error) -> Self {
        Error::Io {
            path: PathBuf::from(path),
            source,
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use serde_json::{Value, json};

    pub(crate) use crate::testing::synthetic_profile;

    fn parse(v: &Value, stem: &str) -> Result<Profile, Error> {
        Profile::from_json(v.to_string().as_bytes(), stem)
    }

    #[test]
    fn a_profile_reads_with_its_nans_and_defaults() {
        let p = parse(&synthetic_profile("test_film", true), "test_film").unwrap();
        assert_eq!(p.id, "test_film");
        assert!(p.is_film() && !p.is_print());
        assert_eq!(p.reference_illuminant, Illuminant::Daylight(5500));
        assert_eq!(p.target_print.as_deref(), Some("test_paper"));
        assert!(p.channel_density[0].iter().all(|v| v.is_nan()));
        assert!(p.base_density[0].is_nan() && p.base_density[1] == 0.1);
        assert_eq!(p.log_exposure.len(), 16);
        assert_eq!(
            p.density_curves_layers.as_ref().unwrap()[3][1],
            [0.4, 0.5, 0.6]
        );
        assert_eq!(p.window, Some([430.0, 30.0, 590.0, 70.0]));
        assert_eq!(p.surface.len(), 3);

        let paper = parse(&synthetic_profile("test_paper", false), "test_paper").unwrap();
        assert!(paper.is_print() && paper.window.is_none() && paper.surface.is_empty());
        assert_eq!(paper.reference_illuminant, Illuminant::TungstenKg3);

        // Upstream's defaults stand in for what a file leaves out.
        let mut v = synthetic_profile("bare", true);
        let info = v["info"].as_object_mut().unwrap();
        for k in [
            "type",
            "use",
            "antihalation",
            "reference_illuminant",
            "viewing_illuminant",
        ] {
            info.remove(k);
        }
        let p = parse(&v, "bare").unwrap();
        assert_eq!(
            (p.polarity, p.use_, p.antihalation),
            (Polarity::Negative, Use::Still, Antihalation::Weak)
        );
        assert_eq!(p.viewing_illuminant, Illuminant::Daylight(5000));
    }

    #[test]
    fn a_broken_profile_is_an_error_naming_its_file() {
        let good = synthetic_profile("f", true);
        let broken = |edit: &dyn Fn(&mut Value)| {
            let mut v = good.clone();
            edit(&mut v);
            let e = parse(&v, "f").unwrap_err();
            assert!(e.to_string().contains("profiles/f.json"), "{e}");
        };
        broken(&|v| v["info"]["stock"] = json!("other"));
        broken(&|v| v["info"]["stock"] = json!("../escape"));
        broken(&|v| v["info"]["type"] = json!("sideways"));
        broken(&|v| v["info"]["reference_illuminant"] = json!("F11"));
        broken(&|v| v["data"]["wavelengths"][3] = json!(396.0));
        broken(&|v| {
            v["data"]["wavelengths"]
                .as_array_mut()
                .unwrap()
                .pop()
                .map(drop)
                .unwrap()
        });
        broken(&|v| {
            for r in v["data"]["log_sensitivity"].as_array_mut().unwrap() {
                r[1] = Value::Null;
            }
        });
        broken(&|v| v["data"]["log_sensitivity"][5] = json!([1.0, 2.0]));
        broken(&|v| v["data"]["log_exposure"][4] = json!(-10.0));
        broken(&|v| v["data"]["log_exposure"][4] = Value::Null);
        broken(&|v| {
            v["data"]["density_curves"]
                .as_array_mut()
                .unwrap()
                .truncate(3)
        });
        broken(&|v| v["data"]["density_curves_layers"][0] = json!([[1, 2, 3]]));
        broken(&|v| v["data"]["density_curves_model"]["sigmas"] = json!([[0.3]]));
        broken(&|v| v["data"]["density_curves_model"]["model_type"] = json!("splines"));
        broken(&|v| v["data"]["density_curves_model"]["model_type"] = json!("sept_norm_cdfs"));
        broken(&|v| v["data"]["development_time"] = json!([4.0, 6.0]));
        broken(&|v| v["data"]["hanatos2025_adaptation_window_params"] = json!([1.0, 2.0]));
        broken(&|v| v["data"] = json!("nothing"));
        let e = Profile::from_json(b"{\"info\": ", "f").unwrap_err();
        assert!(matches!(e, Error::Json { .. }));
    }

    #[test]
    fn a_band_without_sensitivity_and_darktables_model_name_read() {
        let mut v = synthetic_profile("f", true);
        v["data"]["log_sensitivity"][0] = json!([null, null, null]);
        v["data"]["density_curves_model"]["model_type"] = json!("norm_cdfs");
        let p = parse(&v, "f").unwrap();
        assert!(p.log_sensitivity[0].iter().all(|x| x.is_nan()));
        assert_eq!(p.log_sensitivity[1], [-0.01, -1.0, -2.0]);
    }

    use crate::testing::{BwKind, synthetic_bw_profile};

    #[test]
    fn a_black_and_white_family_reads_its_middle_development_widened() {
        let v = synthetic_bw_profile("bw", BwKind::Negative, true);
        let p = parse(&v, "bw").unwrap();
        assert!(p.is_bw() && p.is_film() && !p.is_slide());
        assert_eq!(p.development_times, [4.0, 6.0, 9.0]);
        assert_eq!(p.development_time, Some(6.0));
        // The middle column, on each channel alike.
        let raw = &v["data"]["density_curves"][40];
        let want = raw[1].as_f64().unwrap();
        assert_eq!(p.density_curves[40], [want; 3]);
        let layers = p.density_curves_layers.as_ref().unwrap();
        let want = v["data"]["density_curves_layers"][40][2][1]
            .as_f64()
            .unwrap();
        assert_eq!(layers[40][2], [want; 3]);
        let near = |a: f64, b: f64| (a - b).abs() < 1e-12;
        assert!(near(p.base_density[30], 0.21));
        assert!(p.midscale_neutral_density.iter().all(|x| x.is_nan()));
        assert_eq!(p.window, None);
        assert!(p.surface.is_empty());
        // The model's middle row, three times.
        assert_eq!(p.curves_model.amplitudes.len(), 3);
        assert!(p.curves_model.amplitudes.iter().all(|r| near(r[0], 2.4)));
        // A band past the emulsion's reach has no sensitivity.
        assert!(p.log_sensitivity[0].iter().all(|x| x.is_nan()));
        assert_eq!(p.log_sensitivity[30][0], p.log_sensitivity[30][2]);

        // Another time read: the nearest, the first of a tie.
        let bytes = v.to_string();
        let at = |d| Profile::from_json_at(bytes.as_bytes(), "bw", d).unwrap();
        let p = at(Development::Minutes(8.5));
        assert_eq!(p.development_time, Some(9.0));
        assert!(p.curves_model.amplitudes.iter().all(|r| near(r[0], 2.8)));
        assert!(near(p.base_density[30], 0.22));
        assert_eq!(at(Development::Minutes(5.0)).development_time, Some(4.0));
        assert_eq!(
            at(Development::Minutes(f64::NAN)).development_time,
            Some(6.0)
        );
    }

    #[test]
    fn a_black_and_white_stock_with_one_development_reads_widened() {
        // Written widened already (Tri-X Reversal's shape) or as one
        // column: both read as three alike.
        for kind in [BwKind::Slide, BwKind::Print] {
            let v = synthetic_bw_profile("one", kind, false);
            let p = parse(&v, "one").unwrap();
            assert_eq!(p.development_time, None);
            let d = p.density_curves[20];
            assert!(d[0] == d[1] && d[1] == d[2], "{d:?}");
            assert_eq!(p.curves_model.centers.len(), 3);
            assert!((p.base_density[10] - 0.2).abs() < 1e-12);
        }
        let p = parse(&synthetic_bw_profile("one", BwKind::Slide, false), "one").unwrap();
        assert!(p.is_slide());
    }

    /// Rows of three written apart read as the first, three alike.
    #[test]
    fn a_black_and_white_row_of_three_apart_reads_as_its_first() {
        let mut v = synthetic_bw_profile("one", BwKind::Slide, false);
        v["data"]["density_curves"][20] = json!([1.0, 1.3, 1.6]);
        v["data"]["log_sensitivity"][10] = json!([0.5, -1.0, null]);
        v["data"]["channel_density"][10] = json!([0.3, 0.4, 0.5]);
        let p = parse(&v, "one").unwrap();
        assert_eq!(p.density_curves[20], [1.0; 3]);
        assert_eq!(p.log_sensitivity[10], [0.5; 3]);
        assert_eq!(p.channel_density[10], [0.3; 3]);
        // And a profile so written renders grey.
        let mut pack = crate::testing::synthetic_pack_for_frames();
        pack.profiles.insert(p.id.clone(), p);
        let params = crate::Params {
            scan_film: true,
            ..crate::Params::new()
        };
        let m = crate::Model::new(&pack, "one", "one", &params).unwrap();
        for v in [0.05, 0.18, 0.6] {
            let px = m.render([v, 0.7 * v, 1.2 * v], crate::Path::Exact);
            let spread = px.iter().cloned().fold(f64::MIN, f64::max)
                - px.iter().cloned().fold(f64::MAX, f64::min);
            assert!(spread < 2e-3, "{v}: {px:?}");
        }
    }

    /// The middle development of an even count is the lower of the two
    /// middles, as upstream's `(n - 1) // 2`; minutes pick the nearest,
    /// the first of a tie.
    #[test]
    fn the_middle_of_an_even_family_is_the_lower() {
        assert_eq!(Development::Middle.pick(&[4.0, 6.0, 9.0, 12.0]), 1);
        assert_eq!(Development::Middle.pick(&[4.0, 6.0]), 0);
        assert_eq!(Development::Middle.pick(&[4.0, 6.0, 9.0]), 1);
        assert_eq!(Development::Middle.pick(&[4.0]), 0);
        assert_eq!(Development::Minutes(8.0).pick(&[4.0, 6.0, 9.0, 12.0]), 2);
        assert_eq!(Development::Minutes(5.0).pick(&[4.0, 6.0]), 0);
        assert_eq!(
            Development::Minutes(f64::NAN).pick(&[4.0, 6.0, 9.0, 12.0]),
            1
        );
    }

    #[test]
    fn a_broken_black_and_white_profile_is_an_error() {
        let good = synthetic_bw_profile("bw", BwKind::Negative, true);
        let broken = |edit: &dyn Fn(&mut Value)| {
            let mut v = good.clone();
            edit(&mut v);
            let e = parse(&v, "bw").unwrap_err();
            assert!(e.to_string().contains("profiles/bw.json"), "{e}");
        };
        // A row short of the family, a model row short of it, a family
        // on a color stock, one spectrum for the family.
        broken(&|v| v["data"]["density_curves"][3] = json!([1.0, 2.0]));
        broken(&|v| v["data"]["density_curves_layers"][3][0] = json!([1.0]));
        broken(&|v| {
            v["data"]["density_curves_model"]["centers"]
                .as_array_mut()
                .unwrap()
                .pop()
                .map(drop)
                .unwrap()
        });
        broken(&|v| v["info"]["channel_model"] = json!("color"));
        broken(&|v| v["data"]["base_density"] = json!(vec![0.2; BANDS]));
        broken(&|v| v["data"]["development_time"] = json!(vec![1.0; 17]));
        broken(&|v| v["data"]["development_time"] = json!([4.0, null, 9.0]));
    }

    /// A black and white profile with single-column spectra (one number a
    /// band, not three widened) and four sublayer curves (as Negs writes
    /// its ported B&W stocks) widens `log_sensitivity` as-is, reads a
    /// single-column `1.0` `channel_density` row identically to the
    /// three-column `[1/3, 1/3, 1/3]` layout, honours
    /// `default_development_time`, and folds the extra sublayer into the
    /// third slot.
    #[test]
    fn a_black_and_white_profile_with_one_column_spectra_and_four_sublayers_reads() {
        let base = synthetic_bw_profile("bw4", BwKind::Negative, true);
        let three_col = parse(&base, "bw4").unwrap();
        let mut v = base;
        for row in v["data"]["log_sensitivity"].as_array_mut().unwrap() {
            let first = row[0].clone();
            *row = json!([first]);
        }
        // Single-column total density (the sum of the three thirds, as Negs writes it).
        for row in v["data"]["channel_density"].as_array_mut().unwrap() {
            *row = json!([1.0]);
        }
        // `default_development_time` picks 4.0 min instead of middle (6.0).
        v["data"]["default_development_time"] = json!(4.0);
        let mut want_fold = Vec::new();
        for row in v["data"]["density_curves_layers"].as_array_mut().unwrap() {
            let layers = row.as_array_mut().unwrap();
            let third = layers[2].clone();
            let extra = json!([0.05, 0.1, 0.15]);
            want_fold.push(third[0].as_f64().unwrap() + 0.05);
            layers.push(extra);
        }
        let p = parse(&v, "bw4").unwrap();
        assert!(p.is_bw());
        assert_eq!(p.development_time, Some(4.0));
        assert!(p.log_sensitivity[0].iter().all(|x| x.is_nan()));
        assert_eq!(p.log_sensitivity[30], three_col.log_sensitivity[30]);
        assert_eq!(p.channel_density, three_col.channel_density);
        let layers = p.density_curves_layers.as_ref().unwrap();
        assert!((layers[40][2][0] - want_fold[40]).abs() < 1e-12);
        assert_eq!(layers[40][2], [layers[40][2][0]; 3]);

        // A color profile with four sublayers is still refused.
        let mut color = synthetic_profile("color4", true);
        for row in color["data"]["density_curves_layers"]
            .as_array_mut()
            .unwrap()
        {
            row.as_array_mut().unwrap().push(json!([0.1, 0.1, 0.1]));
        }
        assert!(parse(&color, "color4").is_err());
    }

    #[test]
    fn neutral_filters_look_up_by_print_lamp_and_film() {
        let json = br#"{"paper": {"TH-KG3": {"film": [0.0, 60.5, 50.25], "other": [1, 2, 3]}}}"#;
        let n = NeutralFilters::from_json(json).unwrap();
        assert_eq!(n.len(), 2);
        assert_eq!(n.get("paper", "TH-KG3", "film"), Some([0.0, 60.5, 50.25]));
        assert_eq!(n.get("paper", "TH-KG3", "missing"), None);
        assert_eq!(n.get("paper", "BB3200", "film"), None);
        assert!(NeutralFilters::from_json(br#"{"p": {"l": {"f": [1, 2]}}}"#).is_err());
        assert!(NeutralFilters::from_json(br#"{"p": {"l": {"f": [1, 2, null]}}}"#).is_err());
        assert!(NeutralFilters::from_json(br#"[1, 2, 3]"#).is_err());
    }

    #[test]
    fn couplers_presets_resolve_defaults_cine_and_stock_tiers() {
        // Made-up numbers, not from presets/couplers.toml.
        let toml = br#"
[defaults.color.negative]
gamma_samelayer_rgb = [0.7, 0.7, 0.5]
gamma_interlayer_r_to_gb = [0.6, 0.1]
gamma_interlayer_g_to_rb = [0.5, 0.4]
gamma_interlayer_b_to_rg = [0.1, 0.5]

[defaults.color.negative.cine.daylight]
gamma_samelayer_rgb = [0.85, 0.85, 0.65]

[defaults.color.negative.cine.tungsten]
gamma_samelayer_rgb = [0.9, 0.8, 0.6]

[defaults.color.positive]
gamma_samelayer_rgb = [0.4, 0.4, 0.3]
gamma_interlayer_r_to_gb = [0.3, 0.0]
gamma_interlayer_g_to_rb = [0.2, 0.2]
gamma_interlayer_b_to_rg = [0.0, 0.3]

[defaults.bw.negative]
gamma_samelayer_rgb = [0.5, 0.5, 0.5]

[defaults.bw.positive]
gamma_samelayer_rgb = [0.25, 0.25, 0.25]

[test_film]
gamma_samelayer_rgb = [0.95, 0.9, 0.75]
gamma_interlayer_r_to_gb = [0.8, 0.2]

[neg_clamp]
gamma_samelayer_rgb = [-0.2, 0.3, -0.5]
gamma_interlayer_r_to_gb = [-0.1, 0.2]
"#;
        let presets = CouplersPresets::from_toml(toml).unwrap();

        // 1. Stock override wins over defaults (inheriting unset keys from defaults).
        let stock = parse(&synthetic_profile("test_film", true), "test_film").unwrap();
        let c = presets.for_profile(&stock);
        assert!(c.langmuir);
        assert_eq!(c.samelayer, [0.95, 0.9, 0.75]);
        assert_eq!(c.r_to_gb, [0.8, 0.2]);
        assert_eq!(c.g_to_rb, [0.5, 0.4]);

        // 2. Color negative fallback to [defaults.color.negative].
        let other = parse(&synthetic_profile("other_neg", true), "other_neg").unwrap();
        let c = presets.for_profile(&other);
        assert_eq!(c.samelayer, [0.7, 0.7, 0.5]);

        // 3. Color cine negative picks daylight vs tungsten branch.
        let mut cine_v = synthetic_profile("cine_500t", true);
        cine_v["info"]["use"] = json!("cine");
        cine_v["info"]["reference_illuminant"] = json!("BB3200");
        let cine_t = parse(&cine_v, "cine_500t").unwrap();
        assert_eq!(presets.for_profile(&cine_t).samelayer, [0.9, 0.8, 0.6]);

        let mut cine_d_v = synthetic_profile("cine_250d", true);
        cine_d_v["info"]["use"] = json!("cine");
        cine_d_v["info"]["reference_illuminant"] = json!("D55");
        let cine_d = parse(&cine_d_v, "cine_250d").unwrap();
        assert_eq!(presets.for_profile(&cine_d).samelayer, [0.85, 0.85, 0.65]);

        // 4. Positive (slide) picks [defaults.color.positive].
        let mut slide_v = synthetic_profile("some_slide", true);
        slide_v["info"]["type"] = json!("positive");
        slide_v["info"]["target_print"] = json!(null);
        let slide = parse(&slide_v, "some_slide").unwrap();
        let c = presets.for_profile(&slide);
        assert_eq!(c.samelayer, [0.4, 0.4, 0.3]);
        assert_eq!(c.r_to_gb, [0.3, 0.0]);

        // 5. B&W picks [defaults.bw.*] and zeroes interlayer terms.
        let bw = parse(
            &synthetic_bw_profile("bw_neg", BwKind::Negative, true),
            "bw_neg",
        )
        .unwrap();
        let c = presets.for_profile(&bw);
        assert_eq!(c.samelayer, [0.5, 0.5, 0.5]);
        assert_eq!(c.r_to_gb, [0.0, 0.0]);
        assert_eq!(c.g_to_rb, [0.0, 0.0]);
        assert_eq!(c.b_to_rg, [0.0, 0.0]);

        // 6. Negative gammas clamp to 0 on read.
        let neg_clamp = parse(&synthetic_profile("neg_clamp", true), "neg_clamp").unwrap();
        let c = presets.for_profile(&neg_clamp);
        assert_eq!(c.samelayer, [0.0, 0.3, 0.0]);
        assert_eq!(c.r_to_gb, [0.0, 0.2]);

        // 7. Missing required defaults or malformed TOML are refused.
        assert!(CouplersPresets::from_toml(b"[defaults.color.negative]\n").is_err());
        assert!(CouplersPresets::from_toml(b"[defaults.color.negative\n").is_err());
    }

    #[test]
    fn a_csv_curve_reads_and_refuses_junk() {
        let mut csv = String::from("# a comment\n");
        for i in 0..40 {
            csv.push_str(&format!("{}, {}\n", 300 + 15 * i, 0.5));
        }
        let s = curve_from_csv(csv.as_bytes(), 1.0).unwrap();
        assert!(s.iter().all(|v| (v - 0.5).abs() < 1e-12));
        assert!(curve_from_csv(b"300, 1\n400, x\n", 1.0).is_err());
        assert!(curve_from_csv(b"300, 1, 2\n", 1.0).is_err());
        assert!(curve_from_csv(&[0xff, 0xfe], 1.0).is_err());
    }
}
