//! The model per pixel, without its spatial and random parts: a scene
//! color exposed on the film, the film developed with its couplers,
//! printed by an enlarger on paper, the paper developed, and the print
//! scanned under its viewing light into an output RGB, gamut
//! compressed.
//!
//! Each stage is its own pure function, and the five values between
//! them are upstream's taps: the film's log exposure, its CMY density,
//! the print's log exposure, its CMY density, and the output. Where
//! upstream puts a spatial pass inside a stage, the stage is split
//! there: the couplers' correction is computed apart from its use (the
//! diffusion blurs it between), and the scan is its XYZ, then the
//! output matrix (the glare is added before it), the compression, and
//! the encoding (the scanner's blur comes before that). The enlarger
//! and the scanner run exact, a sum over the 81 bands, or from 3D
//! tables over CMY density with PCHIP ([`Path`]). The stages run per
//! pixel in f64, the reference, or over f32 pixel buffers.
//!
//! The parts that cost the build are in [`crate::parts`], shared and
//! cached by what each reads.
//!
//! Ported from spektrafilm (https://github.com/andreavolpato/spektrafilm),
//! `src/spektrafilm/runtime/stages/filming.py` (`expose`, `develop`,
//! `_compute_density_spectral_midgray_to_balance_print`,
//! `_simple_rgb_to_density_spectral`), `runtime/stages/printing.py`
//! (`expose`, `develop`, `_compute_exposure_factor_midgray`,
//! `_exposure_factor`), `runtime/stages/scanning.py` (`_density_to_rgb`,
//! `_apply_cctf_encoding`), `runtime/params_schema.py` and
//! `runtime/params_builder.py` (the defaults), copyright 2026 Andrea
//! Volpato, GPL-3.0-or-later as the project's CITATION.cff states it.

use std::sync::Arc;

use crate::Error;
use crate::color::{self, M3, RgbSpace};
use crate::curves::{self, Couplers, Curves, FilmDevelop};
use crate::gamut::{self, OutputCompress, OutputCompressor};
use crate::pack::Profile;
use crate::parts::{
    self, Enlarger, EnlargerKey, Exposing, ExposingKey, FoldedKey, FoldedScanner, LOG_EPS,
    OutputKey, Scanner, ScannerKey, Slots, log10_floor,
};
use crate::upsample;

/// The lamp upstream's enlarger uses, by its label in the neutral
/// filter table.
pub const ENLARGER_LAMP: &str = "TH-KG3";

/// The mid grey the print is balanced on.
pub const MID_GREY: f64 = 0.184;

/// The most points per axis a baked table takes: 65³ cells of three
/// channels, with their slopes and bounds, are about 40 MB, and 33
/// already meets the exact sums to a hundredth of a ΔE.
pub const MAX_TABLE_SIZE: usize = 65;

/// The largest scene value, either way, the film takes: an infinity
/// (a blown pixel) is taken as this. It lies 26 decades past the top
/// of every shipped profile's log exposure axis (+4 around mid grey's
/// 0), so a pixel held here sits on its curves' held ends at any
/// exposure compensation within ±[`EXPOSURE_EV_LIMIT`], and its
/// X + Y + Z, a matrix away, is still finite.
pub const SCENE_LIMIT: f64 = 1e30;

/// The most exposure compensation, either way, the model takes: the
/// range [`SCENE_LIMIT`]'s margin is drawn for. (The gain itself
/// overflows only past 1023 EV, where it meets a black pixel's zero as
/// a NaN.)
pub const EXPOSURE_EV_LIMIT: f64 = 80.0;

/// The largest value, either way, in Kodak CC, of each filter the
/// enlarger dials: the pack's neutral for the film and paper plus the
/// shift in [`Params`]. A density of ten, far past any enlarger's dial;
/// far past it the lamp's light through the filters is nothing or
/// infinite, and the enlarger's table fills with NaN.
pub const FILTER_LIMIT: f64 = 1000.0;

/// The settings of the per-pixel model, upstream's names in the docs.
#[derive(Debug, Clone, PartialEq)]
pub struct Params {
    /// `io.input_color_space`, linear.
    pub input: RgbSpace,
    /// `io.output_color_space`, linear before [`Params::output_encode`].
    pub output: RgbSpace,
    /// `io.output_cctf_encoding`: the output space's own transfer
    /// function, as upstream applies it, [`RgbSpace::encode_rgb`].
    pub output_encode: bool,
    /// `camera.exposure_compensation_ev`, within ±[`EXPOSURE_EV_LIMIT`].
    pub exposure_ev: f64,
    /// A colored filter in front of the lens, greycard's own
    /// ([`crate::lens_filter`]): none by default.
    pub lens_filter: crate::LensFilter,
    /// `film_render.density_curve_gamma`.
    pub density_curve_gamma: f64,
    /// `film_render.dir_couplers.active`: the film's DIR couplers, with
    /// the gammas upstream gives the film.
    pub couplers: bool,
    /// `film_render.dir_couplers.amount`.
    pub coupler_amount: f64,
    /// `settings.apply_hanatos2025_adaptation_window`.
    pub window: bool,
    /// `io.input_gamut_compress`: the knee, or None for off.
    pub input_compress: Option<gamut::Knee>,
    /// `io.output_gamut_compress`.
    pub output_compress: OutputCompress,
    /// `enlarger.print_exposure`.
    pub print_exposure: f64,
    /// `enlarger.print_exposure_compensation`: the print follows the
    /// film's exposure compensation, so it does not brighten the print.
    pub print_exposure_compensation: bool,
    /// `enlarger.normalize_print_exposure`: mid grey on the film
    /// exposes the paper at one.
    pub normalize_print_exposure: bool,
    /// `enlarger.y_filter_shift` and `m_filter_shift`, Kodak CC: added
    /// to the pack's neutral filters, each sum within ±[`FILTER_LIMIT`].
    pub y_filter_shift: f64,
    pub m_filter_shift: f64,
    /// `io.scan_film`: scan the film itself, no print.
    pub scan_film: bool,
    /// The baked tables' points per axis, 2 to [`MAX_TABLE_SIZE`].
    pub table_size: usize,
    /// Bake the scanner's table with the output's matrix, compression,
    /// and encoding folded in, for [`Path::Folded`].
    pub fold_output: bool,
}

impl Params {
    /// greycard's: linear Rec.2020 in and out, the film's exposure
    /// brightening the print, otherwise upstream's defaults.
    pub fn new() -> Self {
        Self {
            input: RgbSpace::Rec2020,
            output: RgbSpace::Rec2020,
            output_encode: false,
            exposure_ev: 0.0,
            lens_filter: crate::LensFilter::None,
            density_curve_gamma: 1.0,
            couplers: true,
            coupler_amount: 1.0,
            window: true,
            input_compress: Some(gamut::INPUT_KNEE),
            output_compress: OutputCompress::default(),
            print_exposure: 1.0,
            print_exposure_compensation: false,
            normalize_print_exposure: true,
            y_filter_shift: 0.0,
            m_filter_shift: 0.0,
            scan_film: false,
            table_size: 33,
            fold_output: true,
        }
    }

    /// Upstream's own defaults as its tests digest them: ProPhoto in,
    /// sRGB out, encoded, the print exposure compensated.
    pub fn upstream() -> Self {
        Self {
            input: RgbSpace::ProPhoto,
            output: RgbSpace::Srgb,
            output_encode: true,
            print_exposure_compensation: true,
            ..Self::new()
        }
    }
}

impl Default for Params {
    fn default() -> Self {
        Self::new()
    }
}

/// How the enlarger and the scanner are computed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Path {
    /// The sum over the bands, per pixel: the reference.
    Exact,
    /// The baked 3D tables.
    Table,
    /// The baked tables, the scanner's with the rest of the scan folded
    /// in: no compression per pixel. Its reference is [`Path::Table`],
    /// which it is where the model was built without the fold
    /// ([`Params::fold_output`]), and for every stage but the scan.
    /// Nothing can go between the scan's XYZ and its output on this
    /// path, so a glare there wants [`Path::Table`].
    Folded,
}

/// The values between the stages.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Taps {
    /// The film's log10 exposure, per layer.
    pub log_e_film: [f64; 3],
    /// The film's density above its base, CMY.
    pub cmy_film: [f64; 3],
    /// The paper's log10 exposure; NaN when the film is scanned.
    pub log_e_print: [f64; 3],
    /// The paper's density, CMY; NaN when the film is scanned.
    pub cmy_print: [f64; 3],
    /// The output.
    pub rgb_out: [f64; 3],
}

/// The print half: the enlarger, the mid-grey factor and the print
/// exposure that scale its light, and the paper's development.
#[derive(Debug, Clone)]
struct Print {
    enlarger: Arc<Enlarger>,
    factor: f64,
    /// log10 of the factor, added to the enlarger table's log.
    log_factor: f64,
    print_exposure: f64,
    curves: Curves,
}

/// One film, printed (or scanned) and scanned, under one set of
/// [`Params`].
#[derive(Debug, Clone)]
pub struct Model {
    exposing: Arc<Exposing>,
    input: M3,
    gain: f64,
    develop: FilmDevelop,
    print: Option<Print>,
    scanner: Arc<Scanner>,
    out_matrix: M3,
    compressor: Arc<OutputCompressor>,
    /// The output space, when its transfer function is applied.
    encode: Option<RgbSpace>,
    folded: Option<Arc<FoldedScanner>>,
}

/// A scene color as the film takes it: a NaN in any channel makes the
/// whole pixel black; and each channel held within [`SCENE_LIMIT`], so
/// a blown pixel exposes the film to its maximum rather than to a NaN
/// read as black.
///
/// Upstream reaches black too, not by design: a NaN anywhere makes the
/// pixel's XYZ NaN, `_rgb_to_tc_b`'s `nan_to_num` takes its summed
/// brightness to zero, and the table lookup at the NaN chromaticity is
/// undefined (numba casts the NaN to an index); whatever it gives,
/// `FilmingStage.expose` takes `np.fmax(raw, 0)` before the log, which
/// turns a NaN into zero. We take the pixel as black up front, so no
/// NaN reaches a lookup or, ahead of that `fmax`, a spatial pass.
pub fn scene_entry(rgb: [f64; 3]) -> [f64; 3] {
    if rgb.iter().any(|v| v.is_nan()) {
        return [0.0; 3];
    }
    rgb.map(|v| v.clamp(-SCENE_LIMIT, SCENE_LIMIT))
}

/// A stock's curves must keep two numbers a channel once their NaNs
/// are left out.
fn check_curves(p: &Profile) -> Result<(), Error> {
    if Curves::new(&p.log_exposure, &p.density_curves, 1.0).min_points() < 2 {
        return Err(parts::stock_error(
            &p.id,
            "a density curve has under two numbers in a channel",
        ));
    }
    Ok(())
}

/// The settings must be numbers the model can take.
fn check_params(p: &Params) -> Result<(), Error> {
    let bad = |what: &str| Err(Error::Params(what.to_string()));
    let knee_ok = |k: gamut::Knee| k.0.is_finite() && k.1 > k.0 && k.1.is_finite() && k.2 > 0.0;
    // False for NaN.
    let within = |v: f64, limit: f64| v.abs() <= limit;
    if !within(p.exposure_ev, EXPOSURE_EV_LIMIT) {
        return Err(Error::Params(format!(
            "exposure_ev is not a number within ±{EXPOSURE_EV_LIMIT}"
        )));
    }
    if !(p.density_curve_gamma > 0.0 && p.density_curve_gamma.is_finite()) {
        return bad("density_curve_gamma is not a positive number");
    }
    if !p.coupler_amount.is_finite() {
        return bad("coupler_amount is not a number");
    }
    if !(p.print_exposure > 0.0 && p.print_exposure.is_finite()) {
        return bad("print_exposure is not a positive number");
    }
    // Each shift is held, with the neutral it is added to, where the
    // enlarger dials it (`Enlarger::new`); here, twice the limit, as
    // no neutral within it could bring the sum back.
    if !within(p.y_filter_shift, 2.0 * FILTER_LIMIT)
        || !within(p.m_filter_shift, 2.0 * FILTER_LIMIT)
    {
        return Err(Error::Params(format!(
            "a filter shift is not a number within ±{}",
            2.0 * FILTER_LIMIT
        )));
    }
    if p.input_compress.is_some_and(|k| !knee_ok(k)) {
        return bad("input_compress is not a knee");
    }
    if !(2..=MAX_TABLE_SIZE).contains(&p.table_size) {
        return bad("table_size is not 2 to 65");
    }
    let oc = p.output_compress;
    if !knee_ok(oc.knee) || oc.lightness.is_some_and(|k| !knee_ok(k)) {
        return bad("output_compress is not a knee");
    }
    Ok(())
}

impl Model {
    /// The model of `film` printed on `print` from `pack`, or `film`
    /// scanned when `params.scan_film`, when `print` is not read. A
    /// stock that is not one, or one whose light the pack does not
    /// carry, is an error. Every part is built afresh: a
    /// [`parts::ModelCache`] keeps them between models.
    pub fn new(
        pack: &crate::Pack,
        film: &str,
        print: &str,
        params: &Params,
    ) -> Result<Self, Error> {
        Self::build(pack, film, print, params, &mut Slots::default())
    }

    pub(crate) fn build(
        pack: &crate::Pack,
        film: &str,
        print: &str,
        params: &Params,
        slots: &mut Slots,
    ) -> Result<Self, Error> {
        check_params(params)?;
        let f = parts::film_profile(pack, film)?;
        check_curves(f)?;
        let exposing = parts::cached(
            &mut slots.exposing,
            &mut slots.builds.exposing,
            ExposingKey::of(film, params),
            |k| Exposing::new(pack, k),
        )?;
        let input = upsample::input_matrix(params.input, exposing.ref_xy);
        let couplers = params.couplers.then(|| Couplers {
            amount: params.coupler_amount,
            ..Couplers::for_profile(f)
        });
        let develop = FilmDevelop::new(
            &f.log_exposure,
            &f.density_curves,
            params.density_curve_gamma,
            couplers.as_ref(),
            f.polarity,
        );

        let printing = if params.scan_film {
            None
        } else {
            let p = parts::print_profile(pack, print)?;
            check_curves(p)?;
            let enlarger = parts::cached(
                &mut slots.enlarger,
                &mut slots.builds.enlarger,
                EnlargerKey::of(film, print, params),
                |k| Enlarger::new(pack, k),
            )?;
            let factor = print_factor(&exposing, f, &enlarger, params);
            let print_curves =
                curves::curves_from_model(&p.curves_model, &p.log_exposure, p.polarity);
            let curves = Curves::new(&p.log_exposure, &print_curves, 1.0);
            if curves.min_points() < 2 {
                return Err(parts::stock_error(
                    &p.id,
                    "its curves' model has under two numbers in a channel",
                ));
            }
            Some(Print {
                enlarger,
                factor,
                log_factor: factor.log10(),
                print_exposure: params.print_exposure,
                curves,
            })
        };

        // A black and white negative's print on a color paper is
        // scanned without its chroma ([`crate::bw_print`]).
        let mono = !params.scan_film
            && parts::print_profile(pack, print).is_ok_and(|p| crate::bw_print::solves(f, p));
        let scanner = parts::cached(
            &mut slots.scanner,
            &mut slots.builds.scanner,
            ScannerKey::of(film, print, params).mono(mono),
            |k| Scanner::new(pack, k),
        )?;
        let out_matrix = parts::output_matrix(&scanner, params.output);
        let compressor = parts::cached(
            &mut slots.output,
            &mut slots.builds.output,
            OutputKey::of(params),
            |k| Ok(OutputCompressor::new(k.compress, k.space)),
        )?;
        let folded = if params.fold_output {
            Some(parts::cached(
                &mut slots.folded,
                &mut slots.builds.folded,
                FoldedKey::of(film, print, params).mono(mono),
                |k| {
                    Ok(FoldedScanner::new(
                        &scanner,
                        &compressor,
                        k.output.space,
                        k.encode,
                    ))
                },
            )?)
        } else {
            None
        };
        Ok(Self {
            exposing,
            input,
            gain: 2f64.powf(params.exposure_ev),
            develop,
            print: printing,
            scanner,
            out_matrix,
            compressor,
            encode: params.output_encode.then_some(params.output),
            folded,
        })
    }

    /// Filming: the film's log10 exposure to a scene color. The color
    /// is taken in by [`scene_entry`] first: a NaN anywhere as a black
    /// pixel, an infinity as [`SCENE_LIMIT`].
    pub fn expose(&self, rgb: [f64; 3]) -> [f64; 3] {
        log_exposure(self.expose_raw(rgb))
    }

    /// The film's linear exposure to a scene color, before the log:
    /// where upstream's halation and scatter act. [`log_exposure`] of
    /// it is [`Model::expose`].
    pub fn expose_raw(&self, rgb: [f64; 3]) -> [f64; 3] {
        upsample::rgb_to_raw(&self.exposing.tc, &self.input, scene_entry(rgb))
            .map(|v| v * self.gain)
    }

    /// Developing the film: its density above the base, CMY. The
    /// couplers' correction and the development after it, one after
    /// the other.
    pub fn develop(&self, log_e: [f64; 3]) -> [f64; 3] {
        self.develop.develop(log_e)
    }

    /// The couplers' inhibition of the film's log exposure, per layer
    /// (zero without couplers): where upstream's diffusion blurs it.
    pub fn coupler_correction(&self, log_e: [f64; 3]) -> [f64; 3] {
        self.develop.correction(log_e)
    }

    /// The film's density at a log exposure less a coupler correction.
    pub fn develop_corrected(&self, log_e: [f64; 3], correction: [f64; 3]) -> [f64; 3] {
        self.develop.develop_corrected(log_e, correction)
    }

    /// Printing: the paper's log10 exposure to the enlarger's light
    /// through the film at `cmy`. NaN when the film is scanned. Exact,
    /// upstream's sum times the mid-grey factor; from the table, its
    /// log plus the factor's, which differs from that only where the
    /// light is near the floor's 1e-10. The print exposure after
    /// either.
    pub fn enlarge(&self, cmy: [f64; 3], path: Path) -> [f64; 3] {
        let Some(p) = &self.print else {
            return [f64::NAN; 3];
        };
        let log = match path {
            Path::Exact => p
                .enlarger
                .through_film
                .sums(cmy)
                .map(|v| log10_floor(v * p.factor)),
            Path::Table | Path::Folded => p.enlarger.table.eval(cmy).map(|l| l + p.log_factor),
        };
        log.map(|l| log10_floor(10f64.powf(l) * p.print_exposure))
    }

    /// Developing the paper: its density, CMY. NaN when the film is
    /// scanned.
    pub fn develop_print(&self, log_e: [f64; 3]) -> [f64; 3] {
        match &self.print {
            Some(p) => p.curves.density(log_e),
            None => [f64::NAN; 3],
        }
    }

    /// The scan's XYZ of a density, white's Y at one.
    pub fn scan_xyz(&self, cmy: [f64; 3], path: Path) -> [f64; 3] {
        let log = match path {
            Path::Exact => self.scanner.xyz(cmy).map(log10_floor),
            Path::Table | Path::Folded => self.scanner.table.eval(cmy),
        };
        log.map(|l| 10f64.powf(l))
    }

    /// The viewing light's XYZ, white's Y at one: what upstream's glare
    /// adds a little of to the scan's XYZ.
    pub fn view_xyz(&self) -> [f64; 3] {
        self.scanner.view_xyz
    }

    /// The scan's XYZ to the output space's linear RGB, adapted by
    /// CAT02 from the viewing light to the space's white.
    pub fn xyz_to_output(&self, xyz: [f64; 3]) -> [f64; 3] {
        color::mulv(&self.out_matrix, xyz)
    }

    /// The output gamut compression of a linear output RGB.
    pub fn compress(&self, rgb: [f64; 3]) -> [f64; 3] {
        self.compressor.apply(rgb)
    }

    /// The output space's transfer function, when the settings ask for
    /// it, as upstream applies it ([`RgbSpace::encode_rgb`]); else the
    /// linear RGB as it is.
    pub fn encode(&self, rgb: [f64; 3]) -> [f64; 3] {
        match self.encode {
            Some(space) => space.encode_rgb(rgb),
            None => rgb,
        }
    }

    /// Scanning: the output color of a print's (or the film's) density:
    /// its XYZ, to the output, compressed, and encoded.
    pub fn scan(&self, cmy: [f64; 3], path: Path) -> [f64; 3] {
        if path == Path::Folded
            && let Some(f) = &self.folded
        {
            return f.eval(cmy);
        }
        self.encode(self.compress(self.xyz_to_output(self.scan_xyz(cmy, path))))
    }

    /// Every stage of a scene color.
    pub fn taps(&self, rgb: [f64; 3], path: Path) -> Taps {
        let log_e_film = self.expose(rgb);
        let cmy_film = self.develop(log_e_film);
        let (log_e_print, cmy_print, rgb_out) = if self.print.is_some() {
            let le = self.enlarge(cmy_film, path);
            let d = self.develop_print(le);
            (le, d, self.scan(d, path))
        } else {
            ([f64::NAN; 3], [f64::NAN; 3], self.scan(cmy_film, path))
        };
        Taps {
            log_e_film,
            cmy_film,
            log_e_print,
            cmy_print,
            rgb_out,
        }
    }

    /// A scene color's output.
    pub fn render(&self, rgb: [f64; 3], path: Path) -> [f64; 3] {
        self.taps(rgb, path).rgb_out
    }

    /// What [`Model::render`] reads on [`Path::Folded`], laid out for a
    /// twin elsewhere (the GPU's); None when the model was built without
    /// the fold ([`Params::fold_output`]).
    pub fn baked(&self) -> Option<crate::baked::Baked> {
        let folded = self.folded.as_ref()?;
        Some(crate::baked::Baked {
            tc_side: self.exposing.tc.side,
            tc: self.exposing.tc.data.clone(),
            input: self.input,
            gain: self.gain,
            develop: self.develop.baked(),
            print: self.print.as_ref().map(|p| crate::baked::Print {
                enlarger: p.enlarger.table.baked(),
                log_factor: p.log_factor,
                print_exposure: p.print_exposure,
                curves: p.curves.clone(),
            }),
            scan: folded.table.baked(),
            scan_shaped: folded.shaped,
        })
    }

    /// Whether the output's transfer function is applied.
    pub fn encodes(&self) -> bool {
        self.encode.is_some()
    }

    /// Whether the folded scanner is built, for [`Path::Folded`].
    pub fn is_folded(&self) -> bool {
        self.folded.is_some()
    }

    /// Whether the film is printed (or scanned itself).
    pub fn is_printed(&self) -> bool {
        self.print.is_some()
    }

    /// The paper exposure factor mid grey sets; None when scanned.
    pub fn print_factor(&self) -> Option<f64> {
        self.print.as_ref().map(|p| p.factor)
    }

    /// This model with the print exposure times `k` (a printed film)
    /// or the film's exposure times `k` (a film scanned), nothing
    /// rebuilt: what [`crate::exposure::match_grey`] searches over.
    pub(crate) fn scaled_by(&self, k: f64) -> Model {
        let mut m = self.clone();
        match &mut m.print {
            Some(p) => p.print_exposure *= k,
            None => m.gain *= k,
        }
        m
    }
}

/// A film's log10 exposure from its linear exposure: upstream's
/// `np.log10(np.fmax(raw, 0) + 1e-10)`.
pub fn log_exposure(raw: [f64; 3]) -> [f64; 3] {
    raw.map(log10_floor)
}

/// The stages over pixel buffers: f32, three values a pixel, rows as
/// the caller lays them out, each pixel computed by its stage above in
/// f64 and stored back. In place, so a spatial pass can run on the
/// buffer between any two; each pixel is its own, so the caller may
/// split a buffer across threads as it likes. A trailing part of a
/// pixel is left as it is.
impl Model {
    /// [`Model::expose`]: scene RGB to the film's log exposure.
    pub fn expose_pixels(&self, px: &mut [f32]) {
        map_pixels(px, |v| self.expose(v));
    }

    /// [`Model::coupler_correction`]: of each film log exposure in
    /// `log_e`, into `out`, pixel for pixel as far as both go.
    pub fn coupler_correction_pixels(&self, log_e: &[f32], out: &mut [f32]) {
        for (l, o) in log_e
            .as_chunks::<3>()
            .0
            .iter()
            .zip(out.as_chunks_mut::<3>().0)
        {
            *o = narrow(self.coupler_correction(widen(l)));
        }
    }

    /// [`Model::develop_corrected`]: film log exposure to density, in
    /// place, less the correction pixel for pixel; pixels past the
    /// correction's end are developed as by [`Model::develop`].
    pub fn develop_corrected_pixels(&self, px: &mut [f32], correction: &[f32]) {
        let mut corr = correction.as_chunks::<3>().0.iter();
        for p in px.as_chunks_mut::<3>().0 {
            let l = widen(p);
            *p = narrow(match corr.next() {
                Some(c) => self.develop_corrected(l, widen(c)),
                None => self.develop(l),
            });
        }
    }

    /// [`Model::develop`]: film log exposure to density.
    pub fn develop_pixels(&self, px: &mut [f32]) {
        map_pixels(px, |v| self.develop(v));
    }

    /// [`Model::enlarge`]: film density to the paper's log exposure.
    pub fn enlarge_pixels(&self, px: &mut [f32], path: Path) {
        map_pixels(px, |v| self.enlarge(v, path));
    }

    /// [`Model::develop_print`]: the paper's log exposure to density.
    pub fn develop_print_pixels(&self, px: &mut [f32]) {
        map_pixels(px, |v| self.develop_print(v));
    }

    /// [`Model::scan_xyz`]: density to the scan's XYZ.
    pub fn scan_xyz_pixels(&self, px: &mut [f32], path: Path) {
        map_pixels(px, |v| self.scan_xyz(v, path));
    }

    /// [`Model::xyz_to_output`]: XYZ to linear output RGB.
    pub fn xyz_to_output_pixels(&self, px: &mut [f32]) {
        map_pixels(px, |v| self.xyz_to_output(v));
    }

    /// [`Model::compress`]: the output's gamut compression.
    pub fn compress_pixels(&self, px: &mut [f32]) {
        map_pixels(px, |v| self.compress(v));
    }

    /// [`Model::encode`]: the output's transfer function.
    pub fn encode_pixels(&self, px: &mut [f32]) {
        map_pixels(px, |v| self.encode(v));
    }

    /// [`Model::scan`]: density to the output.
    pub fn scan_pixels(&self, px: &mut [f32], path: Path) {
        map_pixels(px, |v| self.scan(v, path));
    }

    /// [`Model::render`]: scene RGB to the output.
    pub fn render_pixels(&self, px: &mut [f32], path: Path) {
        map_pixels(px, |v| self.render(v, path));
    }
}

fn widen(p: &[f32; 3]) -> [f64; 3] {
    p.map(f64::from)
}

fn narrow(v: [f64; 3]) -> [f32; 3] {
    v.map(|v| v as f32)
}

fn map_pixels(px: &mut [f32], f: impl Fn([f64; 3]) -> [f64; 3]) {
    for p in px.as_chunks_mut::<3>().0 {
        *p = narrow(f(widen(p)));
    }
}

/// The factor that exposes the paper at one where the film's mid grey
/// (an sRGB grey, as upstream exposes it, on the plain curves without
/// couplers) is printed, rebalanced for the film's exposure when the
/// print follows it.
fn print_factor(exposing: &Exposing, film: &Profile, enlarger: &Enlarger, params: &Params) -> f64 {
    let srgb = upsample::input_matrix(RgbSpace::Srgb, exposing.ref_xy);
    let plain = Curves::new(
        &film.log_exposure,
        &film.density_curves,
        params.density_curve_gamma,
    );
    let factor_at = |grey: f64| {
        let raw = upsample::rgb_to_raw(&exposing.tc, &srgb, [grey; 3]);
        let d = plain.density(raw.map(|v| (v + LOG_EPS).log10()));
        let r = enlarger.through_film.sums(d).map(|v| v.max(1e-10));
        1.0 / ((r[0].ln() + r[1].ln() + r[2].ln()) / 3.0).exp()
    };
    let mid = factor_at(MID_GREY);
    let comp = if params.print_exposure_compensation {
        factor_at(MID_GREY * 2f64.powf(params.exposure_ev))
    } else {
        1.0
    };
    match (
        params.print_exposure_compensation,
        params.normalize_print_exposure,
    ) {
        (true, false) => comp / mid,
        (true, true) => comp,
        (false, true) => mid,
        (false, false) => 1.0,
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::pack::Pack;
    use crate::pack::{NEUTRAL_DEFAULT, NeutralFilters};
    use crate::spectra::Illuminant;

    pub(crate) use crate::testing::synthetic_pack;

    fn model(params: &Params) -> Model {
        Model::new(&synthetic_pack(), "test_film", "test_paper", params).unwrap()
    }

    #[test]
    fn exposure_is_linear_in_the_scene_and_doubles_by_a_stop() {
        let m = model(&Params::new());
        let a = m.expose([0.1; 3]);
        let b = m.expose([0.2; 3]);
        // To the floor's 1e-10, which the log adds.
        for c in 0..3 {
            assert!((b[c] - a[c] - 2f64.log10()).abs() < 1e-9);
        }
        let up = model(&Params {
            exposure_ev: 1.0,
            ..Params::new()
        });
        let c = up.expose([0.1; 3]);
        for k in 0..3 {
            assert!((c[k] - b[k]).abs() < 1e-12);
        }
        // Black is the floor's log.
        assert_eq!(m.expose([0.0; 3]), [-10.0; 3]);
    }

    #[test]
    fn mid_grey_exposes_the_paper_at_one() {
        // Normalized, the film's mid grey (an sRGB grey, here any grey
        // as the table is flat) exposes the paper's three layers at a
        // geometric mean of one: log exposures summing to zero.
        let m = model(&Params::new());
        let le = m.expose([MID_GREY; 3]);
        // The factor is found on the plain curves without couplers.
        let srgb = upsample::input_matrix(
            RgbSpace::Srgb,
            upsample::spectrum_xy(
                &synthetic_pack()
                    .illuminant(Illuminant::Daylight(5500))
                    .unwrap(),
            ),
        );
        let raw = upsample::rgb_to_raw(&m.exposing.tc, &srgb, [MID_GREY; 3]);
        let p = m.print.as_ref().unwrap();
        let film = &synthetic_pack().profiles["test_film"];
        let plain = Curves::new(&film.log_exposure, &film.density_curves, 1.0);
        let d = plain.density(raw.map(|v| (v + LOG_EPS).log10()));
        let r = p
            .enlarger
            .through_film
            .sums(d)
            .map(|v| (v * p.factor).log10());
        assert!((r[0] + r[1] + r[2]).abs() < 1e-9, "{r:?}");
        assert!(le.iter().all(|v| v.is_finite()));
    }

    #[test]
    fn print_exposure_compensation_holds_mid_grey_against_the_films_exposure() {
        // Compensated, the enlarger is rebalanced on the film's mid grey
        // as a stop more exposed, so a stop on the film barely moves the
        // print's mid grey (only the film's curve between the two
        // densities does); uncompensated, the stop brightens it.
        let base = Params::new();
        let comp = Params {
            print_exposure_compensation: true,
            ..base.clone()
        };
        let render = |p: &Params, ev: f64| {
            model(&Params {
                exposure_ev: ev,
                ..p.clone()
            })
            .render([MID_GREY; 3], Path::Exact)[1]
        };
        let held = (render(&comp, 1.0) - render(&comp, 0.0)).abs();
        let moved = render(&base, 1.0) - render(&base, 0.0);
        assert!(moved > 0.015, "{moved}");
        assert!(held < moved / 4.0, "{held} {moved}");
    }

    #[test]
    fn a_print_is_brighter_with_more_light_and_monotone_in_grey() {
        let m = model(&Params::new());
        let mut last = -1.0;
        for i in 1..40 {
            let g = 0.005 * 1.2f64.powi(i);
            let rgb = m.render([g; 3], Path::Exact);
            assert!(rgb[1] > last, "{g}: {rgb:?}");
            assert!(
                rgb.iter().all(|v| (-1e-3..=1.0 + 1e-3).contains(v)),
                "{g}: {rgb:?}"
            );
            last = rgb[1];
        }
    }

    #[test]
    fn the_tables_follow_the_exact_sums() {
        let m = model(&Params::new());
        for g in [0.01, 0.05, 0.18, 0.5, 1.0, 2.0] {
            let t = m.taps([g; 3], Path::Exact);
            let enl = m.enlarge(t.cmy_film, Path::Table);
            let scn = m.scan_xyz(t.cmy_print, Path::Table);
            let scn_exact = m.scan_xyz(t.cmy_print, Path::Exact);
            for c in 0..3 {
                assert!(
                    (enl[c] - t.log_e_print[c]).abs() < 2e-3,
                    "{g}: {enl:?} {:?}",
                    t.log_e_print
                );
                assert!(
                    (scn[c] - scn_exact[c]).abs() < 2e-3 * scn_exact[c].max(1e-3),
                    "{g}"
                );
            }
        }
    }

    #[test]
    fn a_scanned_film_has_no_print_taps() {
        let m = model(&Params {
            scan_film: true,
            ..Params::new()
        });
        assert!(!m.is_printed());
        let t = m.taps([0.18; 3], Path::Exact);
        assert!(t.log_e_print.iter().all(|v| v.is_nan()));
        assert!(t.rgb_out.iter().all(|v| v.is_finite()));
    }

    #[test]
    fn missing_stocks_and_lights_are_errors() {
        let pack = synthetic_pack();
        let p = Params::new();
        assert!(matches!(
            Model::new(&pack, "nope", "test_paper", &p),
            Err(Error::Stock { .. })
        ));
        assert!(matches!(
            Model::new(&pack, "test_paper", "test_paper", &p),
            Err(Error::Stock { .. })
        ));
        assert!(matches!(
            Model::new(&pack, "test_film", "test_film", &p),
            Err(Error::Stock { .. })
        ));
        let mut tungsten = pack.clone();
        tungsten
            .profiles
            .get_mut("test_film")
            .unwrap()
            .reference_illuminant = Illuminant::Incandescent;
        assert!(matches!(
            Model::new(&tungsten, "test_film", "test_paper", &p),
            Err(Error::IlluminantData(_))
        ));
        let mut cine = pack.clone();
        cine.profiles
            .get_mut("test_paper")
            .unwrap()
            .viewing_illuminant = Illuminant::Kinoton75P;
        assert!(matches!(
            Model::new(&cine, "test_film", "test_paper", &p),
            Err(Error::IlluminantData(_))
        ));
    }

    /// The awkward numbers every stage is given.
    const AWKWARD: [f64; 6] = [
        f64::NAN,
        f64::INFINITY,
        f64::NEG_INFINITY,
        -1.0,
        f64::MAX,
        -f64::MAX,
    ];

    #[test]
    fn every_stage_is_total() {
        // Each stage, given NaN, an infinity, a negative, or the largest
        // float in one channel or all three, answers without a panic:
        // NaN carries through every stage after the entry (as
        // `np.interp` carries it), the entry reads a NaN anywhere as a
        // black pixel (`scene_entry`), and anything else is a number.
        for scan_film in [false, true] {
            let m = model(&Params {
                scan_film,
                ..Params::new()
            });
            for v in AWKWARD {
                for x in [[v; 3], [v, 0.5, 0.5], [0.5, 0.5, v]] {
                    let nan = v.is_nan();
                    let e = m.expose(x);
                    assert!(!e.iter().any(|v| v.is_nan()), "{x:?}: {e:?}");
                    let d = m.develop(x);
                    assert_eq!(d.iter().any(|v| v.is_nan()), nan, "{x:?}: {d:?}");
                    assert!(nan || d.iter().all(|v| v.is_finite()), "{x:?}: {d:?}");
                    for path in [Path::Exact, Path::Table] {
                        if scan_film {
                            assert!(m.enlarge(x, path).iter().all(|v| v.is_nan()));
                            assert!(m.develop_print(x).iter().all(|v| v.is_nan()));
                        } else {
                            let le = m.enlarge(x, path);
                            assert_eq!(le.iter().all(|v| v.is_nan()), nan, "{x:?}: {le:?}");
                            assert!(nan || le.iter().all(|v| v.is_finite()), "{x:?}: {le:?}");
                            let pd = m.develop_print(x);
                            assert_eq!(pd.iter().any(|v| v.is_nan()), nan, "{x:?}: {pd:?}");
                            assert!(nan || pd.iter().all(|v| v.is_finite()), "{x:?}: {pd:?}");
                        }
                        let xyz = m.scan_xyz(x, path);
                        assert_eq!(xyz.iter().all(|v| v.is_nan()), nan, "{x:?}: {xyz:?}");
                        assert!(nan || xyz.iter().all(|v| v.is_finite()), "{x:?}: {xyz:?}");
                        let out = m.scan(x, path);
                        assert_eq!(out.iter().all(|v| v.is_nan()), nan, "{x:?}: {out:?}");
                        let _ = m.render(x, path);
                    }
                }
            }
            // NaN on the way in is black: no light on the film.
            assert_eq!(m.expose([f64::NAN, 0.5, 0.5]), m.expose([0.0; 3]));
        }
    }

    /// The synthetic pack with three slides beside its film: two that
    /// upstream gives their own coupler gammas, and one that takes the
    /// positives' own.
    pub(crate) fn pack_with_slides() -> Pack {
        let mut pack = synthetic_pack();
        let base = pack.profiles["test_film"].clone();
        for id in ["fujifilm_velvia_100", "fujifilm_provia_100f", "test_slide"] {
            let mut p = base.clone();
            p.id = id.to_string();
            p.polarity = crate::pack::Polarity::Positive;
            p.density_curves = p
                .log_exposure
                .iter()
                .map(|&x| std::array::from_fn(|_| 0.1 + 3.0 * curves::norm_cdf(-x / 1.2)))
                .collect();
            pack.profiles.insert(id.to_string(), p);
        }
        pack
    }

    /// The largest spread between a color's three channels.
    pub(crate) fn spread(v: [f64; 3]) -> f64 {
        v.iter().fold(f64::MIN, |a, b| a.max(*b)) - v.iter().fold(f64::MAX, |a, b| a.min(*b))
    }

    /// A black and white film sees every color as a grey and prints it
    /// as one, on every path: printed on a black and white print film,
    /// and a reversal film scanned. (Per pixel, a full coupler matrix
    /// would keep it grey too: the curves before couplers undo it on a
    /// grey. Its spread is where it shows, `frame`'s test.)
    #[test]
    fn black_and_white_renders_neutral_on_every_path() {
        let pack = crate::testing::synthetic_pack_bw();
        let mut colors = Vec::new();
        for r in [0.0, 0.02, 0.18, 0.9, 4.0] {
            for g in [0.0, 0.05, 0.5, 2.0] {
                for b in [0.01, 0.3, 1.5] {
                    colors.push([r, g, b]);
                }
            }
        }
        for (film, scan) in [("test_bw", false), ("test_bw_slide", true)] {
            let params = Params {
                scan_film: scan,
                ..Params::new()
            };
            let m = Model::new(&pack, film, "test_bw_print", &params).unwrap();
            let mut worst = [0.0f64; 3];
            for (k, path) in [Path::Exact, Path::Table, Path::Folded]
                .into_iter()
                .enumerate()
            {
                for &c in &colors {
                    let t = m.taps(c, path);
                    assert_eq!(spread(t.log_e_film), 0.0, "{film} {c:?}");
                    assert_eq!(spread(t.cmy_film), 0.0, "{film} {c:?}");
                    if !scan {
                        assert!(spread(t.cmy_print) < 1e-12, "{film} {c:?} {t:?}");
                    }
                    worst[k] = worst[k].max(spread(t.rgb_out));
                }
            }
            assert!(worst.iter().all(|w| *w < 1e-6), "{film}: {worst:?}");
            // And it is a picture: grey rises with the light.
            let dark = m.render([0.02; 3], Path::Exact)[1];
            let light = m.render([0.5; 3], Path::Exact)[1];
            assert!(light > 2.0 * dark && dark > 0.0, "{film}: {dark} {light}");
        }
    }

    #[test]
    fn a_slide_renders_with_its_own_coupler_gammas() {
        use crate::pack::Polarity;
        let pack = pack_with_slides();
        let params = Params {
            scan_film: true,
            ..Params::new()
        };
        let mut renders = Vec::new();
        for id in ["fujifilm_velvia_100", "fujifilm_provia_100f", "test_slide"] {
            let m = Model::new(&pack, id, "", &params).unwrap();
            let p = &pack.profiles[id];
            let want = FilmDevelop::new(
                &p.log_exposure,
                &p.density_curves,
                1.0,
                Some(&Couplers::for_film(id, Polarity::Positive)),
                Polarity::Positive,
            );
            for le in [[-1.0; 3], [0.3, -0.2, 0.0], [1.5, 0.5, -0.5]] {
                assert_eq!(m.develop(le), want.develop(le), "{id} {le:?}");
            }
            // More light, a thinner slide, a brighter scan.
            let dark = m.taps([0.02; 3], Path::Exact);
            let light = m.taps([0.5; 3], Path::Exact);
            assert!(light.cmy_film[1] < dark.cmy_film[1], "{id}");
            assert!(light.rgb_out[1] > dark.rgb_out[1], "{id}");
            renders.push(m.render([0.4, 0.1, 0.05], Path::Exact));
        }
        // The three sets of gammas render a saturated color three ways.
        assert!(renders[0] != renders[1] && renders[1] != renders[2] && renders[0] != renders[2]);
    }

    #[test]
    fn a_scanned_film_is_its_dyes_under_its_light() {
        // Scanned with no compression, a film at no density above its
        // base is the base's flat 0.05 over the viewing light, which the
        // output's white stands for: a grey of 10^-0.05 to rounding. A
        // cyan density darkens red the most (its band here is at 685 nm,
        // where the eye sees little, so not by much), a yellow blue.
        let m = model(&Params {
            scan_film: true,
            output_compress: OutputCompress {
                space: gamut::OutputSpace::Off,
                ..OutputCompress::default()
            },
            ..Params::new()
        });
        let base = m.scan([0.0; 3], Path::Exact);
        for v in base {
            assert!((v - 10f64.powf(-0.05)).abs() < 1e-9, "{base:?}");
        }
        let cyan = m.scan([1.0, 0.0, 0.0], Path::Exact);
        assert!(
            cyan[0] < cyan[1] - 0.05 && cyan[0] < cyan[2] - 0.05,
            "{cyan:?}"
        );
        let yellow = m.scan([0.0, 0.0, 1.0], Path::Exact);
        assert!(
            yellow[2] < 0.5 * yellow[0] && yellow[2] < 0.5 * yellow[1],
            "{yellow:?}"
        );
        // A scanned negative is a negative: more light, a darker scan.
        let dark = m.render([0.02; 3], Path::Exact);
        let light = m.render([0.5; 3], Path::Exact);
        assert!(light[1] < dark[1], "{dark:?} {light:?}");
    }

    #[test]
    fn the_split_stages_are_the_whole() {
        // The couplers' correction then the development after it is the
        // development; the scan's four steps are the scan.
        for scan_film in [false, true] {
            let m = model(&Params {
                scan_film,
                output_encode: true,
                ..Params::new()
            });
            for le in [[-1.0; 3], [0.3, -0.2, 0.0], [1.5, 0.5, -0.5]] {
                let c = m.coupler_correction(le);
                assert!(c.iter().any(|v| *v != 0.0));
                assert_eq!(m.develop_corrected(le, c), m.develop(le));
            }
            for cmy in [[0.0; 3], [0.4, 1.0, 0.2], [2.0, 1.5, 1.0]] {
                for path in [Path::Exact, Path::Table] {
                    let xyz = m.scan_xyz(cmy, path);
                    let rgb = m.encode(m.compress(m.xyz_to_output(xyz)));
                    assert_eq!(rgb, m.scan(cmy, path));
                }
            }
            // The output matrix takes the viewing light to white.
            let w = m.xyz_to_output(m.view_xyz());
            for v in w {
                assert!((v - 1.0).abs() < 1e-12, "{w:?}");
            }
        }
        // Without couplers there is no correction, and a correction
        // given is not read.
        let plain = model(&Params {
            couplers: false,
            ..Params::new()
        });
        assert_eq!(plain.coupler_correction([0.5; 3]), [0.0; 3]);
        assert_eq!(
            plain.develop_corrected([0.5; 3], [9.0; 3]),
            plain.develop([0.5; 3])
        );
    }

    #[test]
    fn the_pixel_buffers_are_the_stages_in_f32() {
        // Each buffer stage is its f64 stage per pixel, rounded to f32
        // once at the end; a trailing part of a pixel is left alone.
        let m = model(&Params::new());
        let scene: Vec<f32> = vec![0.01, 0.02, 0.03, 0.18, 0.18, 0.18, 0.9, 0.2, 0.05, 7.0];
        let mut px = scene.clone();
        m.render_pixels(&mut px, Path::Table);
        for (k, p) in scene.as_chunks::<3>().0.iter().enumerate() {
            let want = narrow(m.render(widen(p), Path::Table));
            assert_eq!(&px[3 * k..3 * k + 3], &want, "{k}");
        }
        assert_eq!(px[9], 7.0);
        // The stages one buffer pass after another, with the couplers'
        // correction apart, meet the per-pixel taps to f32's rounding at
        // each step.
        let mut le = scene[..9].to_vec();
        m.expose_pixels(&mut le);
        let mut corr = vec![0.0; 9];
        m.coupler_correction_pixels(&le, &mut corr);
        let mut d = le.clone();
        m.develop_corrected_pixels(&mut d, &corr);
        let mut whole = le.clone();
        m.develop_pixels(&mut whole);
        let mut out = d.clone();
        m.enlarge_pixels(&mut out, Path::Exact);
        m.develop_print_pixels(&mut out);
        m.scan_xyz_pixels(&mut out, Path::Exact);
        m.xyz_to_output_pixels(&mut out);
        m.compress_pixels(&mut out);
        m.encode_pixels(&mut out);
        for (k, p) in scene[..9].as_chunks::<3>().0.iter().enumerate() {
            let t = m.taps(widen(p), Path::Exact);
            for c in 0..3 {
                let i = 3 * k + c;
                assert_eq!(le[i], t.log_e_film[c] as f32);
                assert!((d[i] as f64 - t.cmy_film[c]).abs() < 1e-5, "{k}");
                assert!((whole[i] - d[i]).abs() < 1e-5, "{k}");
                assert!((out[i] as f64 - t.rgb_out[c]).abs() < 1e-4, "{k}");
            }
        }
    }

    #[test]
    fn a_cache_rebuilds_only_the_parts_a_change_reads() {
        use crate::parts::{Builds, ModelCache};
        let mut cache = ModelCache::new(std::sync::Arc::new(synthetic_pack()));
        let base = Params::new();
        let m = cache.model("test_film", "test_paper", &base).unwrap();
        let b = |exposing, enlarger, scanner, output, folded| Builds {
            exposing,
            enlarger,
            scanner,
            output,
            folded,
        };
        assert_eq!(cache.builds(), b(1, 1, 1, 1, 1));
        // A model from the cache is the model built afresh.
        let fresh = Model::new(cache.pack(), "test_film", "test_paper", &base).unwrap();
        for g in [0.01, 0.18, 0.9] {
            for path in [Path::Exact, Path::Table, Path::Folded] {
                assert_eq!(m.taps([g; 3], path), fresh.taps([g; 3], path));
            }
        }
        // The exposure, the print exposure and its compensation, the
        // couplers, the gamma, and the input space rebuild nothing.
        for p in [
            Params {
                exposure_ev: 1.5,
                print_exposure_compensation: true,
                ..base.clone()
            },
            Params {
                print_exposure: 0.7,
                ..base.clone()
            },
            Params {
                coupler_amount: 0.4,
                density_curve_gamma: 1.2,
                ..base.clone()
            },
            Params {
                input: color::RgbSpace::ProPhoto,
                ..base.clone()
            },
        ] {
            let m = cache.model("test_film", "test_paper", &p).unwrap();
            assert_eq!(cache.builds(), b(1, 1, 1, 1, 1), "{p:?}");
            let fresh = Model::new(cache.pack(), "test_film", "test_paper", &p).unwrap();
            assert_eq!(
                m.taps([0.3; 3], Path::Folded),
                fresh.taps([0.3; 3], Path::Folded)
            );
        }
        // Each change after the first, on top of the ones before it,
        // rebuilds what reads it: the input knee the exposing; a filter
        // shift the enlarger; the output space the compressor and the
        // fold; the table size the enlarger, the scanner, and the fold;
        // scanning the film the scanner and the fold; the encoding the
        // fold; and not folding nothing.
        let mut p = base.clone();
        type Change = fn(&mut Params);
        let steps: [(Change, Builds); 7] = [
            (|p| p.input_compress = None, b(2, 1, 1, 1, 1)),
            (
                |p| {
                    p.input_compress = Params::new().input_compress;
                    p.y_filter_shift = 5.0
                },
                b(3, 2, 1, 1, 1),
            ),
            (|p| p.output = color::RgbSpace::Srgb, b(3, 2, 1, 2, 2)),
            (|p| p.table_size = 17, b(3, 3, 2, 2, 3)),
            (|p| p.scan_film = true, b(3, 3, 3, 2, 4)),
            (|p| p.output_encode = true, b(3, 3, 3, 2, 5)),
            (|p| p.fold_output = false, b(3, 3, 3, 2, 5)),
        ];
        for (change, want) in steps {
            change(&mut p);
            cache.model("test_film", "test_paper", &p).unwrap();
            assert_eq!(cache.builds(), want, "{p:?}");
        }
    }

    #[test]
    fn the_folded_scan_follows_the_unfolded_one() {
        // Folded, the scan is one lookup, close to the unfolded path's
        // compression per pixel, encoded or linear (kept through a curve
        // in the table), compressed or not. Without the fold, the folded
        // path is the table's.
        for (encode, space) in [
            (false, gamut::OutputSpace::Cam16Ucs),
            (true, gamut::OutputSpace::Oklch),
            (false, gamut::OutputSpace::Off),
        ] {
            for scan_film in [false, true] {
                let p = Params {
                    output_encode: encode,
                    output_compress: OutputCompress {
                        space,
                        ..OutputCompress::default()
                    },
                    scan_film,
                    table_size: 17,
                    ..Params::new()
                };
                let m = model(&p);
                for g in [0.003, 0.02, 0.18, 0.7, 3.0] {
                    let a = m.render([g, g * 0.8, g * 0.5], Path::Table);
                    let b = m.render([g, g * 0.8, g * 0.5], Path::Folded);
                    for c in 0..3 {
                        assert!(
                            (a[c] - b[c]).abs() < 2e-3,
                            "{encode} {space:?} {scan_film} {g}: {a:?} {b:?}"
                        );
                    }
                }
                let f = model(&Params {
                    fold_output: false,
                    ..p
                });
                assert_eq!(
                    f.render([0.3; 3], Path::Folded),
                    f.render([0.3; 3], Path::Table)
                );
            }
        }
    }

    /// Encoded as upstream encodes it: through the space's two rounded
    /// matrices before its curve ([`RgbSpace::encode_rgb`]), which for
    /// sRGB is not the curve alone.
    #[test]
    fn the_output_is_encoded_with_its_own_spaces_curve() {
        for output in [RgbSpace::Srgb, RgbSpace::ProPhoto, RgbSpace::Rec2020] {
            let linear = model(&Params {
                output,
                ..Params::new()
            });
            let encoded = model(&Params {
                output,
                output_encode: true,
                ..Params::new()
            });
            for g in [0.02, 0.18, 0.7] {
                let lin = linear.render([g; 3], Path::Exact);
                let b = encoded.render([g; 3], Path::Exact);
                assert_eq!(output.encode_rgb(lin), b, "{output:?} {g}");
                if output == RgbSpace::Srgb {
                    let curve = lin.map(|v| output.encode(v));
                    assert!((b[1] - curve[1]).abs() > 1e-6, "{output:?} {g}");
                }
            }
        }
    }

    #[test]
    fn the_table_sizes_at_the_ends_build() {
        for table_size in [2, MAX_TABLE_SIZE] {
            let m = model(&Params {
                table_size,
                ..Params::new()
            });
            let out = m.render([0.18; 3], Path::Table);
            assert!(out.iter().all(|v| v.is_finite()), "{table_size}: {out:?}");
        }
    }

    #[test]
    fn a_blown_pixel_is_the_films_most_exposure_not_black() {
        // An infinity in one channel used to meet a zero in the matrix
        // or the chromaticity as a NaN and render black. Taken in as the
        // scene limit, it exposes the film to the top of its curves.
        let m = model(&Params::new());
        let black = m.render([0.0; 3], Path::Exact);
        for x in [
            [f64::INFINITY, 0.0, 0.0],
            [0.0, f64::INFINITY, 0.0],
            [f64::INFINITY; 3],
            [f64::MAX, 0.2, 0.2],
        ] {
            let held = x.map(|v| v.min(SCENE_LIMIT));
            assert_eq!(m.taps(x, Path::Exact), m.taps(held, Path::Exact), "{x:?}");
            let le = m.expose(x);
            assert!(le.iter().all(|v| v.is_finite()), "{x:?}: {le:?}");
            let out = m.render(x, Path::Exact);
            assert!(
                out[0] + out[1] + out[2] > black[0] + black[1] + black[2] + 0.5,
                "{x:?}: {out:?}"
            );
        }
        // A white infinity develops the film to its curves' top.
        let top = curves::nanmax(&curves::normalized(
            &synthetic_pack().profiles["test_film"].density_curves,
        ));
        let d = m.develop(m.expose([f64::INFINITY; 3]));
        for c in 0..3 {
            assert!((d[c] - top[c]).abs() < 0.05, "{d:?} {top:?}");
        }
        // Finite scene values below the limit are taken as they are.
        assert_eq!(scene_entry([0.5, -0.1, 1e9]), [0.5, -0.1, 1e9]);
        assert_eq!(
            scene_entry([0.3, f64::NEG_INFINITY, f64::INFINITY]),
            [0.3, -SCENE_LIMIT, SCENE_LIMIT]
        );
    }

    #[test]
    fn a_nan_anywhere_makes_the_pixel_black() {
        // One NaN channel blacks out the pixel, not only itself, as
        // upstream's per-pixel path ends up doing (see `scene_entry`).
        let m = model(&Params::new());
        let black = m.taps([0.0; 3], Path::Exact);
        for x in [
            [f64::NAN, 0.5, 0.5],
            [0.5, f64::NAN, 2.0],
            [0.5, 0.5, f64::NAN],
            [f64::NAN, f64::INFINITY, 0.0],
            [f64::NAN; 3],
        ] {
            assert_eq!(scene_entry(x), [0.0; 3], "{x:?}");
            assert_eq!(m.taps(x, Path::Exact), black, "{x:?}");
        }
    }

    #[test]
    fn a_pack_with_nan_in_its_curves_builds_or_refuses() {
        // A NaN in the curves (a `null` in the file) is a point left
        // out: the model builds and renders as without the point.
        let mut pack = synthetic_pack();
        for name in ["test_film", "test_paper"] {
            let p = pack.profiles.get_mut(name).unwrap();
            p.density_curves[0][0] = f64::NAN;
            p.density_curves[40][1] = f64::NAN;
        }
        let m = Model::new(&pack, "test_film", "test_paper", &Params::new()).unwrap();
        for g in [0.0, 0.01, 0.18, 1.0] {
            let t = m.taps([g; 3], Path::Exact);
            assert!(t.rgb_out.iter().all(|v| v.is_finite()), "{g}: {t:?}");
        }
        // A channel with under two numbers left is refused.
        let mut empty = synthetic_pack();
        for row in &mut empty.profiles.get_mut("test_film").unwrap().density_curves[1..] {
            row[2] = f64::NAN;
        }
        assert!(matches!(
            Model::new(&empty, "test_film", "test_paper", &Params::new()),
            Err(Error::Stock { .. })
        ));
        let mut paper = synthetic_pack();
        for row in &mut paper.profiles.get_mut("test_paper").unwrap().density_curves {
            row[0] = f64::NAN;
        }
        assert!(matches!(
            Model::new(&paper, "test_film", "test_paper", &Params::new()),
            Err(Error::Stock { .. })
        ));
    }

    #[test]
    fn settings_that_are_not_numbers_are_refused() {
        let pack = synthetic_pack();
        let bad = [
            Params {
                exposure_ev: f64::NAN,
                ..Params::new()
            },
            Params {
                density_curve_gamma: 0.0,
                ..Params::new()
            },
            Params {
                density_curve_gamma: f64::INFINITY,
                ..Params::new()
            },
            Params {
                coupler_amount: f64::NAN,
                ..Params::new()
            },
            Params {
                print_exposure: -1.0,
                ..Params::new()
            },
            Params {
                y_filter_shift: f64::INFINITY,
                ..Params::new()
            },
            Params {
                exposure_ev: EXPOSURE_EV_LIMIT + 0.01,
                ..Params::new()
            },
            Params {
                exposure_ev: -1e300,
                ..Params::new()
            },
            Params {
                m_filter_shift: -FILTER_LIMIT - NEUTRAL_DEFAULT[1] - 1.0,
                ..Params::new()
            },
            Params {
                y_filter_shift: FILTER_LIMIT,
                m_filter_shift: -FILTER_LIMIT,
                ..Params::new()
            },
            Params {
                y_filter_shift: 1e6,
                ..Params::new()
            },
            Params {
                input_compress: Some((0.0, f64::NAN, 6.0)),
                ..Params::new()
            },
            Params {
                table_size: 1,
                ..Params::new()
            },
            Params {
                table_size: MAX_TABLE_SIZE + 1,
                ..Params::new()
            },
            Params {
                table_size: usize::MAX,
                ..Params::new()
            },
        ];
        for p in bad {
            assert!(
                matches!(
                    Model::new(&pack, "test_film", "test_paper", &p),
                    Err(Error::Params(_))
                ),
                "{p:?}"
            );
        }
    }

    #[test]
    fn black_never_renders_nan_at_the_limits() {
        // A black pixel's zero times an infinite gain was a NaN. At the
        // limits of the exposure and the filters every pixel, black
        // above all, renders finite on every path.
        let pack = synthetic_pack();
        let px = [
            [0.0; 3],
            [f64::NAN; 3],
            [0.18; 3],
            [SCENE_LIMIT; 3],
            [-SCENE_LIMIT; 3],
            [f64::INFINITY, 0.0, 0.0],
        ];
        let mut cases = Vec::new();
        for ev in [-EXPOSURE_EV_LIMIT, EXPOSURE_EV_LIMIT] {
            for compensated in [false, true] {
                cases.push(Params {
                    exposure_ev: ev,
                    print_exposure_compensation: compensated,
                    ..Params::new()
                });
            }
        }
        // The filters the enlarger dials at the limits, the same sign
        // and mixed: the synthetic pack has no neutrals, so the default.
        let to = |total: f64, neutral: f64| total - neutral;
        for (y, m) in [
            (-FILTER_LIMIT, -FILTER_LIMIT),
            (FILTER_LIMIT, FILTER_LIMIT),
            (FILTER_LIMIT, -FILTER_LIMIT),
            (-FILTER_LIMIT, FILTER_LIMIT),
        ] {
            cases.push(Params {
                y_filter_shift: to(y, NEUTRAL_DEFAULT[2]),
                m_filter_shift: to(m, NEUTRAL_DEFAULT[1]),
                ..Params::new()
            });
        }
        for p in cases {
            let m = Model::new(&pack, "test_film", "test_paper", &p).unwrap();
            for x in px {
                for path in [Path::Exact, Path::Table, Path::Folded] {
                    let out = m.render(x, path);
                    assert!(
                        out.iter().all(|v| v.is_finite()),
                        "{p:?} {x:?} {path:?}: {out:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn a_huge_neutral_in_the_pack_is_refused_not_a_panic() {
        // The pack's neutral filters are checked only as finite numbers
        // when read; added to the shift, a huge one made the lamp's
        // light infinite, the enlarger's table NaN, and its lookup
        // panicked on a clamp to NaN bounds.
        for v in [
            1e300,
            -1e300,
            1e6,
            -1e6,
            FILTER_LIMIT + 1.0,
            -FILTER_LIMIT - 1.0,
        ] {
            for c in 0..3 {
                let mut cmy = [0.0; 3];
                cmy[c] = v;
                let json = format!(
                    r#"{{"test_paper": {{"{ENLARGER_LAMP}": {{"test_film": [{}, {}, {}]}}}}}}"#,
                    cmy[0], cmy[1], cmy[2]
                );
                let mut pack = synthetic_pack();
                pack.neutral_filters = NeutralFilters::from_json(json.as_bytes()).unwrap();
                assert!(
                    matches!(
                        Model::new(&pack, "test_film", "test_paper", &Params::new()),
                        Err(Error::Params(_))
                    ),
                    "{cmy:?}"
                );
                // Scanning the film reads no enlarger.
                let scanned = Params {
                    scan_film: true,
                    ..Params::new()
                };
                assert!(Model::new(&pack, "test_film", "test_paper", &scanned).is_ok());
            }
        }
        // A neutral at the limit, a shift taking it back: built.
        let json = format!(
            r#"{{"test_paper": {{"{ENLARGER_LAMP}": {{"test_film": [0, {FILTER_LIMIT}, -{FILTER_LIMIT}]}}}}}}"#
        );
        let mut pack = synthetic_pack();
        pack.neutral_filters = NeutralFilters::from_json(json.as_bytes()).unwrap();
        let m = Model::new(&pack, "test_film", "test_paper", &Params::new()).unwrap();
        for path in [Path::Exact, Path::Table, Path::Folded] {
            assert!(m.render([0.0; 3], path).iter().all(|v| v.is_finite()));
        }
    }

    #[test]
    fn a_negative_prints_positive() {
        // More light on the negative is more density there, less light
        // through it to the paper, more density on the paper... and the
        // paper is itself a negative, so the print gets lighter.
        let m = model(&Params::new());
        let dark = m.taps([0.02; 3], Path::Exact);
        let light = m.taps([0.8; 3], Path::Exact);
        assert!(light.cmy_film[1] > dark.cmy_film[1]);
        assert!(light.log_e_print[1] < dark.log_e_print[1]);
        assert!(light.cmy_print[1] < dark.cmy_print[1]);
        assert!(light.rgb_out[1] > dark.rgb_out[1]);
    }
}
