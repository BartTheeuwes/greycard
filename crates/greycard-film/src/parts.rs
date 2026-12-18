//! The parts of the model whose building costs time: the film's
//! spectral upsampling table (`Exposing`), the enlarger's table over
//! the film's density (`Enlarger`), the scanner's over the scanned
//! stock's (`Scanner`), the output compressor's chroma table
//! ([`OutputCompressor`]), and the scanner's table with the output's
//! matrix, compression, and encoding folded in (`FoldedScanner`).
//! Each is built from exactly what it reads, named by its key, and
//! shared ([`Arc`]) between models, so a change of a setting rebuilds
//! only the parts that read it: an exposure, a print exposure, or a
//! coupler amount rebuilds none. [`ModelCache`] keeps the last of
//! each. The parts are built only through [`Model`] (and so
//! [`ModelCache`]), whose checks of the settings and the stocks hold
//! every key to what a part can be built from.
//!
//! Ported from spektrafilm (https://github.com/andreavolpato/spektrafilm),
//! `src/spektrafilm/runtime/stages/filming.py` (`_rgb_to_film_raw`),
//! `runtime/stages/printing.py` (`_film_cmy_to_print_log_raw`),
//! `runtime/stages/scanning.py` (`_return_callable_cmy_to_log_xyz`),
//! `runtime/services/filter_enlarger_source.py`,
//! `runtime/services/spectral_lut_compute.py`, `model/develop.py`
//! (`compute_density_spectral`), and `utils/conversions.py`
//! (`density_to_light`), copyright 2026 Andrea Volpato,
//! GPL-3.0-or-later as the project's CITATION.cff states it.

use std::sync::Arc;

use crate::Error;
use crate::bw_print;
use crate::cie;
use crate::color::{self, M3, RgbSpace};
use crate::curves;
use crate::gamut::{Knee, OutputCompress, OutputCompressor};
use crate::lens_filter::{self, LensFilter};
use crate::lut3::Lut3;
use crate::pack::{NEUTRAL_DEFAULT, Pack, Profile};
use crate::pixel::{ENLARGER_LAMP, FILTER_LIMIT, Model, Params};
use crate::spectra::{BANDS, Dichroics, Illuminant, Spectrum};
use crate::upsample::{self, TcTable};

/// What a log is taken of at least, so black is a finite log.
pub(crate) const LOG_EPS: f64 = 1e-10;

/// The largest density, either way, the sums over the bands take: a
/// dye density far past any stock's few units, and the light through
/// it, 10^±200, still finite.
const DENSITY_LIMIT: f64 = 200.0;

/// The film's least density the enlarger's table spans: upstream's
/// grain `density_min`, below zero.
pub(crate) const FILM_DENSITY_MIN: [f64; 3] = [-0.03; 3];

/// The log of a light, at least the floor's; NaN stays NaN.
pub(crate) fn log10_floor(v: f64) -> f64 {
    if v.is_nan() {
        return v;
    }
    (v.max(0.0) + LOG_EPS).log10()
}

pub(crate) fn stock_error(id: &str, why: impl Into<String>) -> Error {
    Error::Stock {
        id: id.to_string(),
        why: why.into(),
    }
}

/// The film `id` in the pack, or why not.
pub(crate) fn film_profile<'a>(pack: &'a Pack, id: &str) -> Result<&'a Profile, Error> {
    let f = pack
        .profile(id)
        .ok_or_else(|| stock_error(id, "not in the pack"))?;
    if !f.is_film() {
        return Err(stock_error(id, "not a film"));
    }
    Ok(f)
}

/// The print stock `id` in the pack, or why not.
pub(crate) fn print_profile<'a>(pack: &'a Pack, id: &str) -> Result<&'a Profile, Error> {
    let p = pack
        .profile(id)
        .ok_or_else(|| stock_error(id, "not in the pack"))?;
    if !p.is_print() {
        return Err(stock_error(id, "not a print stock"));
    }
    Ok(p)
}

/// A stock's spectral sensitivity, linear, NaN read as none.
pub(crate) fn sensitivity(p: &Profile) -> [[f64; 3]; BANDS] {
    std::array::from_fn(|l| {
        std::array::from_fn(|c| {
            let v = 10f64.powf(p.log_sensitivity[l][c]);
            if v.is_finite() { v } else { 0.0 }
        })
    })
}

/// A light through a stock's dyes: per band, the density of each dye
/// and the base, and what the band's light weighs in each of three
/// sums. A band whose data is missing passes no light.
#[derive(Debug, Clone)]
pub(crate) struct Spectral {
    dyes: [[f64; 3]; BANDS],
    base: Spectrum,
    weights: [[f64; 3]; BANDS],
    valid: [bool; BANDS],
}

impl Spectral {
    pub(crate) fn new(profile: &Profile, light: &Spectrum, response: &[[f64; 3]; BANDS]) -> Self {
        let dyes = *profile.channel_density;
        let base = *profile.base_density;
        let valid =
            std::array::from_fn(|l| dyes[l].iter().all(|v| v.is_finite()) && base[l].is_finite());
        let weights = std::array::from_fn(|l| std::array::from_fn(|m| light[l] * response[l][m]));
        Self {
            dyes,
            base,
            weights,
            valid,
        }
    }

    /// The three sums of the light through the dyes at `cmy`:
    /// upstream's `compute_density_spectral`, `density_to_light`, and a
    /// contraction with the response. NaN in gives NaN; a density, and
    /// each band's, is held within [`DENSITY_LIMIT`], so an infinite
    /// one gives a finite light.
    pub(crate) fn sums(&self, cmy: [f64; 3]) -> [f64; 3] {
        if cmy.iter().any(|v| v.is_nan()) {
            return [f64::NAN; 3];
        }
        let cmy = cmy.map(|v| v.clamp(-DENSITY_LIMIT, DENSITY_LIMIT));
        let mut out = [0.0; 3];
        for l in 0..BANDS {
            if !self.valid[l] {
                continue;
            }
            let d = cmy[0] * self.dyes[l][0]
                + cmy[1] * self.dyes[l][1]
                + cmy[2] * self.dyes[l][2]
                + self.base[l];
            let t = 10f64.powf(-d.clamp(-DENSITY_LIMIT, DENSITY_LIMIT));
            if !t.is_finite() {
                continue;
            }
            for m in 0..3 {
                out[m] += t * self.weights[l][m];
            }
        }
        out
    }
}

/// What the film's exposing reads: the film, whether its window is
/// applied, the input knee, and the filter in front of the lens.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ExposingKey {
    pub(crate) film: String,
    pub(crate) window: bool,
    pub(crate) knee: Option<Knee>,
    pub(crate) filter: LensFilter,
}

impl ExposingKey {
    pub(crate) fn of(film: &str, params: &Params) -> Self {
        Self {
            film: film.to_string(),
            window: params.window,
            knee: params.input_compress,
            filter: params.lens_filter,
        }
    }
}

/// The film's exposing: its sensitivity, through its window and the
/// filter in front of the lens, over the chromaticity, the input gamut
/// compression baked in; and its reference light's chromaticity, which
/// the input is adapted to.
#[derive(Debug, Clone)]
pub(crate) struct Exposing {
    pub(crate) tc: TcTable,
    pub(crate) ref_xy: [f64; 2],
}

impl Exposing {
    pub(crate) fn new(pack: &Pack, key: &ExposingKey) -> Result<Self, Error> {
        let f = film_profile(pack, &key.film)?;
        let ref_light = pack.illuminant(f.reference_illuminant)?;
        let ref_xy = upsample::spectrum_xy(&ref_light);
        let mut sens = sensitivity(f);
        if key.window
            && let Some(w) = f.window
        {
            sens = upsample::windowed_sensitivity(&sens, &upsample::window_erf4(w), &ref_light);
        }
        let compress = key.knee.map(|k| (k, ref_xy));
        let tc = TcTable::new(&pack.spectra, &sens, compress);
        let tc = match key.filter.transmission() {
            None => tc,
            // Through the filter, scaled so a neutral grey (which any
            // input space's white adapts to the film's reference
            // light's chromaticity) meters as without it.
            Some(t) => {
                let filtered =
                    TcTable::new(&pack.spectra, &lens_filter::through(&sens, &t), compress);
                let grey = upsample::tri2quad(ref_xy);
                let k = lens_filter::meter_scale(tc.lookup(grey), filtered.lookup(grey));
                filtered.scaled(k)
            }
        };
        Ok(Self { tc, ref_xy })
    }
}

/// What the enlarger reads: the film, the paper, the filters' shifts
/// from the pack's neutral, and the table's size.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct EnlargerKey {
    pub(crate) film: String,
    pub(crate) print: String,
    pub(crate) m_filter_shift: f64,
    pub(crate) y_filter_shift: f64,
    pub(crate) table_size: usize,
}

impl EnlargerKey {
    pub(crate) fn of(film: &str, print: &str, params: &Params) -> Self {
        Self {
            film: film.to_string(),
            print: print.to_string(),
            m_filter_shift: params.m_filter_shift,
            y_filter_shift: params.y_filter_shift,
            table_size: params.table_size,
        }
    }
}

/// The enlarger: the lamp through its filters and the film's dyes,
/// seen by the paper's three layers; and its table of the log of that
/// light over the film's density, from upstream's grain density_min
/// below zero to its curves' top, as upstream's LUT spans it. The
/// mid-grey factor and the print exposure are not in it: the model
/// adds them to its log ([`Model::enlarge`]).
#[derive(Debug, Clone)]
pub(crate) struct Enlarger {
    pub(crate) through_film: Spectral,
    pub(crate) table: Lut3,
}

impl Enlarger {
    pub(crate) fn new(pack: &Pack, key: &EnlargerKey) -> Result<Self, Error> {
        let f = film_profile(pack, &key.film)?;
        let p = print_profile(pack, &key.print)?;
        let lamp = pack.illuminant(Illuminant::TungstenKg3)?;
        let neutral = match pack.neutral_filters.get(&p.id, ENLARGER_LAMP, &f.id) {
            Some(n) => n,
            // A black and white negative on a color paper: our own
            // neutral, where the solve lands.
            None if bw_print::solves(f, p) => {
                bw_print::neutral_filters(pack, f, p, &lamp)?.unwrap_or(NEUTRAL_DEFAULT)
            }
            None => NEUTRAL_DEFAULT,
        };
        let cc = [
            neutral[0],
            neutral[1] + key.m_filter_shift,
            neutral[2] + key.y_filter_shift,
        ];
        // False for NaN.
        if !cc.iter().all(|v| v.abs() <= FILTER_LIMIT) {
            return Err(Error::Params(format!(
                "the enlarger's filters, {cc:?} CC (the pack's neutral plus the shifts), \
                 are not within ±{FILTER_LIMIT}"
            )));
        }
        let light = Dichroics::enlarger().apply_cc(&lamp, cc);
        let through_film = Spectral::new(f, &light, &sensitivity(p));
        let table = Lut3::new(
            key.table_size,
            FILM_DENSITY_MIN,
            curves::nanmax(&f.density_curves),
            |cmy| through_film.sums(cmy).map(log10_floor),
        );
        Ok(Self {
            through_film,
            table,
        })
    }
}

/// What the scanner reads: the stock scanned (the paper, or the film
/// itself), the table's size, and whether the print is a black and
/// white negative's on a color paper, scanned without its chroma
/// ([`crate::bw_print`]).
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ScannerKey {
    pub(crate) stock: String,
    pub(crate) table_size: usize,
    pub(crate) mono: bool,
}

impl ScannerKey {
    /// The key for a color print, or a film scanned; [`ScannerKey::mono`]
    /// says where the print is a black and white negative's.
    pub(crate) fn of(film: &str, print: &str, params: &Params) -> Self {
        Self {
            stock: if params.scan_film { film } else { print }.to_string(),
            table_size: params.table_size,
            mono: false,
        }
    }

    /// This key with the print scanned without its chroma, or not.
    pub(crate) fn mono(self, mono: bool) -> Self {
        Self { mono, ..self }
    }
}

/// The scanner: the stock's viewing light through its dyes, seen by
/// the observer, white's Y at one ([`Scanner::xyz`]); and its table of
/// the log of that XYZ over the stock's density: a paper's over its
/// curves, a film's as the enlarger's table spans it.
#[derive(Debug, Clone)]
pub(crate) struct Scanner {
    scan: Spectral,
    /// The print is a black and white negative's on a color paper:
    /// its chroma dropped ([`crate::bw_print::mono`]).
    mono: bool,
    pub(crate) table: Lut3,
    /// The viewing light's XYZ, Y one: the white the output is
    /// adapted from, and upstream's glare's.
    pub(crate) view_xyz: [f64; 3],
}

impl Scanner {
    pub(crate) fn new(pack: &Pack, key: &ScannerKey) -> Result<Self, Error> {
        let s = pack
            .profile(&key.stock)
            .ok_or_else(|| stock_error(&key.stock, "not in the pack"))?;
        let (min, max) = if s.is_print() {
            (
                curves::nanmin(&s.density_curves),
                curves::nanmax(&s.density_curves),
            )
        } else if s.is_film() {
            (FILM_DENSITY_MIN, curves::nanmax(&s.density_curves))
        } else {
            return Err(stock_error(&key.stock, "neither a film nor a print stock"));
        };
        let (scan, view_xyz) = scan_spectral(pack, s)?;
        let table = Lut3::new(key.table_size, min, max, |cmy| {
            scanned(&scan, key.mono, view_xyz, cmy).map(log10_floor)
        });
        Ok(Self {
            scan,
            mono: key.mono,
            table,
            view_xyz,
        })
    }

    /// The scan's XYZ of a density, white's Y at one: the viewing light
    /// through the dyes; for a black and white negative's print on a
    /// color paper, that light's chromaticity at its Y.
    pub(crate) fn xyz(&self, cmy: [f64; 3]) -> [f64; 3] {
        scanned(&self.scan, self.mono, self.view_xyz, cmy)
    }
}

/// [`Scanner::xyz`] of its parts.
fn scanned(scan: &Spectral, mono: bool, view_xyz: [f64; 3], cmy: [f64; 3]) -> [f64; 3] {
    let xyz = scan.sums(cmy);
    if mono {
        bw_print::mono(xyz, view_xyz)
    } else {
        xyz
    }
}

/// A stock scanned: its viewing light through its dyes seen by the
/// observer, white's Y at one; and that light's XYZ.
pub(crate) fn scan_spectral(pack: &Pack, s: &Profile) -> Result<(Spectral, [f64; 3]), Error> {
    let view = pack.illuminant(s.viewing_illuminant)?;
    let norm: f64 = (0..BANDS).map(|l| view[l] * cie::CMF_1931_2[l][1]).sum();
    let cmf: [[f64; 3]; BANDS] = std::array::from_fn(|l| cie::CMF_1931_2[l].map(|v| v / norm));
    let scan = Spectral::new(s, &view, &cmf);
    let mut view_xyz = [0.0; 3];
    for l in 0..BANDS {
        for (c, v) in view_xyz.iter_mut().enumerate() {
            *v += view[l] * cmf[l][c];
        }
    }
    Ok((scan, view_xyz))
}

/// What the output compressor reads: the output space and the
/// compression.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct OutputKey {
    pub(crate) space: RgbSpace,
    pub(crate) compress: OutputCompress,
}

impl OutputKey {
    pub(crate) fn of(params: &Params) -> Self {
        Self {
            space: params.output,
            compress: params.output_compress,
        }
    }
}

/// What the folded scanner reads: the scanner's key, the output's,
/// and whether the output is encoded.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct FoldedKey {
    pub(crate) scanner: ScannerKey,
    pub(crate) output: OutputKey,
    pub(crate) encode: bool,
}

impl FoldedKey {
    pub(crate) fn of(film: &str, print: &str, params: &Params) -> Self {
        Self {
            scanner: ScannerKey::of(film, print, params),
            output: OutputKey::of(params),
            encode: params.output_encode,
        }
    }

    /// This key with its scanner's [`ScannerKey::mono`].
    pub(crate) fn mono(self, mono: bool) -> Self {
        Self {
            scanner: self.scanner.mono(mono),
            ..self
        }
    }
}

/// The output's matrix from a scanner's viewing light: XYZ to the
/// space's linear RGB, adapted by CAT02 from the light to its white.
pub(crate) fn output_matrix(scanner: &Scanner, space: RgbSpace) -> M3 {
    color::mul(
        &space.from_xyz(),
        &color::adaptation(
            &color::CAT02,
            color::xyz_to_xy(scanner.view_xyz),
            space.white(),
        ),
    )
}

/// The scanner with the rest of the scan folded in: a table over the
/// same density, as finely, of the output (linear RGB to the matrix,
/// compressed, and encoded when asked), so a pixel is one lookup and
/// not a compression. Each node is the unfolded path's own value
/// there, which is the reference it is held to. A linear output is
/// kept in the table through BT.2020's curve, closer to how far apart
/// its values look, and taken back out after the lookup: on the real
/// pack that halves the mean error against keeping it linear, where a
/// cube root's steep foot doubles the largest.
#[derive(Debug, Clone)]
pub(crate) struct FoldedScanner {
    pub(crate) table: Lut3,
    /// Whether the table holds the linear output through BT.2020's
    /// curve, to be taken back out.
    pub(crate) shaped: bool,
}

/// The curve a linear output is kept through in a folded table, and
/// its inverse. greycard-gpu's film.wgsl hard-codes the inverse
/// (`bt2020_decode`); `baked::tests` and greycard-gpu's film test fail
/// if the two drift apart.
pub(crate) fn fold_shape(v: f64) -> f64 {
    RgbSpace::Rec2020.encode(v)
}

pub(crate) fn fold_unshape(v: f64) -> f64 {
    RgbSpace::Rec2020.decode(v)
}

impl FoldedScanner {
    pub(crate) fn new(
        scanner: &Scanner,
        compressor: &OutputCompressor,
        space: RgbSpace,
        encode: bool,
    ) -> Self {
        let m = output_matrix(scanner, space);
        let (min, max) = scanner.table.bounds();
        let shaped = !encode;
        let table = Lut3::new(scanner.table.size(), min, max, |cmy| {
            let xyz = scanner.xyz(cmy).map(|v| 10f64.powf(log10_floor(v)));
            let rgb = compressor.apply(color::mulv(&m, xyz));
            if encode {
                space.encode_rgb(rgb)
            } else {
                rgb.map(fold_shape)
            }
        });
        Self { table, shaped }
    }

    /// The scan's output at a density.
    pub(crate) fn eval(&self, cmy: [f64; 3]) -> [f64; 3] {
        let v = self.table.eval(cmy);
        if self.shaped { v.map(fold_unshape) } else { v }
    }
}

/// How many times a [`ModelCache`] has built each part.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Builds {
    pub exposing: usize,
    pub enlarger: usize,
    pub scanner: usize,
    pub output: usize,
    pub folded: usize,
}

/// The last-built of each part, by key.
#[derive(Debug, Default, Clone)]
pub(crate) struct Slots {
    pub(crate) exposing: Option<(ExposingKey, Arc<Exposing>)>,
    pub(crate) enlarger: Option<(EnlargerKey, Arc<Enlarger>)>,
    pub(crate) scanner: Option<(ScannerKey, Arc<Scanner>)>,
    pub(crate) output: Option<(OutputKey, Arc<OutputCompressor>)>,
    pub(crate) folded: Option<(FoldedKey, Arc<FoldedScanner>)>,
    pub(crate) builds: Builds,
}

/// The part in `slot` when its key is `key`, else built and kept
/// there, `count` counting the build.
pub(crate) fn cached<K: PartialEq, T>(
    slot: &mut Option<(K, Arc<T>)>,
    count: &mut usize,
    key: K,
    build: impl FnOnce(&K) -> Result<T, Error>,
) -> Result<Arc<T>, Error> {
    if let Some((k, v)) = slot
        && *k == key
    {
        return Ok(Arc::clone(v));
    }
    let v = Arc::new(build(&key)?);
    *count += 1;
    *slot = Some((key, Arc::clone(&v)));
    Ok(v)
}

/// Models of one pack, each part kept from the last model that built
/// it and reused while its key holds. A clone shares the parts (each
/// an [`Arc`]): a caller that keeps one behind a lock takes a clone
/// out, builds on it with the lock let go, and puts it back.
#[derive(Debug, Clone)]
pub struct ModelCache {
    pack: Arc<Pack>,
    slots: Slots,
}

impl ModelCache {
    pub fn new(pack: Arc<Pack>) -> Self {
        Self {
            pack,
            slots: Slots::default(),
        }
    }

    pub fn pack(&self) -> &Pack {
        &self.pack
    }

    /// The model of `film` on `print` under `params`, as
    /// [`Model::new`] builds it, from the parts kept where they serve.
    pub fn model(&mut self, film: &str, print: &str, params: &Params) -> Result<Model, Error> {
        Model::build(&self.pack, film, print, params, &mut self.slots)
    }

    /// The parts built so far.
    pub fn builds(&self) -> Builds {
        self.slots.builds
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gamut::OutputSpace;
    use crate::pixel::MAX_TABLE_SIZE;
    use crate::pixel::tests::synthetic_pack;
    use std::path::PathBuf;
    use std::time::Instant;

    #[test]
    fn a_cache_refuses_what_a_part_cannot_be_built_from() {
        // The parts are reached only through the model's checks: a
        // table size a table cannot take, or a stock with a channel
        // of only NaN, is an error from the cache, never a panic or
        // an allocation of n³.
        let mut cache = ModelCache::new(Arc::new(synthetic_pack()));
        for table_size in [0, 1, MAX_TABLE_SIZE + 1, 1 << 20, usize::MAX] {
            let p = Params {
                table_size,
                ..Params::new()
            };
            assert!(
                matches!(
                    cache.model("test_film", "test_paper", &p),
                    Err(Error::Params(_))
                ),
                "{table_size}"
            );
        }
        // The settings are checked before any part is built.
        assert_eq!(cache.builds(), Builds::default());
        // The film's curves are checked before its exposing is built;
        // the paper's after it, before the enlarger.
        let film_built = Builds {
            exposing: 1,
            ..Builds::default()
        };
        for (stock, scan_film, built) in [
            ("test_paper", false, film_built),
            ("test_film", true, Builds::default()),
        ] {
            let mut pack = synthetic_pack();
            pack.profiles
                .get_mut(stock)
                .unwrap()
                .density_curves
                .fill([f64::NAN; 3]);
            let p = Params {
                scan_film,
                ..Params::new()
            };
            let mut cache = ModelCache::new(Arc::new(pack));
            assert!(
                matches!(
                    cache.model("test_film", "test_paper", &p),
                    Err(Error::Stock { .. })
                ),
                "{stock}"
            );
            assert_eq!(cache.builds(), built, "{stock}");
        }
    }

    #[test]
    #[ignore = "needs GREYCARD_FILM_DATA; a timing, so run it in release"]
    fn build_time_per_part() {
        let pack = match std::env::var_os(crate::DATA_ENV) {
            Some(d) => Pack::open(&PathBuf::from(d)).unwrap(),
            None => panic!("{} names no pack directory", crate::DATA_ENV),
        };
        let (film, print) = ("kodak_portra_400", "kodak_portra_endura");
        let time = |what: &str, f: &mut dyn FnMut()| {
            let t = Instant::now();
            f();
            eprintln!("{what:44} {:>8.1} ms", t.elapsed().as_secs_f64() * 1e3);
        };
        let p = Params::new();
        time("exposing (spectral upsampling table)", &mut || {
            Exposing::new(&pack, &ExposingKey::of(film, &p)).unwrap();
        });
        for n in [33, 49] {
            let p = Params {
                table_size: n,
                ..Params::new()
            };
            time(&format!("enlarger, {n}³"), &mut || {
                Enlarger::new(&pack, &EnlargerKey::of(film, print, &p)).unwrap();
            });
            time(&format!("scanner, {n}³"), &mut || {
                Scanner::new(&pack, &ScannerKey::of(film, print, &p)).unwrap();
            });
        }
        for space in [OutputSpace::Cam16Ucs, OutputSpace::Oklch] {
            let p = Params {
                output_compress: OutputCompress {
                    space,
                    ..OutputCompress::default()
                },
                ..Params::new()
            };
            let k = OutputKey::of(&p);
            let mut compressor = None;
            time(&format!("output compressor, {space:?}"), &mut || {
                compressor = Some(OutputCompressor::new(k.compress, k.space));
            });
            let scanner = Scanner::new(&pack, &ScannerKey::of(film, print, &p)).unwrap();
            time(&format!("folded scanner, 33³, {space:?}"), &mut || {
                FoldedScanner::new(&scanner, compressor.as_ref().unwrap(), p.output, false);
            });
        }
        time("the whole model", &mut || {
            Model::new(&pack, film, print, &p).unwrap();
        });
        let mut cache = ModelCache::new(Arc::new(pack.clone()));
        cache.model(film, print, &p).unwrap();
        time("the model again, exposure changed, cached", &mut || {
            cache
                .model(
                    film,
                    print,
                    &Params {
                        exposure_ev: 0.7,
                        print_exposure: 1.2,
                        ..Params::new()
                    },
                )
                .unwrap();
        });
    }
}
