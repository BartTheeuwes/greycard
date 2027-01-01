//! The film simulation as the develop's last stage (`greycard-film`,
//! notes §878, §886, §897, §905): the scene-linear picture, at the
//! exposure the finish would give it, exposes a negative that is
//! printed on a paper; the print, display-referred linear Rec.2020,
//! goes to the finish as a picture already rendered
//! ([`greycard_render::finish::Source::Film`]), which takes no curve
//! and no look table over it.
//!
//! Over the whole frame at the develop's own size, so a viewport at any
//! zoom and an export at any size see the one print: the spatial passes
//! are sized in microns on a frame of the edit's format ([`format_mm`]),
//! so a binned picture (the edit's pictures) is the same print at a
//! coarser pitch.
//! On a device where the walk has one ([`apply_on_device`]), the CPU's
//! ([`apply`]) its fallback and its reference.
//!
//! The pack is the user's cache's (`greycard_film::Store::user`), with
//! the black and white profiles when they are there too, read once,
//! and again after a download ([`reload`]); without it, or for a stock
//! it lacks, the develop leaves the film out and says why in its
//! skips, and the edit keeps the names.

use std::borrow::Cow;
use std::cell::Cell;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use greycard_core::image::WorkingImage;
use greycard_edit::FilmFormat;
pub use greycard_film::Pack;
use greycard_film::exposure::{self, GreyMatch};
use greycard_film::frame::pixel_um;
use greycard_film::spatial::Rect;
use greycard_film::{
    COUPLERS, EXTRA_PROFILES, Film, Image, LensFilter, Model, ModelCache, Params, Path,
    SPEKTRAFILM, SpatialParams, Store,
};
use greycard_render::finish::{FilmPrint, GuideCells, PrintedOn};

/// Mid grey, linear.
const MID_GREY: f64 = 0.18;
/// A 35 mm frame's long edge as the passes' microns are laid on it,
/// millimeters: upstream's round number for 36, kept so every edit from
/// before the formats prints as it did.
pub const FORMAT_MM: f64 = 35.0;

/// The long edge the passes' microns are laid on for each format,
/// millimeters: the frame a camera or a holder leaves exposed, about,
/// not the film's own edge. The picture's long edge is laid on it
/// whatever the picture's shape.
pub fn format_mm(format: FilmFormat) -> f64 {
    match format {
        FilmFormat::Mm35 => FORMAT_MM,
        FilmFormat::SixSix => 56.0,
        FilmFormat::SixSeven => 70.0,
        FilmFormat::SixNine => 84.0,
        FilmFormat::FourFive => 120.0,
        FilmFormat::EightTen => 245.0,
    }
}

/// The least film a pixel covers, microns, at the format a picture's
/// size picks: a pixel over a 60 megapixel frame's 3.7 at 35 mm, where
/// the light scattered in the emulsion starts to show at 1:1.
pub const PICKED_UM: f64 = 3.5;

/// The format Film starts at on a picture that develops at `size`,
/// before its crop: the smallest that lays [`PICKED_UM`] on a pixel, the
/// largest where none does. 35 mm up to 10000 pixels on the long edge.
pub fn format_for((w, h): (u32, u32)) -> FilmFormat {
    let least = f64::from(w.max(h)) * PICKED_UM;
    FilmFormat::ALL
        .iter()
        .copied()
        .find(|f| format_mm(*f) * 1000.0 >= least)
        .unwrap_or(FilmFormat::EightTen)
}

/// The grain's and the glare's seed: one for every edit, so a frame's
/// grain is the same at every develop of it.
pub const SEED: u64 = 0x6772_6579_6361_7264;
/// How the print and the scan are computed: the folded table, one
/// lookup from density to output (§886).
pub const PATH: Path = Path::Folded;
/// The negative a first switch-on picks.
pub const DEFAULT_NEGATIVE: &str = "kodak_portra_400";
/// The paper a negative without its own target in the pack prints on,
/// and Pro 400H's (decided 2026-12-13, §905: its blacks print cyan on
/// Crystal Archive, its target).
pub const DEFAULT_PAPER: &str = "kodak_portra_endura";
const PRO_400H: &str = "fujifilm_pro_400h";

/// A stock in a menu: its id, its name, and the group it is listed
/// under ([`kind_of`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Stock {
    pub id: String,
    pub name: String,
    pub kind: Kind,
}

/// The groups the menus list stocks under, in the order they are
/// listed. The film menu holds the first two and the last; the paper
/// menu the middle two and the last.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Kind {
    ColorNegative,
    Slide,
    Paper,
    PrintFilm,
    BlackAndWhite,
}

impl Kind {
    /// Every kind, in the order the menus list them.
    pub const ALL: [Kind; 5] = [
        Kind::ColorNegative,
        Kind::Slide,
        Kind::Paper,
        Kind::PrintFilm,
        Kind::BlackAndWhite,
    ];
}

/// The group a profile is listed under, from its own fields: black and
/// white by its channels, whatever else it is (a reversal film, a print
/// film); else a print stock by its support, paper or film; else a
/// film by its polarity, negative or slide. Every profile has one, so
/// a new stock lands in a group by itself and none is ever left out.
pub fn kind_of(p: &greycard_film::Profile) -> Kind {
    use greycard_film::pack::{Channels, Polarity, Stage, Support};
    match (p.channels, p.stage, p.support, p.polarity) {
        (Channels::Bw, ..) => Kind::BlackAndWhite,
        (Channels::Color, Stage::Printing, Support::Paper, _) => Kind::Paper,
        (Channels::Color, Stage::Printing, Support::Film, _) => Kind::PrintFilm,
        (Channels::Color, Stage::Filming, _, Polarity::Positive) => Kind::Slide,
        (Channels::Color, Stage::Filming, _, Polarity::Negative) => Kind::ColorNegative,
    }
}

/// `stocks` by group, in [`Kind::ALL`]'s order, each group in the order
/// `stocks` has it; a group with no stock is left out.
pub fn grouped(stocks: &[Stock]) -> Vec<(Kind, Vec<Stock>)> {
    Kind::ALL
        .iter()
        .map(|&k| (k, stocks.iter().filter(|s| s.kind == k).cloned().collect()))
        .filter(|(_, g): &(Kind, Vec<Stock>)| !g.is_empty())
        .collect()
}

/// The pack as last read: none before the first read, then what it
/// found, until [`reload`] reads it again after a download.
static PACK: std::sync::RwLock<Option<Option<Arc<Pack>>>> = std::sync::RwLock::new(None);
/// Held by a read, so two never read at once.
static READING: Mutex<()> = Mutex::new(());

/// The pack in the user's cache, read and checked at the first call;
/// none when it is not there or does not check. Later calls answer
/// what that read found, without a look at the disk, until [`reload`].
/// The first takes a moment, and a call while another thread reads it
/// waits for that read: the window asks [`pack_if_loaded`].
pub fn pack() -> Option<Arc<Pack>> {
    #[cfg(any(test, feature = "testing"))]
    if let Some(read) = overridden() {
        return read.flatten();
    }
    #[cfg(any(test, feature = "testing"))]
    if let Some(p) = MADE.get() {
        return Some(p.clone());
    }
    if let Some(read) = PACK.read().unwrap_or_else(|e| e.into_inner()).clone() {
        return read;
    }
    let _reading = READING.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(read) = PACK.read().unwrap_or_else(|e| e.into_inner()).clone() {
        return read;
    }
    let read = read_pack();
    *PACK.write().unwrap_or_else(|e| e.into_inner()) = Some(read.clone());
    read
}

/// Read the pack again, as a download that just landed calls it (off
/// the window's thread), so [`pack`] and [`pack_if_loaded`] answer it
/// from here on.
pub fn reload() -> Option<Arc<Pack>> {
    let _reading = READING.lock().unwrap_or_else(|e| e.into_inner());
    let read = read_pack();
    *PACK.write().unwrap_or_else(|e| e.into_inner()) = Some(read.clone());
    read
}

fn read_pack() -> Option<Arc<Pack>> {
    let started = Instant::now();
    let store = match Store::user() {
        Ok(s) => s,
        Err(e) => {
            tracing::info!("film: no store: {e}");
            return None;
        }
    };
    if !store.have(&SPEKTRAFILM) || !store.have(&COUPLERS) {
        tracing::info!(
            "film: base pack or couplers missing in {}",
            store.root().display()
        );
        return None;
    }
    // `COUPLERS` is required with `SPEKTRAFILM` so every machine with
    // film renders the slides added beside it identically; optional
    // profile packs join when present whole
    // (`Store::load_with_couplers`).
    match store.load_with_couplers(&SPEKTRAFILM, &COUPLERS, EXTRA_PROFILES) {
        Ok(p) => {
            tracing::info!(
                "film: pack {} ({}) read in {:.2} s: {} films, {} papers",
                SPEKTRAFILM.id,
                p.id(),
                started.elapsed().as_secs_f64(),
                films(&p).len(),
                papers(&p).len()
            );
            Some(Arc::new(p))
        }
        Err(e) => {
            tracing::warn!("film: the pack does not read: {e}");
            None
        }
    }
}

/// The pack once [`pack`] has read it; none before, never waiting.
pub fn pack_if_loaded() -> Option<Arc<Pack>> {
    #[cfg(any(test, feature = "testing"))]
    if let Some(read) = overridden() {
        return read.flatten();
    }
    #[cfg(any(test, feature = "testing"))]
    if let Some(p) = MADE.get() {
        return Some(p.clone());
    }
    PACK.read()
        .unwrap_or_else(|e| e.into_inner())
        .clone()
        .flatten()
}

/// Whether [`pack`] has read the store yet, there being a pack or not;
/// never waiting.
pub fn pack_read() -> bool {
    #[cfg(any(test, feature = "testing"))]
    if let Some(read) = overridden() {
        return read.is_some();
    }
    #[cfg(any(test, feature = "testing"))]
    if MADE.get().is_some() {
        return true;
    }
    PACK.read().unwrap_or_else(|e| e.into_inner()).is_some()
}

#[cfg(any(test, feature = "testing"))]
thread_local! {
    /// The pack's read as a test on this thread has it, over the
    /// process's ([`with_read`]).
    static READ_BY_TEST: std::cell::RefCell<Option<Option<Option<Arc<Pack>>>>> =
        const { std::cell::RefCell::new(None) };
}

#[cfg(any(test, feature = "testing"))]
fn overridden() -> Option<Option<Option<Arc<Pack>>>> {
    READ_BY_TEST.with(|r| r.borrow().clone())
}

/// `f` with the pack's read, on this thread, as `read`: none for a read
/// that has not answered, `Some(None)` for one that found no pack.
#[cfg(any(test, feature = "testing"))]
pub fn with_read<R>(read: Option<Option<Arc<Pack>>>, f: impl FnOnce() -> R) -> R {
    let was = READ_BY_TEST.with(|r| r.replace(Some(read)));
    let out = f();
    READ_BY_TEST.with(|r| *r.borrow_mut() = was);
    out
}

/// The pack tests hand the engine in place of the user's cache: once
/// set, [`pack`] and [`pack_if_loaded`] give it, for every thread of
/// the process ([`use_made_pack`]).
#[cfg(any(test, feature = "testing"))]
static MADE: OnceLock<Arc<Pack>> = OnceLock::new();

/// Hand the engine greycard-film's made pack
/// (`greycard_film::testing::synthetic_pack_for_frames`) in place of the
/// user's cache, for the rest of the process: a test's seam, so a test
/// of the film runs everywhere, a machine with no pack and CI among
/// them. The same pack every time; the first call makes it.
#[cfg(any(test, feature = "testing"))]
pub fn use_made_pack() -> Arc<Pack> {
    MADE.get_or_init(made_pack).clone()
}

/// greycard-film's made pack, for a test that hands it to the window
/// itself and leaves the engine's own as it is.
#[cfg(any(test, feature = "testing"))]
pub fn made_pack() -> Arc<Pack> {
    static ONE: OnceLock<Arc<Pack>> = OnceLock::new();
    ONE.get_or_init(|| Arc::new(greycard_film::testing::synthetic_pack_for_frames()))
        .clone()
}

thread_local! {
    /// The thread is the window's, inside [`without_waiting`].
    static NO_WAIT: Cell<bool> = const { Cell::new(false) };
    /// A stage asked for inside [`without_waiting`] could not be made
    /// without waiting.
    static UNRESOLVED: Cell<bool> = const { Cell::new(false) };
}

/// `f` with the film's stage resolved without waiting on anything: the
/// pack only if its read has answered ([`pack_read`]), and a pairing's
/// grey match only if it is found already ([`base_known`]). For the
/// window's thread, which compares develops (`stages::same_develop`)
/// and must never wait on the pack's read or on a model's build. None
/// when a stage `f` asked for could not be made so (the read still out
/// while a film acts, or a match not found yet): what `f` made of the
/// stages is then no answer.
pub fn without_waiting<R>(f: impl FnOnce() -> R) -> Option<R> {
    struct Restore(bool, bool);
    impl Drop for Restore {
        fn drop(&mut self) {
            NO_WAIT.with(|w| w.set(self.0));
            UNRESOLVED.with(|u| u.set(self.1));
        }
    }
    let _restore = Restore(
        NO_WAIT.with(|w| w.replace(true)),
        UNRESOLVED.with(|u| u.replace(false)),
    );
    let out = f();
    (!UNRESOLVED.with(Cell::get)).then_some(out)
}

/// A stage that could not be made without waiting: said to
/// [`without_waiting`], and the reason for the stage's absence.
fn unresolved(why: &str) -> String {
    UNRESOLVED.with(|u| u.set(true));
    format!("{why}, not waited for")
}

fn waits() -> bool {
    !NO_WAIT.with(Cell::get)
}

/// Whether the film of `film` acts on this machine: it acts in the edit
/// ([`greycard_edit::Film::acts`]), the pack is read, and it has both
/// stocks. None while the pack's read has not answered yet ([`pack_read`]):
/// nothing on disk is trusted before the read checks it. What the
/// develop's key takes the film's version in by ([`keyed`]). Never
/// waits.
pub fn acts_here(film: &greycard_edit::Film) -> Option<bool> {
    if !film.acts() {
        return Some(false);
    }
    if !pack_read() {
        return None;
    }
    Some(pack_if_loaded().is_some_and(|p| {
        lit(&p, &film.negative) && (scans(&p, &film.negative) || lit(&p, &film.paper))
    }))
}

/// `edit` as the develop's key takes it, and a salt to mix into the key
/// made of it. The film switched off where it does not act on this
/// machine ([`acts_here`]), so the picture made without it is keyed as
/// the one it is, and a pack put in the cache later is a new key, not a
/// picture kept without it. Before the pack's read has answered, a film
/// that acts in the edit can be keyed as neither: the edit is as it is
/// and the salt is this process's own, so no key made then is asked
/// for by any made after the read or in another run, and nothing kept
/// under one is served as either picture.
pub fn keyed(edit: &greycard_edit::Edit) -> (Cow<'_, greycard_edit::Edit>, Option<u64>) {
    match acts_here(&edit.film) {
        Some(true) => (Cow::Borrowed(edit), None),
        Some(false) if edit.film.acts() => {
            let mut e = edit.clone();
            e.film.enabled = false;
            (Cow::Owned(e), None)
        }
        Some(false) => (Cow::Borrowed(edit), None),
        None => {
            SALTED.store(true, Ordering::SeqCst);
            (Cow::Borrowed(edit), Some(unread_salt()))
        }
    }
}

/// A key was salted since the last ask ([`keyed`]).
static SALTED: AtomicBool = AtomicBool::new(false);

/// Whether a key was salted while the pack's read was out, since the
/// last ask: the window's keys made then are to be read again once the
/// read has answered (`Edited::film_moved`).
pub fn take_salted() -> bool {
    SALTED.swap(false, Ordering::SeqCst)
}

/// A salt this process alone has: the keys made before the pack's
/// read answers.
fn unread_salt() -> u64 {
    use std::hash::BuildHasher;
    static SALT: OnceLock<u64> = OnceLock::new();
    *SALT
        .get_or_init(|| std::collections::hash_map::RandomState::new().hash_one(std::process::id()))
}

/// Whether `id` is a stock the pack offers in a menu.
pub fn offers(pack: &Pack, id: &str) -> bool {
    lit(pack, id)
}

/// The name the pack gives stock `id`, or the id itself for one it
/// lacks.
pub fn name_of(pack: &Pack, id: &str) -> String {
    pack.profile(id)
        .map_or_else(|| id.to_string(), |p| p.name.clone())
}

/// Whether a film's light is one the pack carries: a stock whose
/// isn't cannot be built, and is offered nowhere.
fn lit(pack: &Pack, id: &str) -> bool {
    pack.profile(id).is_some_and(|p| {
        pack.illuminant(p.reference_illuminant).is_ok()
            && pack.illuminant(p.viewing_illuminant).is_ok()
    })
}

/// The films the pack offers, by name: the negatives and the slides
/// whose light it carries. A slide is scanned, not printed ([`scans`]).
pub fn films(pack: &Pack) -> Vec<Stock> {
    let mut out: Vec<Stock> = pack
        .films()
        .filter(|p| lit(pack, &p.id))
        .map(|p| Stock {
            id: p.id.clone(),
            name: p.name.clone(),
            kind: kind_of(p),
        })
        .collect();
    out.sort_by(|a, b| a.name.cmp(&b.name));
    out
}

/// Whether film `id` is a slide: the picture itself, scanned as
/// upstream's `io.scan_film` scans it, and printed on no paper; the
/// edit's paper stands down. A stock the pack lacks is no slide.
pub fn scans(pack: &Pack, id: &str) -> bool {
    pack.profile(id).is_some_and(|p| p.is_slide())
}

/// Whether `film` on `paper` prints in one color: a black and white
/// film, on any paper, or any film on black and white paper. Its grain
/// has no color to set. A stock the pack lacks is of none.
pub fn one_color(pack: &Pack, film: &str, paper: &str) -> bool {
    let bw = |id: &str| pack.profile(id).is_some_and(|p| p.is_bw());
    bw(film) || (!scans(pack, film) && bw(paper))
}

/// The papers (and print films) the pack offers, by name.
pub fn papers(pack: &Pack) -> Vec<Stock> {
    let mut out: Vec<Stock> = pack
        .prints()
        .filter(|p| lit(pack, &p.id))
        .map(|p| Stock {
            id: p.id.clone(),
            name: p.name.clone(),
            kind: kind_of(p),
        })
        .collect();
    out.sort_by(|a, b| a.name.cmp(&b.name));
    out
}

/// The film a first switch-on picks: [`DEFAULT_NEGATIVE`], or the
/// first the pack offers.
pub fn default_negative(pack: &Pack) -> Option<String> {
    let all = films(pack);
    all.iter()
        .find(|s| s.id == DEFAULT_NEGATIVE)
        .or(all.first())
        .map(|s| s.id.clone())
}

/// The paper `negative` prints on by default: its target in the pack,
/// but Pro 400H's, which is [`DEFAULT_PAPER`]; where the target is not
/// a paper the pack offers (or there is none, as for every black and
/// white stock), the first offered of the film's own kind, black and
/// white for black and white, [`DEFAULT_PAPER`] first for color; else
/// the first offered. darktable's three tiers (`_auto_paper_entry` in
/// its `src/iop/spektrafilm.c`). One chosen on a color paper prints
/// grey there too (`greycard_film`'s `bw_print`).
pub fn default_paper(pack: &Pack, negative: &str) -> Option<String> {
    let all = papers(pack);
    let offered = |id: &str| all.iter().any(|s| s.id == id);
    let film = pack.profile(negative);
    let target = film
        .and_then(|p| p.target_print.clone())
        .filter(|_| negative != PRO_400H)
        .filter(|t| offered(t));
    let bw = film.is_some_and(|p| p.is_bw());
    let same_kind = || {
        all.iter()
            .find(|s| pack.profile(&s.id).is_some_and(|p| p.is_bw() == bw))
            .map(|s| s.id.clone())
    };
    let default = || offered(DEFAULT_PAPER).then(|| DEFAULT_PAPER.to_string());
    target
        .or_else(|| if bw { same_kind() } else { default() })
        .or_else(same_kind)
        .or_else(default)
        .or_else(|| all.first().map(|s| s.id.clone()))
}

/// The model's settings for a print: greycard's (linear Rec.2020 both
/// ends, the folded table), the scene's stops as the film's exposure,
/// and the print exposure two to `print_stops`. For a slide, `scan`,
/// no print: `print_stops` are added to the film's exposure instead
/// ([`FilmStage::print_stops`]).
fn params(scene_stops: f32, print_stops: f32, scan: bool) -> Params {
    if scan {
        return Params {
            exposure_ev: scene_stops as f64 + print_stops as f64,
            scan_film: true,
            ..Params::new()
        };
    }
    Params {
        exposure_ev: scene_stops as f64,
        print_exposure: 2f64.powf(print_stops as f64),
        ..Params::new()
    }
}

/// [`params`] of a stage, with its filter in front of the lens. The
/// grey match is made without one: the filter's exposure is metered
/// so a neutral grey exposes the film as without it.
fn stage_params(stage: &FilmStage) -> Params {
    Params {
        lens_filter: stage.filter,
        ..params(stage.scene_stops, stage.print_stops, stage.scan)
    }
}

/// The film model's filter for the edit's.
pub fn lens_filter(f: greycard_edit::LensFilter) -> LensFilter {
    use greycard_edit::LensFilter as E;
    match f {
        E::None => LensFilter::None,
        E::Yellow => LensFilter::Yellow,
        E::Orange => LensFilter::Orange,
        E::Red => LensFilter::Red,
        E::Green => LensFilter::Green,
        E::Blue => LensFilter::Blue,
    }
}

/// The edit's own name for it, back from [`lens_filter`].
fn edit_filter(f: LensFilter) -> greycard_edit::LensFilter {
    greycard_edit::LensFilter::ALL
        .iter()
        .copied()
        .find(|e| lens_filter(*e) == f)
        .unwrap_or_default()
}

/// The models' parts of one pack, kept between builds.
struct Models {
    pack_id: String,
    cache: ModelCache,
}

static MODELS: Mutex<Option<Models>> = Mutex::new(None);

/// The grey match of each pairing found so far, by the pack's id and
/// the pairing, and why for one that could not be found: a failure is
/// kept as a match is, so nothing asks for it again.
type Bases = HashMap<(String, String, String), Result<f32, String>>;
static BASES: Mutex<Option<Bases>> = Mutex::new(None);

/// The model of `negative` on `paper` under `p`, from the parts kept:
/// the cache is taken out under its lock, built on with the lock let
/// go, and put back, so nobody waits on another's build. Two builds at
/// once each build their parts, and the last put back is kept.
fn model(pack: &Arc<Pack>, negative: &str, paper: &str, p: &Params) -> Result<Model, String> {
    let id = pack.id();
    let mut cache = {
        let slot = MODELS.lock().unwrap_or_else(|e| e.into_inner());
        match slot.as_ref() {
            Some(m) if m.pack_id == id => m.cache.clone(),
            _ => ModelCache::new(pack.clone()),
        }
    };
    #[cfg(test)]
    tests::building();
    let built = cache.model(negative, paper, p).map_err(|e| e.to_string());
    *MODELS.lock().unwrap_or_else(|e| e.into_inner()) = Some(Models { pack_id: id, cache });
    built
}

/// The grey match of `negative` on `paper` from `pack` when it is found
/// already, or failed; none while it is to find. Never waits on a
/// build.
pub fn base_known(pack: &Pack, negative: &str, paper: &str) -> Option<Result<f32, String>> {
    let key = (pack.id(), negative.to_string(), paper.to_string());
    BASES
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .as_ref()
        .and_then(|b| b.get(&key).cloned())
}

/// The grey match's stops for `negative` on `paper` from `pack`: the
/// print exposure, in stops, that lands a scene grey of 0.18 where our
/// display curve puts it; for a slide, scanned, the stops added to the
/// film's exposure that do, the paper not read. Found on a model from the kept parts, which
/// the render then reuses, and kept by pairing, a failure with it.
/// What an edit records at its first change
/// ([`greycard_edit::Film::base`]). Takes a moment the first time: the
/// window never calls it (it asks [`base_known`], and has this made on
/// a thread of its own).
pub fn base_for(pack: &Arc<Pack>, negative: &str, paper: &str) -> Result<f32, String> {
    if let Some(known) = base_known(pack, negative, paper) {
        return known;
    }
    #[cfg(any(test, feature = "testing"))]
    matched_on_this_thread();
    let found = (|| {
        let probe = model(
            pack,
            negative,
            paper,
            &exposure::probe_params(&params(0.0, 0.0, scans(pack, negative))),
        )?;
        let fit = exposure::match_grey_on(
            &probe,
            Params::new().output,
            PATH,
            GreyMatch {
                scene: 0.18,
                display: exposure::GREYCARD_GREY_DISPLAY,
            },
        )
        .map_err(|e| e.to_string())?;
        if !fit.reached {
            tracing::info!("film: {negative} on {paper} reaches mid grey only at the limit");
        }
        Ok(fit.stops as f32)
    })();
    if let Err(e) = &found {
        tracing::warn!("film: no grey match for {negative} on {paper}: {e}");
    }
    let key = (pack.id(), negative.to_string(), paper.to_string());
    BASES
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get_or_insert_with(HashMap::new)
        .insert(key, found.clone());
    found
}

/// The threads a grey match ran on, for the tests that hold the window's
/// thread to never running one.
#[cfg(any(test, feature = "testing"))]
static MATCHED_ON: Mutex<Vec<std::thread::ThreadId>> = Mutex::new(Vec::new());

#[cfg(any(test, feature = "testing"))]
fn matched_on_this_thread() {
    MATCHED_ON
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .push(std::thread::current().id());
}

/// Whether a grey match ran on `thread` in this process.
#[cfg(any(test, feature = "testing"))]
pub fn matched_on(thread: std::thread::ThreadId) -> bool {
    matches_on(thread) > 0
}

/// How many grey matches ran on `thread` in this process.
#[cfg(any(test, feature = "testing"))]
pub fn matches_on(thread: std::thread::ThreadId) -> usize {
    MATCHED_ON
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .iter()
        .filter(|t| **t == thread)
        .count()
}

/// The film stage of a develop: what it renders with, resolved from
/// the edit and the pack. Compared by `==` as every stage is.
#[derive(Debug, Clone, PartialEq)]
pub struct FilmStage {
    pub negative: String,
    pub paper: String,
    /// The stops the finish would put on the scene (the baseline and
    /// the Exposure), spent as the film's exposure.
    pub scene_stops: f32,
    /// The print exposure in stops: the edit's base less its Exposure.
    /// For a slide, scanned, the stops added to the film's exposure: the
    /// base plus its Exposure, which brightens either way.
    pub print_stops: f32,
    /// The film is a slide, scanned rather than printed: the paper
    /// stands down ([`scans`]).
    pub scan: bool,
    /// The filter in front of the lens.
    pub filter: LensFilter,
    /// The film's size, which the passes' microns are laid on
    /// ([`format_mm`]).
    pub format: FilmFormat,
    /// The film's halation and grain as shares of its own, 0 to 2:
    /// at 0 the pass is not run.
    pub halation: f32,
    pub grain: f32,
    /// The grain's color where its share is another than its
    /// brightness's, [`FilmStage::grain`] then that alone. None on a
    /// print of one color, which has none.
    pub grain_color: Option<f32>,
    /// The print is of one color ([`one_color`]).
    pub one_color: bool,
    /// The size the print is made at, laid back on the frame's after:
    /// a window's quick round's, about the size it is shown at ([`quick`]);
    /// none for the frame's own.
    pub size: Option<(usize, usize)>,
    /// The picture handed to the stage is the frame's reduced by this
    /// ([`crate::stages::Stage::ReduceHeld`], a held slider's): its
    /// passes are the whole frame's, seen as small ([`film_for`]). One
    /// for the frame's own.
    pub reduced_by: u32,
}

impl FilmStage {
    /// What tells its print from another film's at the same exposure.
    pub fn stock(&self) -> PrintedOn {
        PrintedOn {
            negative: self.negative.clone(),
            paper: (!self.scan).then(|| self.paper.clone()),
            filter: edit_filter(self.filter),
            print_stops: self.print_stops,
        }
    }
}

/// What a develop of a raw under `film` prints it on: `Some(None)` where
/// no film is printed here. None while that cannot be said without
/// waiting ([`without_waiting`]): the pack's read or the pair's grey
/// match still out.
pub fn stock_here(film: &greycard_edit::Film) -> Option<Option<PrintedOn>> {
    without_waiting(|| stage(film, 0.0).and_then(Result::ok).map(|s| s.stock()))
}

/// The stage for `film` with the scene at `scene_stops`, or why there
/// is none: no pack, a stock the pack lacks, or a pairing it cannot
/// build. None at all while the film does not act.
pub fn stage(film: &greycard_edit::Film, scene_stops: f32) -> Option<Result<FilmStage, String>> {
    if !film.acts() {
        return None;
    }
    let pack = if waits() {
        pack()
    } else if pack_read() {
        pack_if_loaded()
    } else {
        return Some(Err(unresolved("the film data's read")));
    };
    Some(stage_from(pack.as_ref(), film, scene_stops))
}

/// [`stage`] of a film that acts, with the pack given, or none.
pub fn stage_from(
    pack: Option<&Arc<Pack>>,
    film: &greycard_edit::Film,
    scene_stops: f32,
) -> Result<FilmStage, String> {
    match pack {
        Some(pack) => stage_with(pack, film, scene_stops),
        None => Err("no film data".into()),
    }
}

/// [`stage`] with the pack given.
pub fn stage_with(
    pack: &Arc<Pack>,
    film: &greycard_edit::Film,
    scene_stops: f32,
) -> Result<FilmStage, String> {
    let scan = scans(pack, &film.negative);
    for (what, id) in [("negative", &film.negative), ("paper", &film.paper)] {
        if !lit(pack, id) && !(scan && what == "paper") {
            return Err(format!(
                "the {what} {id:?} is not in this build's film data"
            ));
        }
    }
    // A base recorded wins; one not (a file written by hand, a preset,
    // a change whose match the window has not had back yet) is matched
    // now, and not written back.
    let base = match film.base_held() {
        Some(b) => b,
        None if waits() => base_for(pack, &film.negative, &film.paper)?,
        None => match base_known(pack, &film.negative, &film.paper) {
            Some(known) => known?,
            None => return Err(unresolved("the pair's grey match")),
        },
    };
    let one_color = one_color(pack, &film.negative, &film.paper);
    Ok(FilmStage {
        negative: film.negative.clone(),
        paper: film.paper.clone(),
        scene_stops,
        print_stops: if scan {
            base + film.exposure_held()
        } else {
            base - film.exposure_held()
        },
        scan,
        filter: lens_filter(film.filter),
        format: film.format,
        halation: film.halation_held(),
        grain: film.grain_held(),
        grain_color: film
            .grain_color_held()
            .filter(|c| *c != film.grain_held() && !one_color),
        one_color,
        size: None,
        reduced_by: 1,
    })
}

/// How a stage's film is made into a picture, and its format, for the
/// log.
fn printed_on(stage: &FilmStage) -> String {
    let format = stage.format.name();
    if stage.scan {
        format!("{format}, scanned")
    } else {
        format!("{format}, on {}", stage.paper)
    }
}

/// What the finish reads of `stage`'s film ([`FilmPrint`]): the stops it
/// was exposed at, and where its print has each neutral grey, on the
/// `model` it is printed by, its spatial passes, which leave a flat
/// field as it is, left out.
fn read_print(model: &Model, stage: &FilmStage) -> FilmPrint {
    let luma = stage_params(stage).output.to_xyz()[1];
    let greys = FilmPrint::GREYS.map(|stops| {
        // As the scene has it before the film's exposure.
        let grey = MID_GREY * 2f64.powf(f64::from(stops - stage.scene_stops));
        let o = model.render([grey; 3], PATH);
        let y = luma[0] * o[0] + luma[1] * o[1] + luma[2] * o[2];
        (y.max(1e-6) / MID_GREY).log2() as f32
    });
    FilmPrint::of(stage.scene_stops, greys).in_one_color(stage.one_color)
}

/// The film with its passes for a frame `w` by `h` under `stage`.
fn film_for(pack: &Arc<Pack>, stage: &FilmStage, w: usize, h: usize) -> Result<Film, String> {
    let p = stage_params(stage);
    let model = model(pack, &stage.negative, &stage.paper, &p)?;
    let profile = pack
        .profile(&stage.negative)
        .ok_or_else(|| format!("no stock {}", stage.negative))?;
    let mut sp = SpatialParams::for_film(profile, pixel_um(format_mm(stage.format), w, h), SEED)
        .reduced_by(stage.reduced_by);
    // At its own amount each is its default to the bit.
    let at = |amount: f32| (amount > 0.0).then_some(f64::from(amount));
    sp.halation = sp
        .halation
        .and_then(|h| at(stage.halation).map(|a| h.at(a)));
    sp.grain = sp.grain.and_then(|g| match stage.grain_color {
        None => at(stage.grain).map(|a| g.at(a)),
        Some(color) => Some(g.split(f64::from(stage.grain), f64::from(color))),
    });
    Film::with_model(model, profile, &p, &sp).map_err(|e| e.to_string())
}

/// The threads a print runs on: on a pool's thread (the reduced
/// develops' and the thumbnails'), that pool's, so a burst of the
/// grid's pictures never takes the cores the window's develop runs
/// on; else the machine's.
fn threads() -> usize {
    if on_pool() {
        return rayon::current_num_threads().max(1);
    }
    std::thread::available_parallelism().map_or(4, |n| n.get())
}

/// Whether this thread is a rayon pool's (the reduced develops', the
/// thumbnails').
fn on_pool() -> bool {
    rayon::current_thread_index().is_some()
}

/// A print's turn on a pool's thread ([`apply_with`]).
static POOL_TURN: Mutex<()> = Mutex::new(());

/// How often a print asks its give-way while it runs.
const ASK_EVERY: Duration = Duration::from_millis(10);

/// The smallest a window's quick round prints at, on the long edge: a
/// print smaller would show its grain and halation coarser than the
/// view can hide.
const QUICK_LEAST: usize = 512;

/// The size a window's quick round prints a `w` by `h` picture at when
/// it is shown at `zoom` view pixels a picture pixel: the size it is
/// shown at, never under [`QUICK_LEAST`] on the long edge; none where
/// that is over half the frame on a side, when the round would save
/// too little to be worth a second.
pub fn quick(w: usize, h: usize, zoom: f32) -> Option<(usize, usize)> {
    if !(zoom.is_finite() && zoom > 0.0) || w == 0 || h == 0 {
        return None;
    }
    let long = w.max(h) as f32;
    let scale = zoom.max(QUICK_LEAST as f32 / long);
    if scale > 0.5 {
        return None;
    }
    let side = |v: usize| ((v as f32 * scale).round() as usize).max(1);
    Some((side(w), side(h)))
}

/// What [`apply`] hands back: the print, or the walk's give-way.
pub enum Applied {
    /// The print, and what the finish reads of its film.
    Printed(WorkingImage, FilmPrint),
    GaveWay,
}

/// The print of `image` under `stage`, on the CPU, the whole frame in
/// one pass, asking `give_way` before it starts and every
/// [`ASK_EVERY`] while it runs: a yes stops the render within a row of
/// each thread's, and nothing of it is kept. Not in bands: the passes
/// reach a fifth of the long edge at any size on 35 mm (the couplers'
/// 200 µm tail), so a band would read most of the frame again. A stage
/// with a [`FilmStage::size`] prints the frame taken down to it, at
/// that size's pitch, and laid back up on the frame's.
/// The seam a GPU version plugs in at: same stage, same picture.
pub fn apply(
    image: WorkingImage,
    stage: &FilmStage,
    give_way: &dyn Fn() -> bool,
) -> Result<Applied, String> {
    let pack = pack().ok_or("no film data")?;
    apply_with(&pack, image, stage, give_way)
}

/// [`apply`] with the pack given.
pub fn apply_with(
    pack: &Arc<Pack>,
    image: WorkingImage,
    stage: &FilmStage,
    give_way: &dyn Fn() -> bool,
) -> Result<Applied, String> {
    let (w, h) = (image.width, image.height);
    let at = stage
        .size
        .filter(|&(qw, qh)| qw > 0 && qh > 0 && qw < w && qh < h);
    let (pw, ph) = at.unwrap_or((w, h));
    let film = film_for(pack, stage, pw, ph)?;
    if give_way() {
        return Ok(Applied::GaveWay);
    }
    let started = Instant::now();
    let data = match at {
        Some(size) => shrink(&image, size).data,
        None => image.data,
    };
    let frame = Image { w: pw, h: ph, data };
    let stop = Arc::new(AtomicBool::new(false));
    let n = threads();
    // On a pool's thread, one print at a time: two reduced develops each
    // starting their pool's count of threads would take twice its share
    // of the machine. The other waits its turn, asking its give-way while
    // it waits, and gives way unprinted when asked.
    let turn = if on_pool() {
        loop {
            match POOL_TURN.try_lock() {
                Ok(turn) => break Some(turn),
                Err(std::sync::TryLockError::Poisoned(p)) => break Some(p.into_inner()),
                Err(std::sync::TryLockError::WouldBlock) => {
                    if give_way() {
                        return Ok(Applied::GaveWay);
                    }
                    std::thread::park_timeout(ASK_EVERY);
                }
            }
        }
    } else {
        None
    };
    let caller = std::thread::current();
    let printed = std::thread::scope(|s| {
        let render = s.spawn(|| {
            #[cfg(test)]
            let _counted = turn.is_some().then(tests::PoolPrint::begin);
            let out = film.render_rect_until(&frame, Rect::new(0, 0, pw, ph), PATH, n, &stop);
            caller.unpark();
            out
        });
        while !render.is_finished() {
            if give_way() {
                stop.store(true, Ordering::SeqCst);
                break;
            }
            std::thread::park_timeout(ASK_EVERY);
        }
        render.join()
    });
    // The pool's turn handed on.
    drop(turn);
    let print = match printed {
        Ok(Some(print)) => print,
        Ok(None) => {
            tracing::debug!(
                "film: gave way after {:.0} ms",
                started.elapsed().as_secs_f64() * 1e3
            );
            return Ok(Applied::GaveWay);
        }
        Err(_) => return Err("the film's render panicked".into()),
    };
    let print = WorkingImage {
        width: pw,
        height: ph,
        data: print.data,
    };
    #[cfg(test)]
    tests::note_print(tests::Print::OnCpu, (pw, ph));
    let out = if at.is_some() {
        enlarge(&print, (w, h))
    } else {
        print
    };
    tracing::info!(
        "film: {} {}, {pw}x{ph}{} on {n} threads in {:.2} s",
        stage.negative,
        printed_on(stage),
        if at.is_some() {
            format!(" laid on {w}x{h}")
        } else {
            String::new()
        },
        started.elapsed().as_secs_f64()
    );
    Ok(Applied::Printed(out, read_print(film.model(), stage)))
}

/// The decline of a print of `pixels` for the card's room: said as it
/// is the first time, and again worded as the card's own declines
/// (`greycard_gpu::no_room_lately`), which the walk logs at debug,
/// while each frame of a drag at that size is short again. The size is
/// kept on the device ([`greycard_gpu::Context::film_room_said`]) until
/// a print at least as large lands there ([`room_cleared`]), and a drag
/// at that size or more does not plan the device ([`prints_on_device`]).
fn room_declined(ctx: &greycard_gpu::Context, pixels: usize, why: String) -> String {
    room_declined_in(ctx.film_room_said(), pixels, why)
}

/// A print of `pixels` landed on the device: a decline said at that
/// size or under is over. A smaller one (a quick print) says nothing of
/// the room for it.
fn room_cleared(said: &Mutex<Option<usize>>, pixels: usize) {
    let mut said = said.lock().unwrap_or_else(|e| e.into_inner());
    if said.is_some_and(|p| pixels >= p) {
        *said = None;
    }
}

fn room_declined_in(said: &Mutex<Option<usize>>, pixels: usize, why: String) -> String {
    let mut said = said.lock().unwrap_or_else(|e| e.into_inner());
    match *said {
        Some(p) if pixels >= p => greycard_gpu::no_room_lately(&why),
        _ => {
            *said = Some(pixels);
            why
        }
    }
}

/// The most a drag's print of the whole frame on the device may be
/// expected to take, seconds: past it the drag makes the quick print
/// ([`quick`]), as without a device, and the settle the whole one.
pub const DRAG_PRINT_BUDGET: f64 = 0.25;

/// Whether [`apply_on_device`] would print a `w` by `h` frame under
/// `stage` at its own size, quickly enough for a drag, as far as is
/// known before the print:
/// - the film's own shortage clear at that size, and no decline for
///   the card's room said at that size or under since the last print
///   landed ([`room_declined`]), so a drag near the card's margin does not
///   plan the device only to be declined and let its pools go on
///   every frame;
/// - a model it takes (folded, its output linear);
/// - the card's free memory, where it is known, with room for the
///   print's peak, asked without letting anything go;
/// - the device's last whole print's rate
///   ([`greycard_gpu::Context::film_seconds_per_megapixel`]) putting
///   this one within [`DRAG_PRINT_BUDGET`]. None known (a device that
///   has printed no whole frame yet) is a no: the window's open, which
///   has no drag, prints the whole frame and notes it.
///
/// What it cannot know (a card that fails or runs short part way) the
/// walk still meets.
pub fn prints_on_device(
    ctx: &greycard_gpu::Context,
    stage: &FilmStage,
    (w, h): (usize, usize),
) -> bool {
    let p = stage_params(stage);
    let room_said = *ctx
        .film_room_said()
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    w > 0
        && h > 0
        && p.fold_output
        && !p.output_encode
        && ctx.film_fits(w, h).is_ok()
        && room_said.is_none_or(|said| w * h < said)
        && crate::ai::op_fits(greycard_gpu::Context::film_print_bytes(w, h))
        && ctx
            .film_seconds_per_megapixel()
            .is_some_and(|rate| rate * megapixels(w, h) <= DRAG_PRINT_BUDGET)
}

/// A `w` by `h` picture's megapixels.
fn megapixels(w: usize, h: usize) -> f64 {
    (w * h) as f64 / 1e6
}

/// The size [`apply_on_device`] prints a `w` by `h` picture at under
/// `stage`: a quick print's where it names one smaller than the picture,
/// else the picture's own.
pub(crate) fn device_size(stage: &FilmStage, (w, h): (usize, usize)) -> (usize, usize) {
    stage
        .size
        .filter(|&(qw, qh)| qw > 0 && qh > 0 && qw < w && qh < h)
        .unwrap_or((w, h))
}

/// [`apply`] on a device: the same print of the same picture under
/// the same stage, greycard-gpu's twin of the CPU's render (within its
/// tests' tolerance: the per-pixel model's f32 against f64, and a
/// grain's count tipped by one at a few pixels in a thousand), the
/// quick print taken down and laid back up on the CPU as there. It
/// asks `give_way` before it starts and before each dispatch; a yes
/// ends it with nothing kept. Short of the card, `let_go`, told the
/// print's bytes and what is free, may let go of idle model sessions
/// ([`crate::walk::Models::let_go_for_op`]) before it is given up. What
/// the device cannot print
/// ([`greycard_gpu::Error::Unsupported`]: no pack or no such stock, or
/// a card whose free memory is short of the print's peak,
/// [`greycard_gpu::Context::film_print_bytes`]) is the CPU's to print,
/// or to fail, as [`apply`] does.
pub fn apply_on_device(
    ctx: &greycard_gpu::Context,
    image: &WorkingImage,
    stage: &FilmStage,
    give_way: &dyn Fn() -> bool,
    let_go: &mut dyn FnMut(u64, u64) -> bool,
) -> greycard_gpu::Result<Applied> {
    print_on_device(ctx, image, stage, false, give_way, let_go).map(|(applied, _)| applied)
}

/// [`apply_on_device`], and where `shown` the print as the viewport draws
/// it, written on the device from the same planes, so it is not made half
/// floats in memory and sent up. A quick print, which is laid up on the
/// frame in memory, has none.
pub(crate) fn print_on_device(
    ctx: &greycard_gpu::Context,
    image: &WorkingImage,
    stage: &FilmStage,
    shown: bool,
    give_way: &dyn Fn() -> bool,
    let_go: &mut dyn FnMut(u64, u64) -> bool,
) -> greycard_gpu::Result<(Applied, Option<greycard_gpu::wgpu::Texture>)> {
    use greycard_gpu::Error;
    let (w, h) = (image.width, image.height);
    // The film's own shortage, at the frame's size, which is the size
    // the walk notes it at: a quick round that ran short is held back
    // as the whole frame's print is, before anything is made for it.
    ctx.film_fits(w, h)?;
    let pack = pack().ok_or_else(|| Error::Unsupported("no film data".into()))?;
    let (pw, ph) = device_size(stage, (w, h));
    let at = ((pw, ph) != (w, h)).then_some((pw, ph));
    #[cfg(test)]
    tests::note_print(tests::Print::AskedOfDevice, (pw, ph));
    let mut laps = Laps::start();
    let film = film_for(&pack, stage, pw, ph).map_err(Error::Unsupported)?;
    laps.lap("the model");
    if give_way() {
        return Ok((Applied::GaveWay, None));
    }
    // Its working set asked of the card first, as the denoise's is:
    // short with the idle models' sessions gone too, the CPU's print
    // for this frame, and nothing noted against the card.
    let need = greycard_gpu::Context::film_print_bytes(pw, ph);
    if let Some(why) = crate::ai::op_room(need, "the film", || ctx.release(), let_go) {
        return Err(Error::Unsupported(room_declined(ctx, pw * ph, why)));
    }
    let started = Instant::now();
    laps.skip();
    let small = at.map(|size| shrink(image, size));
    laps.lap("reduced");
    let passes = ctx.film_passes(&film)?;
    laps.lap("tables sent");
    let uploaded = ctx.upload(small.as_ref().unwrap_or(image))?;
    laps.lap("picture sent");
    let ran = if shown && at.is_none() {
        ctx.film_print_shown(uploaded, &passes, give_way)
            .map(|(print, texture)| (print, Some(texture)))
    } else {
        ctx.film_print_until(uploaded, &passes, give_way)
            .map(|print| (print, None))
    };
    let (printed, texture) = match ran {
        Ok(p) => p,
        Err(Error::GaveWay) => {
            tracing::debug!(
                "film: gave way on the GPU after {:.0} ms",
                started.elapsed().as_secs_f64() * 1e3
            );
            return Ok((Applied::GaveWay, None));
        }
        Err(e) => return Err(e),
    };
    laps.lap("printed");
    let print = ctx.download(&printed)?;
    laps.lap("waited for and read back");
    // The whole frame's rate, through the download, the drags' to go
    // by ([`prints_on_device`]): the latest stands, so a card that has
    // slowed (a larger frame, another load) is seen to. Never a quick
    // print's, whose size says nothing of the whole frame's time, and
    // never one that gave way or failed, which return above. Nor a held
    // slider's, of the picture reduced.
    if at.is_none() && stage.reduced_by == 1 {
        ctx.note_film_seconds_per_megapixel(started.elapsed().as_secs_f64() / megapixels(w, h));
    }
    #[cfg(test)]
    tests::note_print(tests::Print::OnDevice, (pw, ph));
    room_cleared(ctx.film_room_said(), pw * ph);
    let out = if at.is_some() {
        enlarge(&print, (w, h))
    } else {
        print
    };
    laps.lap("laid up");
    laps.say();
    tracing::info!(
        "film: {} {}, {pw}x{ph}{} on the GPU in {:.2} s",
        stage.negative,
        printed_on(stage),
        if at.is_some() {
            format!(" laid on {w}x{h}")
        } else {
            String::new()
        },
        started.elapsed().as_secs_f64()
    );
    let read = read_print(film.model(), stage);
    Ok((Applied::Printed(out, read), texture))
}

/// A stage's film and what the device prints it by, kept from one move of
/// a held slider to the next: a slider before the film leaves it as it is.
pub struct Made {
    stage: FilmStage,
    size: (usize, usize),
    pack: String,
    print: FilmPrint,
    passes: greycard_gpu::FilmPasses,
}

impl Made {
    /// What prints a picture of `size` under `stage` on `ctx`: `kept`
    /// where it is that, else made.
    pub(crate) fn of(
        ctx: &greycard_gpu::Context,
        stage: &FilmStage,
        size: (usize, usize),
        kept: Option<Arc<Made>>,
    ) -> greycard_gpu::Result<Arc<Made>> {
        use greycard_gpu::Error;
        // Short of the card for a print this size, nothing is made for it.
        ctx.film_fits(size.0, size.1)?;
        let pack = pack().ok_or_else(|| Error::Unsupported("no film data".into()))?;
        if let Some(kept) =
            kept.filter(|m| m.stage == *stage && m.size == size && m.pack == pack.id())
        {
            return Ok(kept);
        }
        #[cfg(test)]
        tests::note_made();
        let film = film_for(&pack, stage, size.0, size.1).map_err(Error::Unsupported)?;
        Ok(Arc::new(Made {
            stage: stage.clone(),
            size,
            pack: pack.id(),
            print: read_print(film.model(), stage),
            passes: ctx.film_passes(&film)?,
        }))
    }
}

/// What a held slider's print is, made and left on the device
/// ([`draw_on_device`]).
pub(crate) struct Drawn {
    /// The print as the viewport draws it.
    pub texture: greycard_gpu::wgpu::Texture,
    /// The guide's cells over it, those of the whole picture.
    pub cells: GuideCells,
    pub print: FilmPrint,
}

/// [`apply_on_device`] for a held slider's picture, `scene`, which is on
/// the device already and stays there, a `full` picture reduced: the same
/// print, written straight to a viewport's texture, with the guide's
/// cells the only thing read back. None where it gave way.
pub(crate) fn draw_on_device(
    ctx: &greycard_gpu::Context,
    scene: &greycard_gpu::Image,
    full: (usize, usize),
    made: &Made,
    give_way: &dyn Fn() -> bool,
    let_go: &mut dyn FnMut(u64, u64) -> bool,
) -> greycard_gpu::Result<Option<Drawn>> {
    use greycard_gpu::Error;
    let (w, h) = (scene.width() as usize, scene.height() as usize);
    let need = greycard_gpu::Context::film_print_bytes(w, h);
    if let Some(why) = crate::ai::op_room(need, "the film", || ctx.release(), let_go) {
        return Err(Error::Unsupported(room_declined(ctx, w * h, why)));
    }
    if give_way() {
        return Ok(None);
    }
    let mut laps = Laps::start();
    let texture = ctx.viewport_texture(w as u32, h as u32)?;
    let (scale, cells) = GuideCells::grid(full.0, full.1);
    let (luma, mid, floor) = GuideCells::READ_BY;
    let grid = greycard_gpu::GuideGrid {
        factor: made.stage.reduced_by,
        full: (full.0 as u32, full.1 as u32),
        scale: scale as u32,
        cells: (cells.0 as u32, cells.1 as u32),
        luma,
        mid,
        floor,
    };
    let read = match ctx.film_print_to_viewport(scene, &made.passes, &texture, &grid, give_way) {
        Ok(read) => read,
        Err(Error::GaveWay) => return Ok(None),
        Err(e) => return Err(e),
    };
    #[cfg(test)]
    tests::note_print(tests::Print::OnDevice, (w, h));
    room_cleared(ctx.film_room_said(), w * h);
    let (mean, spread) = (read.data.as_chunks::<3>().0.iter())
        .map(|c| (c[0], c[1]))
        .unzip();
    laps.lap("printed, its cells read back");
    laps.say();
    Ok(Some(Drawn {
        texture,
        cells: GuideCells::measured(full, mean, spread),
        print: made.print,
    }))
}

/// Where a print's time on the device goes, for the log at debug: what is
/// the CPU's own (the model, the tables, the pictures' copies) beside the
/// card's, which is mostly in the read back that waits for it.
struct Laps {
    last: Instant,
    parts: Vec<(&'static str, f64)>,
}

impl Laps {
    fn start() -> Self {
        Self {
            last: Instant::now(),
            parts: Vec::new(),
        }
    }

    /// The time since the last lap left out.
    fn skip(&mut self) {
        self.last = Instant::now();
    }

    fn lap(&mut self, part: &'static str) {
        self.parts.push((part, self.last.elapsed().as_secs_f64()));
        self.last = Instant::now();
    }

    fn say(self) {
        let said: Vec<String> = (self.parts.iter())
            .map(|(part, s)| format!("{part} {:.1} ms", s * 1e3))
            .collect();
        tracing::debug!("film: {}", said.join(", "));
        #[cfg(test)]
        tests::note_laps(self.parts);
    }
}

/// `image` taken down to `(w, h)`: each pixel the mean of the source's
/// it covers, a share of a pixel cut by a cell's edge counted by its
/// share.
fn shrink(image: &WorkingImage, (w, h): (usize, usize)) -> WorkingImage {
    let (sw, sh) = (image.width, image.height);
    let mut out = WorkingImage::new(w, h);
    // Each output column's source columns and their weights.
    let spans = |n: usize, s: usize| -> Vec<Vec<(usize, f32)>> {
        let k = s as f64 / n as f64;
        (0..n)
            .map(|i| {
                let (a, b) = (i as f64 * k, (i + 1) as f64 * k);
                let mut v = Vec::new();
                let mut x = a.floor() as usize;
                while (x as f64) < b && x < s {
                    let lo = a.max(x as f64);
                    let hi = b.min((x + 1) as f64);
                    if hi > lo {
                        v.push((x, ((hi - lo) / k) as f32));
                    }
                    x += 1;
                }
                v
            })
            .collect()
    };
    let (cols, rows) = (spans(w, sw), spans(h, sh));
    for (y, row) in rows.iter().enumerate() {
        for (x, col) in cols.iter().enumerate() {
            let mut acc = [0.0f32; 3];
            for &(sy, wy) in row {
                for &(sx, wx) in col {
                    let i = (sy * sw + sx) * 3;
                    for c in 0..3 {
                        acc[c] += image.data[i + c] * wy * wx;
                    }
                }
            }
            out.data[(y * w + x) * 3..][..3].copy_from_slice(&acc);
        }
    }
    out
}

/// `image` laid up on `(w, h)` by bilinear interpolation, pixel centers
/// on pixel centers, the edges held.
fn enlarge(image: &WorkingImage, (w, h): (usize, usize)) -> WorkingImage {
    let (sw, sh) = (image.width, image.height);
    let mut out = WorkingImage::new(w, h);
    let at = |i: usize, n: usize, s: usize| -> (usize, usize, f32) {
        let u = ((i as f32 + 0.5) * s as f32 / n as f32 - 0.5).clamp(0.0, (s - 1) as f32);
        let a = u.floor() as usize;
        (a, (a + 1).min(s - 1), u - a as f32)
    };
    let cols: Vec<_> = (0..w).map(|x| at(x, w, sw)).collect();
    use rayon::prelude::*;
    out.data
        .par_chunks_mut(w * 3)
        .enumerate()
        .for_each(|(y, row)| {
            let (y0, y1, fy) = at(y, h, sh);
            for (x, &(x0, x1, fx)) in cols.iter().enumerate() {
                let px = |sx: usize, sy: usize, c: usize| image.data[(sy * sw + sx) * 3 + c];
                for c in 0..3 {
                    let top = px(x0, y0, c) * (1.0 - fx) + px(x1, y0, c) * fx;
                    let bottom = px(x0, y1, c) * (1.0 - fx) + px(x1, y1, c) * fx;
                    row[x * 3 + c] = top * (1.0 - fy) + bottom * fy;
                }
            }
        });
    out
}

#[cfg(test)]
pub(crate) mod tests;
