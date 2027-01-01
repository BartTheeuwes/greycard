//! Exposure brackets: frames of one folder shot one after another at
//! exposures a steady step apart, found so that each bracket can be put
//! in a stack and merged.
//!
//! [`group`] is the rule, over frames as plain values, and [`brackets_in`]
//! applies it to a folder of the index. A false bracket is worse than a
//! missed one, so the rule asks for a bracket's whole shape: exposures all
//! different and evenly stepped, in an order a camera shoots them in, from
//! one body at one focal length and one way up, each frame close behind
//! the last. Where the camera says a frame is of a bracket (a Canon's
//! BracketMode, or EXIF's `ExposureMode` 2) nothing more is asked, unless
//! the word may be of another kind of bracket and the exposures look
//! metered ([`Frame::any_kind`]); where it says the frame is of none, none
//! is found. Frames whose camera says
//! neither ([`Frame::said`]) must also look like no photographer turning
//! a dial and no meter following the light (`guessed`).
//!
//! The index holds the exposures and the time to the second, which is
//! enough to know which frames might be of a bracket ([`changing`]). It
//! does not hold the camera's word, the fraction of a second, the body's
//! serial number, or the orientation, so [`brackets_in`] reads those from
//! the heads of the frames that might, and keeps none of them.

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

use greycard_core::raw::Orientation;
use rusqlite::params;

use crate::{Library, Result, path_bytes, path_from_bytes};

/// The most frames in a bracket: no camera we know shoots more.
pub const MOST: usize = 9;

/// The seconds a frame may start after the last one is done and still be
/// of its bracket, where the camera says both are bracketed: time for a
/// press a frame on a tripod.
const SAID_GAP: f64 = 10.0;

/// The same where the camera does not say, for an order nobody dials by
/// hand (the middle exposure first).
const GUESS_GAP: f64 = 2.0;

/// The same for exposures that only rise or only fall, which a
/// photographer trying exposures makes too, a frame every two seconds or
/// so.
const RISING_GAP: f64 = 1.0;

/// The same for a pair, which has no shape but its step: quicker than a
/// dial can be turned between two presses.
const PAIR_GAP: f64 = 0.5;

/// How far a step may be from the bracket's mean step, in stops. Shutter
/// speeds are written rounded, and two thirds of a stop must not pass for
/// one third.
const EVEN: f64 = 0.25;

/// The least step in stops: a third as rounded shutter speeds write it
/// (1/15 to 1/13 is 0.21) where the camera says, and two thirds where it
/// does not.
const SAID_STEP: f64 = 0.18;
const GUESS_STEP: f64 = 0.55;

/// The largest step in stops.
const MOST_STEP: f64 = 5.0;

/// How far the exposure may be from what the compensation asked for, in
/// stops, and still have followed it.
const FOLLOWS: f64 = 0.35;

/// A frame as [`group`] takes it. What is not known is none, and never
/// counts for a bracket.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Frame {
    /// When it was taken, in seconds; none for a frame that is in no
    /// bracket and splits none, as if it were not there.
    pub taken: Option<i64>,
    /// The capture second's fraction.
    pub milliseconds: Option<u16>,
    /// Exposure time in seconds.
    pub shutter: Option<f64>,
    pub aperture: Option<f64>,
    pub iso: Option<u32>,
    /// The exposure compensation, in stops.
    pub bias: Option<f64>,
    /// EXIF `ExposureProgram`; 1 is manual.
    pub program: Option<u16>,
    /// Millimeters.
    pub focal: Option<f64>,
    /// The make and model.
    pub camera: String,
    pub serial: Option<String>,
    pub orientation: Option<Orientation>,
    /// Whether the camera says the frame is of an exposure bracket; none
    /// where it does not say either way.
    pub said: Option<bool>,
    /// That word is EXIF's, which does not say what was bracketed: a
    /// camera may write it for a bracket of the white balance or the
    /// focus, whose exposures then only follow the light.
    pub any_kind: bool,
    /// The frame is not to be grouped (already in a stack, a shot of a
    /// focus bracket): it is in no bracket, and splits a run it stands in.
    pub apart: bool,
}

impl Frame {
    /// The exposure in stops, higher the brighter; none without a shutter
    /// speed.
    fn stops(&self) -> Option<f64> {
        self.exposure().map(f64::log2)
    }

    /// As `greycard_core::merge::exif_exposure` has it, from the index's
    /// own numbers.
    fn exposure(&self) -> Option<f64> {
        let known = |v: Option<f64>| v.filter(|v| v.is_finite() && *v > 0.0);
        let t = known(self.shutter)?;
        let n = known(self.aperture).unwrap_or(1.0);
        Some(t * f64::from(self.iso.unwrap_or(100).max(1)) / (n * n))
    }
}

/// One bracket.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Bracket {
    /// Its frames by their place in what [`group`] was given, in the order
    /// they were taken.
    pub frames: Vec<usize>,
    /// The one of them a merge puts the others on: the middle exposure,
    /// the darker of an even count's two (`greycard_core::merge::middle`).
    pub middle: usize,
}

/// A run's frame: its place in what was given, and its exposure in stops.
struct Shot<'a> {
    at: usize,
    frame: &'a Frame,
    stops: f64,
}

/// The exposure brackets among one folder's frames, in the order they were
/// taken, no frame in two. Several shot one after another, as a panorama
/// of brackets is, are a bracket each. Frames taken in the same second
/// with no fraction of it keep the order they were given in, which for a
/// folder in name order is the camera's count.
pub fn group(frames: &[Frame]) -> Vec<Bracket> {
    let mut out = Vec::new();
    for order in by_camera(frames) {
        let mut run: Vec<Shot> = Vec::new();
        for at in order {
            let frame = &frames[at];
            let shot =
                frame
                    .stops()
                    .filter(|_| !frame.apart)
                    .map(|stops| Shot { at, frame, stops });
            let joins = shot
                .as_ref()
                .zip(run.last())
                .is_some_and(|(b, a)| follows(a.frame, b.frame));
            if !joins {
                split(&run, frames, &mut out);
                run.clear();
            }
            run.extend(shot);
        }
        split(&run, frames, &mut out);
    }
    out.sort_by_key(|b: &Bracket| {
        let first = b.frames[0];
        (frames[first].taken, first)
    });
    out
}

/// The frames that might be of a bracket by what the index holds, in the
/// order given: those whose exposure differs from the frame before's or
/// after's, close enough in time and at the same focal length, and the
/// frame either side of them, which [`group`] looks at too.
pub fn changing(frames: &[Frame]) -> Vec<usize> {
    let mut out: BTreeSet<usize> = BTreeSet::new();
    for order in by_camera(frames) {
        for (i, pair) in order.windows(2).enumerate() {
            let (a, b) = (&frames[pair[0]], &frames[pair[1]]);
            let steps = a
                .stops()
                .zip(b.stops())
                .is_some_and(|(a, b)| (a - b).abs() >= SAID_STEP);
            if steps && !a.apart && !b.apart && same_focal(a, b) && within(a, b, SAID_GAP) {
                out.extend(&order[i.saturating_sub(1)..(i + 3).min(order.len())]);
            }
        }
    }
    out.into_iter().filter(|&i| !frames[i].apart).collect()
}

/// Each camera's frames that have a time, in the order they were taken.
/// A second's frames are put in order by its fraction only when all of
/// them say it.
fn by_camera(frames: &[Frame]) -> Vec<Vec<usize>> {
    let mut cameras: BTreeMap<&str, Vec<usize>> = BTreeMap::new();
    for (i, f) in frames.iter().enumerate() {
        if f.taken.is_some() {
            cameras.entry(&f.camera).or_default().push(i);
        }
    }
    cameras
        .into_values()
        .map(|mut order| {
            let unsaid: HashSet<Option<i64>> = order
                .iter()
                .filter(|&&i| frames[i].milliseconds.is_none())
                .map(|&i| frames[i].taken)
                .collect();
            order.sort_by_key(|&i| {
                let f = &frames[i];
                (
                    f.taken,
                    f.milliseconds.filter(|_| !unsaid.contains(&f.taken)),
                )
            });
            order
        })
        .collect()
}

/// Whether `b`, the frame after `a`, may be of one bracket with it.
fn follows(a: &Frame, b: &Frame) -> bool {
    fn differ<T: PartialEq>(a: &Option<T>, b: &Option<T>) -> bool {
        a.as_ref().zip(b.as_ref()).is_some_and(|(a, b)| a != b)
    }
    a.said == b.said
        && a.said != Some(false)
        && same_focal(a, b)
        && !differ(&a.serial, &b.serial)
        && !differ(&a.orientation, &b.orientation)
        && a.aperture.is_some() == b.aperture.is_some()
        && a.iso.is_some() == b.iso.is_some()
        && within(
            a,
            b,
            if a.said.is_some() {
                SAID_GAP
            } else {
                GUESS_GAP
            },
        )
}

/// Whether two frames are at one focal length, to a hundredth of it; two
/// that both name none are.
fn same_focal(a: &Frame, b: &Frame) -> bool {
    match (a.focal, b.focal) {
        (Some(a), Some(b)) => (a - b).abs() <= 0.01 * a.max(b),
        (None, None) => true,
        _ => false,
    }
}

/// Whether `b` was taken no more than `gap` seconds after `a` was done.
/// A camera stamps a frame at its start or at its end, so the longer of
/// the two exposures is what may stand between the stamps, with a tenth
/// over it (a nominal 30 s is 32), and twice from a second up, for the
/// dark frame a camera may shoot after a long one.
fn within(a: &Frame, b: &Frame, gap: f64) -> bool {
    let (Some(from), Some(to)) = (a.taken, b.taken) else {
        return false;
    };
    let t = a.shutter.unwrap_or(0.0).max(b.shutter.unwrap_or(0.0));
    between(a, from, b, to) <= gap + if t >= 1.0 { 2.1 * t } else { 1.1 * t }
}

/// The seconds from `a`'s stamp to `b`'s, taken at `from` and `to`, by
/// their fractions where both say one.
fn between(a: &Frame, from: i64, b: &Frame, to: i64) -> f64 {
    let whole = to.saturating_sub(from) as f64;
    match (a.milliseconds, b.milliseconds) {
        (Some(x), Some(y)) => whole + (f64::from(y) - f64::from(x)) / 1000.0,
        _ => whole,
    }
}

/// Whether each frame started no more than `gap` seconds after the last
/// was done, for frames the camera does not say are bracketed. Beside a
/// long exposure [`within`] leaves time to turn a dial, so here every
/// stamp is taken to be a start, or every one an end, and no dark frame
/// is allowed for. Where `sure`, it must hold both ways: rising exposures
/// stamped at their starts would else pass as stamped at their ends.
fn prompt(shots: &[Shot], gap: f64, sure: bool) -> bool {
    let holds = |starts: bool| {
        shots.windows(2).all(|w| {
            let (a, b) = (w[0].frame, w[1].frame);
            let t = if starts { a.shutter } else { b.shutter }.unwrap_or(0.0);
            a.taken
                .zip(b.taken)
                .is_some_and(|(from, to)| between(a, from, b, to) <= gap + 1.1 * t)
        })
    };
    if sure {
        holds(true) && holds(false)
    } else {
        holds(true) || holds(false)
    }
}

/// A run cut into the brackets that take most of it, a larger one before
/// two smaller (its frames' count squared is its worth) and an earlier one
/// before a later. Of `0 - + 0`, the three are a bracket and the last
/// frame none, not two pairs.
fn split(run: &[Shot], frames: &[Frame], out: &mut Vec<Bracket>) {
    // From each frame on: the most that can be had, and the length of the
    // bracket to take there, 0 for none.
    let mut best = vec![(0usize, 0usize); run.len() + 1];
    for i in (0..run.len()).rev() {
        best[i] = (best[i + 1].0, 0);
        for n in 2..=MOST.min(run.len() - i) {
            let worth = n * n + best[i + n].0;
            if worth >= best[i].0 && is_bracket(run, i, n) {
                best[i] = (worth, n);
            }
        }
    }
    let mut i = 0;
    while i < run.len() {
        let n = best[i].1;
        if n > 0 {
            let of: Vec<usize> = run[i..i + n].iter().map(|s| s.at).collect();
            let exposures: Vec<Option<f64>> = of.iter().map(|&f| frames[f].exposure()).collect();
            out.push(Bracket {
                middle: of[greycard_core::merge::middle(&exposures)],
                frames: of,
            });
        }
        i += n.max(1);
    }
}

/// Whether the `n` frames of `run` from `from` are one bracket.
fn is_bracket(run: &[Shot], from: usize, n: usize) -> bool {
    let shots = &run[from..from + n];
    let said = shots[0].frame.said.is_some();
    // Each frame's place among the exposures, the darkest 0.
    let mut dark: Vec<usize> = (0..n).collect();
    dark.sort_by(|&a, &b| shots[a].stops.total_cmp(&shots[b].stops));
    let mut places = vec![0; n];
    for (place, &i) in dark.iter().enumerate() {
        places[i] = place;
    }
    let step = (shots[dark[n - 1]].stops - shots[dark[0]].stops) / (n - 1) as f64;
    let least = if said { SAID_STEP } else { GUESS_STEP };
    let even = dark.windows(2).all(|w| {
        let s = shots[w[1]].stops - shots[w[0]].stops;
        s >= least && (s - step).abs() <= EVEN
    });
    even && step <= MOST_STEP
        && usual(&places)
        && if said {
            exposures_said(shots, step, &places)
        } else {
            guessed(run, from, n, step, &places)
        }
}

/// Whether the camera's word is of the exposure. EXIF's may be of another
/// bracket ([`Frame::any_kind`]), so where the frames say how they were
/// set and that was not stepped ([`stepped`]), the order must be one that
/// neither the light nor a camera's widening range makes: three frames or
/// more, two thirds of a stop apart, the middle one first.
fn exposures_said(shots: &[Shot], step: f64, places: &[usize]) -> bool {
    let told = |s: &Shot| s.frame.any_kind && s.frame.bias.is_some() && s.frame.program.is_some();
    !shots.iter().all(told)
        || stepped(shots, step)
        || (places.len() > 2 && step >= GUESS_STEP && !one_way(places))
}

/// Whether exposures only rise or only fall.
fn one_way(places: &[usize]) -> bool {
    places.is_sorted() || places.iter().rev().is_sorted()
}

/// Whether a camera shoots a bracket in this order, the darkest exposure
/// 0: darkest to brightest or back; or the middle one first (either of an
/// even count's two), then the rest darkest to brightest or back, or
/// nearest the middle first, or one side of it outward and then the other.
fn usual(places: &[usize]) -> bool {
    if one_way(places) {
        return true;
    }
    let (first, rest) = (places[0], &places[1..]);
    if first != (places.len() - 1) / 2 && first != places.len() / 2 {
        return false;
    }
    let outward = |s: &[usize]| s.is_sorted_by_key(|p| p.abs_diff(first));
    let sides = rest
        .iter()
        .position(|&p| (p < first) != (rest[0] < first))
        .unwrap_or(rest.len());
    let (one, other) = rest.split_at(sides);
    let one_side = other.iter().all(|&p| (p < first) != (rest[0] < first));
    one_way(rest) || outward(rest) || (one_side && outward(one) && outward(other))
}

/// What frames the camera does not say are bracketed must show beside a
/// bracket's shape: that the exposure was stepped and not metered, and,
/// where the order is one a dial turned makes, that nobody had time to
/// turn it and that the run did not come to it or go on from it.
fn guessed(run: &[Shot], from: usize, n: usize, step: f64, places: &[usize]) -> bool {
    let shots = &run[from..from + n];
    if !stepped(shots, step) {
        return false;
    }
    if n > 2 && !one_way(places) {
        return prompt(shots, GUESS_GAP, false);
    }
    let quick = if n > 2 {
        prompt(shots, RISING_GAP, true)
    } else {
        // Whole seconds cannot say half of one, nor can a fraction a
        // camera always writes as zero; and two bodies of one model shot
        // at once make pairs, so the body must be known.
        let all = |f: &dyn Fn(&Frame) -> bool| shots.iter().all(|s| f(s.frame));
        all(&|f| f.milliseconds.is_some() && f.serial.is_some())
            && !all(&|f| f.milliseconds == Some(0))
            && prompt(shots, PAIR_GAP, true)
    };
    // The frame before at the first's exposure, or a step before it, is a
    // run whose exposure was changed on the way; so with the frame after.
    let toward = if places[0] == 0 { step } else { -step };
    let level = |s: Option<&Shot>, stops: f64| s.is_some_and(|s| (s.stops - stops).abs() <= EVEN);
    let before = from.checked_sub(1).and_then(|i| run.get(i));
    let after = run.get(from + n);
    let (first, last) = (shots[0].stops, shots[n - 1].stops);
    let part_of_more = level(before, first)
        || level(before, first - toward)
        || level(after, last)
        || level(after, last + toward);
    quick && !part_of_more
}

/// Whether the frames' exposures were stepped, not metered: each frame's
/// compensation asks for the exposure it got; or the exposure was manual
/// and the shutter alone or the aperture alone moved. An ISO that moved
/// in manual with no compensation asking is the camera's own.
fn stepped(shots: &[Shot], step: f64) -> bool {
    // Under half a step, so that a third of a stop asks for something.
    let near = FOLLOWS.min(step / 2.0);
    let first = &shots[0];
    let all = |f: &dyn Fn(&Shot) -> bool| shots.iter().all(f);
    let asked = all(&|s| {
        s.frame
            .bias
            .zip(first.frame.bias)
            .is_some_and(|(b, a)| ((b - a) - (s.stops - first.stops)).abs() <= near)
    });
    let still = |of: &dyn Fn(&Frame) -> Option<f64>| {
        all(&|s| match (of(s.frame), of(first.frame)) {
            (Some(a), Some(b)) => (a / b).log2().abs() < 0.1,
            (a, b) => a == b,
        })
    };
    asked
        || (all(&|s| s.frame.program == Some(1))
            && still(&|f| f.iso.map(f64::from))
            && (still(&|f| f.shutter) || still(&|f| f.aperture)))
}

/// One frame of a folder as the index holds it for the brackets.
#[derive(Debug, Clone, PartialEq)]
pub struct Row {
    /// As the index keys it.
    pub path: PathBuf,
    /// The content hash, which a stack's reference keeps.
    pub hash: String,
    /// The frame [`group`] takes: from the index alone until
    /// [`brackets_in`] reads the file's head.
    pub frame: Frame,
    /// Another frame's picture, and no frame of its own here.
    pub beside: Option<Beside>,
}

/// What a file that stands for a raw beside it is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Beside {
    /// Its picture or its DNG, or an export of ours.
    Copy,
    /// A DNG merged from it and others.
    Merge,
}

/// One bracket's rows, as [`Bracket`] has them.
#[derive(Debug, Clone, PartialEq)]
pub struct Shots {
    /// In the order they were taken.
    pub rows: Vec<Row>,
    /// The middle exposure's place in `rows`.
    pub middle: usize,
}

/// What [`brackets_in`] found.
#[derive(Debug, Default)]
pub struct Found {
    /// In the order they were taken.
    pub brackets: Vec<Shots>,
    /// How many files' heads were read.
    pub read: usize,
}

impl Library {
    /// The frames directly in one folder (canonical, as the index keys
    /// it), the missing left out, by name. A file that is another frame's
    /// picture has no time: a picture or a DNG with a camera raw's name
    /// beside it, an export of ours, and a merged DNG named after a raw
    /// beside it (`X-HDR.dng`).
    fn bracket_rows(&self, folder: &Path) -> Result<Vec<Row>> {
        let sql = format!(
            "SELECT files.path, files.hash, files.taken_at, files.shutter, files.aperture, \
             files.iso, files.exposure_bias, files.program, files.focal, files.camera, \
             files.bracket IS NOT NULL, coalesce(files.made_from, '') <> '', \
             coalesce(files.mosaic, '') = 'none' FROM files \
             WHERE files.folder = ?1 AND files.missing_since IS NULL{} ORDER BY files.name",
            self.frames_only_in_folder()
        );
        let mut stmt = self.conn.prepare_cached(&sql)?;
        let rows = stmt.query_map(params![path_bytes(folder)], |r| {
            let taken: Option<String> = r.get(2)?;
            let frame = Frame {
                // A date with no time cannot be seconds from another.
                taken: taken
                    .filter(|t| t.len() > 10)
                    .and_then(|t| greycard_core::exif::seconds_of(&t)),
                shutter: r.get(3)?,
                aperture: r.get(4)?,
                iso: r.get(5)?,
                bias: r.get(6)?,
                program: r.get(7)?,
                focal: r.get(8)?,
                camera: r.get::<_, Option<String>>(9)?.unwrap_or_default(),
                apart: r.get(10)?,
                ..Frame::default()
            };
            let row = Row {
                path: path_from_bytes(&r.get::<_, Vec<u8>>(0)?),
                hash: r.get(1)?,
                frame,
                beside: None,
            };
            Ok((row, r.get::<_, bool>(11)?, r.get::<_, bool>(12)?))
        })?;
        let mut rows = rows.collect::<rusqlite::Result<Vec<_>>>()?;
        let stem = |p: &Path| p.file_stem().map(|s| s.to_string_lossy().to_lowercase());
        let is_dng = |p: &Path| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("dng"));
        let is_raw = |p: &Path| greycard_core::decode::is_raw_path(p);
        let raws: HashSet<(String, bool)> = rows
            .iter()
            .filter(|(r, ..)| is_raw(&r.path))
            .filter_map(|(r, ..)| Some((stem(&r.path)?, is_dng(&r.path))))
            .collect();
        let raw = |stem: &str, dng: bool| raws.contains(&(stem.to_string(), dng));
        for (row, export, flat) in &mut rows {
            let Some(stem) = stem(&row.path) else {
                continue;
            };
            let merged = *flat
                && is_dng(&row.path)
                && stem
                    .match_indices('-')
                    .any(|(at, _)| raw(&stem[..at], false) || raw(&stem[..at], true));
            let twin = (is_dng(&row.path) || !is_raw(&row.path)) && raw(&stem, false)
                || !is_raw(&row.path) && raw(&stem, true);
            if merged {
                row.beside = Some(Beside::Merge);
            } else if *export || twin {
                row.beside = Some(Beside::Copy);
            }
            if row.beside.is_some() {
                row.frame.taken = None;
            }
        }
        Ok(rows.into_iter().map(|(r, ..)| r).collect())
    }
}

/// The exposure brackets of one folder of the index (canonical): the
/// frames that might be of one ([`changing`]) have their files' heads read
/// on `threads` threads, then [`group`]. A frame `leave` says yes to (one
/// already in a stack) is in none, and splits a run it stands in. `beat`
/// is called after each head read, from the reading threads, so a caller
/// can tell a long run from one stuck on a file that stopped answering.
/// Nothing is written to the index.
pub fn brackets_in(
    lib: &Library,
    folder: &Path,
    leave: &dyn Fn(&Path) -> bool,
    beat: &(dyn Fn() + Sync),
    threads: usize,
) -> Result<Found> {
    let mut rows = lib.bracket_rows(folder)?;
    for row in &mut rows {
        row.frame.apart |= leave(&row.path);
    }
    let frames = |rows: &[Row]| rows.iter().map(|r| r.frame.clone()).collect::<Vec<_>>();
    let wanted = changing(&frames(&rows));
    let read = wanted.len();
    let on = || {
        beat();
        true
    };
    take_heads(&mut rows, &wanted, &on, threads);
    let brackets = shots(&rows, group(&frames(&rows)));
    let said = brackets
        .iter()
        .filter(|b| b.rows[0].frame.said.is_some())
        .count();
    log::info!(
        "{}: {} exposure brackets in {} frames, {said} by the camera's word; {read} heads read",
        folder.display(),
        brackets.len(),
        rows.len(),
    );
    Ok(Found { brackets, read })
}

/// What [`brackets_of`] found in one group of frames.
#[derive(Debug, Default)]
pub struct Of {
    /// In the order they were taken.
    pub brackets: Vec<Shots>,
    /// The group's frames in no bracket, those the index does not hold
    /// among them. A raw's own JPEG or DNG is no frame of its own, and is
    /// not named.
    pub rest: Vec<PathBuf>,
    /// The DNGs that may be merged from these brackets: those in the
    /// group, and those in the folder named after a bracket's frame. What
    /// each was merged from, its own tag says.
    pub merged: Vec<PathBuf>,
}

/// The exposure brackets of each of `groups`, some frames of one folder of
/// the index each (paths as it keys them), as [`brackets_in`] finds a
/// folder's: a group's frames are looked at as if the folder's others were
/// in stacks, so no bracket takes a frame of two groups. An uneven bracket
/// that [`group`] has in pieces is one here ([`joined`]). The folder's rows
/// are read once, and each file's head once. `go_on` is asked after each
/// head read, from the reading threads: at no, the rest are not read, and
/// what is returned is of no use.
pub fn brackets_of(
    lib: &Library,
    folder: &Path,
    groups: &[HashSet<PathBuf>],
    go_on: &(dyn Fn() -> bool + Sync),
    threads: usize,
) -> Result<Vec<Of>> {
    let mut rows = lib.bracket_rows(folder)?;
    let frames = |rows: &[Row], group: &HashSet<PathBuf>| -> Vec<Frame> {
        rows.iter()
            .map(|r| Frame {
                apart: r.frame.apart || !group.contains(&r.path),
                ..r.frame.clone()
            })
            .collect()
    };
    let wanted: BTreeSet<usize> = groups
        .iter()
        .flat_map(|g| changing(&frames(&rows, g)))
        .collect();
    let wanted: Vec<usize> = wanted.into_iter().collect();
    take_heads(&mut rows, &wanted, go_on, threads);
    let found: Vec<Of> = groups
        .iter()
        .map(|group| {
            let of = frames(&rows, group);
            let brackets = shots(&rows, joined(self::group(&of), &of));
            let stem = |p: &Path| p.file_stem().map(|s| s.to_string_lossy().to_lowercase());
            let mut rest = group.clone();
            let mut stems = HashSet::new();
            for row in brackets.iter().flat_map(|b| &b.rows) {
                rest.remove(&row.path);
                stems.extend(stem(&row.path));
            }
            let mut merged = Vec::new();
            for row in rows.iter().filter(|r| r.beside.is_some()) {
                let ours = rest.remove(&row.path);
                let named = || {
                    stem(&row.path).is_some_and(|s| {
                        s.match_indices('-').any(|(at, _)| stems.contains(&s[..at]))
                    })
                };
                if row.beside == Some(Beside::Merge) && (ours || named()) {
                    merged.push(row.path.clone());
                }
            }
            let mut rest: Vec<PathBuf> = rest.into_iter().collect();
            rest.sort();
            Of {
                brackets,
                rest,
                merged,
            }
        })
        .collect();
    log::info!(
        "{}: {} exposure brackets in {} groups of frames; {} heads read",
        folder.display(),
        found.iter().map(|o| o.brackets.len()).sum::<usize>(),
        groups.len(),
        wanted.len(),
    );
    Ok(found)
}

/// `found`, the brackets of `frames`, those that are pieces of one made
/// one: an uneven bracket (exposures set by hand) may come out of [`group`] as an even one and a pair, or
/// as two pairs. Two shot one right after the other are pieces of one when
/// one of them has no exposure within the other's range. Of two brackets
/// each has, whatever the light did between them.
fn joined(found: Vec<Bracket>, frames: &[Frame]) -> Vec<Bracket> {
    /// Rounded shutter speeds, in stops.
    const NEAR: f64 = 0.1;
    let stops = |b: &Bracket| -> Vec<f64> {
        let of = b.frames.iter().filter_map(|&i| frames[i].stops());
        of.collect()
    };
    let within = |a: &[f64], b: &[f64]| {
        let low = b.iter().copied().fold(f64::INFINITY, f64::min) - NEAR;
        let high = b.iter().copied().fold(f64::NEG_INFINITY, f64::max) + NEAR;
        a.iter().any(|s| (low..=high).contains(s))
    };
    let mut out: Vec<Bracket> = Vec::new();
    for b in found {
        if let Some(a) = out.last_mut()
            && a.frames.len() + b.frames.len() <= MOST
            && let Some((&last, &first)) = a.frames.last().zip(b.frames.first())
            && frames[last].camera == frames[first].camera
            && follows(&frames[last], &frames[first])
            && !(within(&stops(a), &stops(&b)) && within(&stops(&b), &stops(a)))
        {
            a.frames.extend(b.frames);
            let exposures: Vec<Option<f64>> =
                a.frames.iter().map(|&i| frames[i].exposure()).collect();
            a.middle = a.frames[greycard_core::merge::middle(&exposures)];
        } else {
            out.push(b);
        }
    }
    out
}

/// The `brackets` found among the frames of `rows`, as their rows.
fn shots(rows: &[Row], brackets: Vec<Bracket>) -> Vec<Shots> {
    brackets
        .into_iter()
        .map(|b| Shots {
            middle: b.frames.iter().position(|&i| i == b.middle).unwrap_or(0),
            rows: b.frames.iter().map(|&i| rows[i].clone()).collect(),
        })
        .collect()
}

/// What the index lacks, read from the heads of rows `wanted` into them.
fn take_heads(
    rows: &mut [Row],
    wanted: &[usize],
    go_on: &(dyn Fn() -> bool + Sync),
    threads: usize,
) {
    for (i, (probe, noted)) in read_heads(rows, wanted, go_on, threads) {
        let f = &mut rows[i].frame;
        f.milliseconds = probe.milliseconds;
        f.serial = probe.body_serial;
        f.orientation = Some(probe.orientation);
        // `ExposureMode` says no more than how the exposure was set where
        // it is not 2, so the maker's note goes first.
        f.said = noted.or((probe.exposure_mode == Some(AUTO_BRACKET)).then_some(true));
        f.any_kind = noted.is_none();
        // An index from before it kept these has none until a pass over
        // the folder reads them.
        f.bias = f.bias.or(probe.taking.bias);
        f.program = f.program.or(probe.taking.program);
    }
}

/// EXIF `ExposureMode`'s number for a frame of an auto bracket.
const AUTO_BRACKET: u16 = 2;

/// What a file's head says: its probe, and its maker's word of a bracket.
type Head = (greycard_core::decode::Probe, Option<bool>);

/// The heads of rows `wanted`, read on up to `threads` threads until
/// `go_on`, asked after each, says no; a file that will not say is left
/// out, at debug.
fn read_heads(
    rows: &[Row],
    wanted: &[usize],
    go_on: &(dyn Fn() -> bool + Sync),
    threads: usize,
) -> Vec<(usize, Head)> {
    let next = AtomicUsize::new(0);
    let out = Mutex::new(Vec::with_capacity(wanted.len()));
    std::thread::scope(|s| {
        for _ in 0..threads.clamp(1, wanted.len().max(1)) {
            s.spawn(|| {
                while let Some(&i) = wanted.get(next.fetch_add(1, Ordering::Relaxed)) {
                    let path = &rows[i].path;
                    let probe = if greycard_core::picture::is_picture_path(path) {
                        greycard_core::picture::probe_path(path)
                    } else {
                        // The pieces the index reads: most formats' ends
                        // are the whole file.
                        greycard_core::decode::probe_pieces_counted(path).map(|(probe, _)| probe)
                    };
                    match probe {
                        Ok(probe) => {
                            let noted = greycard_core::decode::exposure_bracket_path(path)
                                .unwrap_or_else(|e| {
                                    log::debug!("{}: its bracket: {e}", path.display());
                                    None
                                });
                            out.lock().expect("heads").push((i, (probe, noted)));
                        }
                        Err(e) => log::debug!("{}: its head: {e}", path.display()),
                    }
                    if !go_on() {
                        break;
                    }
                }
            });
        }
    });
    out.into_inner().expect("heads")
}

#[cfg(test)]
mod tests;
