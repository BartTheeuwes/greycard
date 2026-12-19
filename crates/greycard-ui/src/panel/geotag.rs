//! The Geotag from GPX sheet (jessolmstead/greycard#318): the frames
//! chosen placed on a GPX track by when they were taken.
//!
//! The sheet asks for the track (one GPX file or several, joined), the
//! zone the camera's clock was set to (this computer's, taken at each
//! frame's own date, or a fixed one), a correction for a clock that was
//! off, how near in time a point must be, and whether a frame with a
//! position already takes the track's. As each is changed it shows what
//! Geotag would do: how many frames match, how many are outside the
//! track and stay as they are, how many keep a position they have, and
//! each frame's line. Nothing is written until Geotag, and the run is
//! one step for culling's undo, each frame its own place
//! (`browser::set_meta_each`).
//!
//! The matching is `greycard_edit_io::geotag`'s; a frame's capture time
//! is its camera's, moved by its shift (`panel::time_shift`), and
//! whether it has a position is what the window shows
//! (`panel::position::shown`): set here, its XMP's, or its camera's.

use std::collections::BTreeSet;
use std::path::PathBuf;
use std::rc::Rc;

use greycard_edit::meta::{Change, Position};
use greycard_edit_io::geotag::{self, Frame, Outcome, Settings, Tally, WITHIN, WITHINS};
use greycard_edit_io::gpx::{self, Track};
use slint::{ComponentHandle, ModelRc, VecModel};

use crate::panel::browser::{chosen_frames, file_name};
use crate::panel::position::{Look, shown};
use crate::versions::Key;
use crate::worker::Worker;
use crate::{App, GeotagRow, STATE, Shared, State, chooser, tr};

/// The most frames the sheet lists a line for: past it, the counts
/// speak for the rest.
const ROWS_SHOWN: usize = 200;

/// The sheet's question while it is up.
#[derive(Debug)]
pub(crate) struct Asked {
    frames: Vec<Chosen>,
    /// The tracks chosen, joined; none until one reads.
    track: Option<Track>,
    /// The plan as the sheet shows it now: one outcome a frame.
    plan: Vec<Outcome>,
    /// The frames whose lines were clicked to leave them out, by their
    /// place among `frames`: kept through every change of the fields,
    /// so a zone tried or Replace turned on does not put them back.
    left_out: BTreeSet<usize>,
    /// Which ask this is (`Positions::geotag_asks`), and whether the
    /// frames' files are still being read for it off the window's
    /// thread ([`read_frames`]): nothing is planned until they land.
    generation: u64,
    reading: bool,
}

impl Asked {
    /// The sheet's question about `frames`, over `track`, nothing yet
    /// planned.
    fn new(frames: Vec<Chosen>, track: Option<Track>) -> Asked {
        Asked {
            frames,
            track,
            plan: Vec::new(),
            left_out: BTreeSet::new(),
            generation: 0,
            reading: false,
        }
    }
}

/// A frame whose files the sheet has yet to read, off the window's
/// thread: its XMP, for another tool's position, unless the window
/// keeps it already; and its head, for its camera's time, where neither
/// the window nor the index has it. None under a root that is
/// offline.
#[derive(Debug)]
struct Unread {
    /// Its place among the sheet's frames, and its file's.
    frame: usize,
    file: usize,
    path: PathBuf,
    xmp: bool,
    head: bool,
}

/// What was read of an [`Unread`] frame.
#[derive(Debug)]
struct Read {
    frame: usize,
    file: usize,
    path: PathBuf,
    /// Another tool's position in its XMP, when the XMP was read.
    gps: Option<Option<Position>>,
    /// Its camera's time, the index's form, when its head was read.
    head: Option<Option<String>>,
}

impl Unread {
    /// The files read, as asked. Slow on a share: never on the
    /// window's thread.
    fn read(self) -> Read {
        let head = self
            .head
            .then(|| greycard_library::export_record::probe_of(&self.path))
            .map(|probe| {
                probe
                    .as_ref()
                    .and_then(|p| p.taken.as_deref())
                    .and_then(greycard_library::normalize_taken)
            });
        Read {
            gps: self
                .xmp
                .then(|| greycard_edit_io::xmp::gps_beside(&self.path)),
            head,
            frame: self.frame,
            file: self.file,
            path: self.path,
        }
    }
}

/// One frame as the sheet asks about it.
#[derive(Debug)]
struct Chosen {
    key: Key,
    name: String,
    /// Its capture time, its shift on it, as `geotag::utc_of` takes it.
    taken: Option<i64>,
    /// Its capture time in the index's form, for its line.
    time: String,
    /// The position it has already, as the window shows it: set here,
    /// its XMP's, or its camera's.
    had: Option<Position>,
}

/// How far a replaced position may move, in meters, before its line is
/// marked: past a street's width, further than a phone's or a camera's
/// GPS wanders, so a move this far is a different place, not the same
/// one fixed better.
const FAR: f64 = 50.0;

/// A distance along the ground as a line says it: whole meters under a
/// kilometer, then kilometers to a tenth.
fn distance_words(meters: f64) -> String {
    if meters < 999.5 {
        // Geotag from GPX menu: a distance along the ground, in meters
        tr!("{meters} m", meters = meters.round() as i64)
    } else {
        // Geotag from GPX menu: a distance along the ground, in
        // kilometers to a tenth
        tr!("{km} km", km = format!("{:.1}", meters / 1000.0))
    }
}

/// How far a frame's position moves under `outcome`, in meters, from the
/// one it had: for a frame Geotag places over a position, or one that
/// keeps its own, the track's place against it; none for any other.
fn moved_by(had: Option<Position>, outcome: Option<&Outcome>) -> Option<f64> {
    let found = match outcome? {
        Outcome::Placed {
            found,
            replacing: true,
        }
        | Outcome::Kept(found) => found,
        _ => return None,
    };
    Some(geotag::distance(had?, found.position))
}

/// Whether `outcome` replaces a position with one further than [`FAR`].
fn moves_far(had: Option<Position>, outcome: Option<&Outcome>) -> bool {
    matches!(
        outcome,
        Some(Outcome::Placed {
            replacing: true,
            ..
        })
    ) && moved_by(had, outcome).is_some_and(|m| m > FAR)
}

/// The zones offered, after "Same as this machine": minutes east of UTC.
fn zones() -> Vec<i32> {
    geotag::zones()
}

/// The list's place for this computer's zone, where the sheet opens.
const THIS_COMPUTER: i32 = 0;
/// The list's place of the first fixed zone.
const FIXED_FROM: usize = 1;

/// The zones' names as the sheet's list shows them: this computer's
/// first, then the fixed ones west to east.
fn zone_names() -> Vec<slint::SharedString> {
    // Camera time zone list: the first entry, the zone this machine's
    // clock is set to, its summer time on each frame's own date
    std::iter::once(tr!("Same as this machine"))
        .chain(zones().into_iter().map(geotag::zone_name))
        .map(Into::into)
        .collect()
}

/// A tolerance as the sheet's list and its lines say it.
fn within_words(secs: i64) -> String {
    // Geotag from GPX menu: a time in whole minutes, in the Match within
    // list and in a frame's line
    tr!("{minutes} min", minutes = secs / 60)
}

/// How far a frame was from its nearest point, in words.
fn gap_words(ms: i64) -> String {
    let secs = (ms + 500) / 1000;
    if secs < 60 {
        // Geotag from GPX menu: a frame's line, how far in time it was
        // taken from the track's nearest point
        tr!("{seconds} s from the nearest point", seconds = secs)
    } else {
        tr!(
            // Geotag from GPX menu: a frame's line, how far in time it was
            // taken from the track's nearest point, in minutes
            "{minutes} min from the nearest point",
            minutes = (secs + 30) / 60
        )
    }
}

/// This computer's zone at the wall time `local` (seconds, read as
/// though UTC), in seconds east of UTC: its summer time where the date
/// has one. A wall time a clock change skips is read at the zone just
/// before it.
fn local_offset(local: i64) -> i64 {
    use chrono::{Local, Offset, TimeZone};
    let Some(naive) = chrono::DateTime::from_timestamp(local, 0).map(|d| d.naive_utc()) else {
        return 0;
    };
    let offset = Local
        .offset_from_local_datetime(&naive)
        .earliest()
        .unwrap_or_else(|| Local.offset_from_utc_datetime(&naive));
    i64::from(offset.fix().local_minus_utc())
}

/// A frame's capture time from its camera's, `camera` (the index's
/// form), with file `file`'s shift on it: as `geotag::utc_of` takes it,
/// and as its line says it.
fn taken_of(st: &State, file: usize, camera: Option<&str>) -> (Option<i64>, String) {
    let shift = st.sidecars.get(file).map_or(0, |s| s.meta.time_shift);
    let taken = camera
        .and_then(greycard_core::exif::seconds_of)
        .map(|s| s.saturating_add(shift));
    let time = camera
        .and_then(|c| crate::panel::time_shift::moved_time(c, shift))
        .unwrap_or_default();
    (taken, time)
}

/// The frame menu's item: the sheet over the selection, its sidecars
/// read first so a frame standing in from its row says its own
/// position. It opens on what the window knows; the files it lacks
/// (each frame's XMP, and the head of one whose camera time it lacks)
/// are read off the window's thread, which on a share takes a while,
/// and nothing is planned until they land ([`landed`]).
pub(crate) fn ask(state: &Rc<Shared>, app: &App) {
    let (generation, unread) = {
        let mut st = state.borrow_mut();
        let Some(unread) = open(&mut st, app) else {
            return;
        };
        (st.sheets.position.geotag_asks, unread)
    };
    read_frames(state, app, generation, unread);
}

/// [`ask`]'s sheet put up over what the window knows of the selection,
/// and the files it has yet to read; none when there is no frame to
/// geotag.
fn open(st: &mut State, app: &App) -> Option<Vec<Unread>> {
    let asked_cells = chosen_frames(st);
    let cells = crate::rows::writable_frames(st, app, &asked_cells);
    let files = st.files_of(&cells);
    if files.is_empty() {
        return None;
    }
    let mut unread = Vec::new();
    let mut frames: Vec<Chosen> = Vec::new();
    for f in files {
        let Some(key) = st.file_cell(f).and_then(|c| st.key_of(c)) else {
            continue;
        };
        let path = st.files[f].clone();
        let offline = st.views.library.offline.iter().any(|r| path.starts_with(r));
        let camera = crate::panel::time_shift::camera_time_known(st, f);
        let (taken, time) = taken_of(st, f, camera.as_deref());
        let chosen = Chosen {
            key,
            name: file_name(&path),
            taken,
            time,
            had: shown(st, f, Look::Kept),
        };
        let xmp = !offline && !crate::panel::position::beside_kept(st, &path);
        let head = !offline && camera.is_none();
        if xmp || head {
            unread.push(Unread {
                frame: frames.len(),
                file: f,
                path,
                xmp,
                head,
            });
        }
        frames.push(chosen);
    }
    app.set_geotag_title(
        match frames.len() {
            // Geotag from GPX menu: its title over one frame, by name
            1 => tr!("Geotag {name} from GPX", name = frames[0].name),
            // Geotag from GPX menu: its title over several frames
            n => tr!("Geotag {n} frame from GPX" | "Geotag {n} frames from GPX" % n),
        }
        .into(),
    );
    app.set_geotag_track(String::new().into());
    app.set_geotag_zones(ModelRc::new(VecModel::from(zone_names())));
    app.set_geotag_zone_index(THIS_COMPUTER);
    app.set_geotag_correction(crate::panel::time_shift::field(0).into());
    let withins: Vec<slint::SharedString> =
        WITHINS.iter().map(|&s| within_words(s).into()).collect();
    app.set_geotag_withins(ModelRc::new(VecModel::from(withins)));
    app.set_geotag_within_index(WITHINS.iter().position(|&s| s == WITHIN).unwrap_or(0) as i32);
    app.set_geotag_replace(false);
    st.sheets.position.geotag_asks += 1;
    st.sheets.position.geotag = Some(Asked {
        generation: st.sheets.position.geotag_asks,
        reading: !unread.is_empty(),
        ..Asked::new(frames, None)
    });
    show(st, app);
    app.set_geotag_open(true);
    Some(unread)
}

/// The files `unread` read on a thread of their own, and landed on the
/// sheet of ask `generation` when they are.
#[cfg(not(test))]
fn read_frames(state: &Rc<Shared>, app: &App, generation: u64, unread: Vec<Unread>) {
    if unread.is_empty() {
        return;
    }
    let app_weak = app.as_weak();
    let spawned = std::thread::Builder::new()
        .name("greycard geotag reads".into())
        .spawn(move || {
            let read: Vec<Read> = unread.into_iter().map(Unread::read).collect();
            let _ = slint::invoke_from_event_loop(move || {
                let (Some(app), Some(state)) =
                    (app_weak.upgrade(), STATE.with(|s| s.borrow().clone()))
                else {
                    return;
                };
                landed(&mut state.borrow_mut(), &app, generation, read);
            });
        });
    // With no thread to read on, the sheet plans on what it has.
    if let Err(e) = spawned {
        tracing::warn!("geotag reads: {e}");
        landed(&mut state.borrow_mut(), app, generation, Vec::new());
    }
}

/// A test reads them where it stands, and lands them at once.
#[cfg(test)]
fn read_frames(state: &Rc<Shared>, app: &App, generation: u64, unread: Vec<Unread>) {
    let read = unread.into_iter().map(Unread::read).collect();
    landed(&mut state.borrow_mut(), app, generation, read);
}

/// The frames' files read for ask `generation`, landed: another tool's
/// position kept for the window as a read of its own keeps it, a camera
/// time kept for the time shift's info line, and each frame's line and
/// the plan made again. A sheet asked for again since, or closed, lets
/// them go, and so does a frame whose file has moved in the list.
fn landed(st: &mut State, app: &App, generation: u64, read: Vec<Read>) {
    if st
        .sheets
        .position
        .geotag
        .as_ref()
        .is_none_or(|a| a.generation != generation)
    {
        return;
    }
    for r in read {
        if st.files.get(r.file) != Some(&r.path) {
            continue;
        }
        if let Some(gps) = r.gps {
            crate::panel::position::keep_beside(st, r.path.clone(), gps);
        }
        let had = shown(st, r.file, Look::Kept);
        let camera = match &r.head {
            Some(Some(taken)) => {
                crate::panel::time_shift::seed(st, r.file, taken.clone());
                Some(taken.clone())
            }
            _ => crate::panel::time_shift::camera_time_kept(st, r.file),
        };
        let (taken, time) = taken_of(st, r.file, camera.as_deref());
        let Some(chosen) = st
            .sheets
            .position
            .geotag
            .as_mut()
            .and_then(|a| a.frames.get_mut(r.frame))
        else {
            continue;
        };
        chosen.had = had;
        chosen.taken = taken;
        chosen.time = time;
    }
    if let Some(asked) = st.sheets.position.geotag.as_mut() {
        asked.reading = false;
    }
    show(st, app);
}

/// The tolerance the sheet's list is on, in seconds.
fn within_of(app: &App) -> i64 {
    usize::try_from(app.get_geotag_within_index())
        .ok()
        .and_then(|i| WITHINS.get(i).copied())
        .unwrap_or(WITHIN)
}

/// The zone the sheet's list is on: None for this computer's, else
/// seconds east of UTC.
fn zone_of(app: &App) -> Option<i64> {
    usize::try_from(app.get_geotag_zone_index())
        .ok()
        .and_then(|i| zones().get(i.checked_sub(FIXED_FROM)?).copied())
        .map(|m| i64::from(m) * 60)
}

/// The sheet's words, its lines, and its button, from its fields.
pub(crate) fn show(st: &mut State, app: &App) {
    let Some(asked) = st.sheets.position.geotag.as_mut() else {
        return;
    };
    let within = within_of(app);
    let correction = crate::panel::time_shift::parse_delta(&app.get_geotag_correction());
    let refusal = match (&asked.track, correction) {
        // Geotag from GPX menu: why Geotag is off, in red under the fields
        (None, _) => tr!("Choose a GPX track to match the frames to."),
        (_, None) => tr!("Type the difference as +1:00:00 or -0:05:00, or as 1h, 5m, -30s"),
        _ => String::new(),
    };
    let frames: Vec<Frame> = asked
        .frames
        .iter()
        .map(|c| Frame {
            taken: c.taken,
            has_position: c.had.is_some(),
        })
        .collect();
    let fixed = zone_of(app);
    let zone = |local| fixed.unwrap_or_else(|| local_offset(local));
    // Nothing is planned on frames whose files are still being read.
    asked.plan = match (&asked.track, correction) {
        (Some(track), Some(correction)) if !asked.reading => {
            let settings = Settings {
                correction,
                within,
                replace: app.get_geotag_replace(),
            };
            let mut plan = geotag::plan(&frames, track, zone, &settings);
            geotag::leave_out(&mut plan, asked.left_out.iter().copied());
            plan
        }
        _ => Vec::new(),
    };
    let tally = Tally::of(&asked.plan);
    let summary = if asked.plan.is_empty() {
        String::new()
    } else {
        let mut matched = tr!(
            // Geotag from GPX menu: the summary's first line, how many of
            // the frames chosen fall on the track
            "{n} of {m} frames matches." | "{n} of {m} frames match." % tally.matched,
            m = tally.frames
        );
        if tally.outside > 0 {
            matched.push(' ');
            matched.push_str(&tr!(
                // Geotag from GPX menu: the summary's first line, after
                // the count above: the frames no point of the track is
                // near enough to
                "{n} is outside the track and stays as it is."
                    | "{n} are outside the track and stay as they are." % tally.outside
            ));
        }
        let already = match (tally.already, app.get_geotag_replace()) {
            (0, _) => matched,
            (n, false) => format!(
                "{matched}\n{}",
                tr!(
                    // Geotag from GPX menu: a summary line; of the frames
                    // that match, those that have a position and keep it
                    "{n} of them has a position already and keeps it."
                        | "{n} of them have positions already and keep them." % n
                )
            ),
            (n, true) => format!(
                "{matched}\n{}",
                tr!(
                    // Geotag from GPX menu: a summary line; of the frames
                    // that match, those whose position the track's replaces
                    "{n} of them has a position already, which will be replaced."
                        | "{n} of them have positions already, which will be replaced." % n
                )
            ),
        };
        let left = match tally.left_out {
            0 => already,
            n => format!(
                "{already}\n{}",
                tr!(
                    // Geotag from GPX menu: a summary line, the frames whose
                    // lines were clicked to leave them out
                    "{n} frame left out by hand stays as it is."
                        | "{n} frames left out by hand stay as they are." % n
                )
            ),
        };
        // Over every frame, past the lines shown.
        let far = asked
            .frames
            .iter()
            .zip(&asked.plan)
            .filter(|&(c, o)| moves_far(c.had, Some(o)))
            .count();
        match far {
            0 => left,
            n => format!(
                "{left}\n{}",
                tr!(
                    // Geotag from GPX menu: a summary line, the positions the
                    // track's would move further than a distance ({d}, as
                    // "50 m"); their frames' lines turn red
                    "{n} replaced position moves more than {d}; its line is in red."
                        | "{n} replaced positions move more than {d}; their lines are in red." % n,
                    d = distance_words(FAR)
                )
            ),
        }
    };
    let rows: Vec<GeotagRow> = asked
        .frames
        .iter()
        .enumerate()
        .take(ROWS_SHOWN)
        .map(|(i, c)| GeotagRow {
            name: c.name.clone().into(),
            time: c.time.clone().into(),
            off: matches!(asked.plan.get(i), Some(Outcome::Outside | Outcome::Untimed)),
            will: matches!(asked.plan.get(i), Some(Outcome::Placed { .. })),
            left: matches!(asked.plan.get(i), Some(Outcome::LeftOut(_))),
            far: moves_far(c.had, asked.plan.get(i)),
            said: match (asked.plan.get(i), moved_by(c.had, asked.plan.get(i))) {
                (None, _) => String::new(),
                (
                    Some(Outcome::Placed {
                        found,
                        replacing: false,
                    }),
                    _,
                ) => gap_words(found.gap),
                (
                    Some(Outcome::Placed {
                        found,
                        replacing: true,
                    }),
                    Some(m),
                ) => tr!(
                    // Geotag from GPX menu: a frame's line; {gap} is the time
                    // from the nearest point, {d} a distance
                    "{gap}; moves its position {d}",
                    gap = gap_words(found.gap),
                    d = distance_words(m)
                ),
                (
                    Some(Outcome::Placed {
                        found,
                        replacing: true,
                    }),
                    None,
                ) => tr!(
                    // Geotag from GPX menu: a frame's line; {gap} is the time
                    // from the nearest point
                    "{gap}; replaces its position",
                    gap = gap_words(found.gap)
                ),
                (Some(Outcome::Kept(_)), Some(m)) => tr!(
                    // Geotag from GPX menu: a frame's line, a frame that keeps
                    // the position it has, a distance ({d}) from the track's
                    "keeps its position, {d} from the track's",
                    d = distance_words(m)
                ),
                // Geotag from GPX menu: a frame's line, a frame that keeps
                // the position it has
                (Some(Outcome::Kept(_)), None) => tr!("keeps its position"),
                // Geotag from GPX menu: a frame's line, a frame left out by
                // a click on its line
                (Some(Outcome::LeftOut(_)), _) => tr!("left out; click to put back"),
                (Some(Outcome::Outside), _) => tr!(
                    // Geotag from GPX menu: a frame's line; {t} is the Match
                    // within time, as "5 min"
                    "no point within {t}",
                    t = within_words(within)
                ),
                // Geotag from GPX menu: a frame's line, a frame whose camera
                // wrote no time it was taken
                (Some(Outcome::Untimed), _) => tr!("no capture time"),
            }
            .into(),
        })
        .collect();
    app.set_geotag_refusal(refusal.into());
    app.set_geotag_summary(summary.into());
    app.set_geotag_rows(ModelRc::new(VecModel::from(rows)));
    app.set_geotag_count(tally.placed as i32);
    app.set_geotag_ready(tally.placed > 0);
}

/// Choose files...: the GPX files picked read on a thread of their own,
/// whichever thread the chooser answers on (the window's, on some
/// platforms), and taken into the sheet.
pub(crate) fn choose(st: &State, app: &App) {
    let start = st
        .sheets
        .position
        .geotag
        .as_ref()
        .and_then(|a| a.frames.first())
        .and_then(|c| c.key.path.parent().map(PathBuf::from))
        .unwrap_or_else(|| dirs::home_dir().unwrap_or_else(|| PathBuf::from("/")));
    let app_weak = app.as_weak();
    chooser::choose_open_many(
        // The file chooser's title, from the Geotag from GPX menu
        tr!("Choose GPX tracks"),
        start,
        (
            // The file chooser's filter name for GPX files
            tr!("GPX tracks"),
            vec!["*.gpx".into(), "*.GPX".into()],
        ),
        move |chosen| {
            let spawned = std::thread::Builder::new()
                .name("greycard gpx read".into())
                .spawn(move || {
                    let read = chosen.map(|paths| {
                        paths
                            .into_iter()
                            .map(|p| {
                                let track = Track::read_file(&p);
                                (p, track)
                            })
                            .collect::<Vec<_>>()
                    });
                    let _ = slint::invoke_from_event_loop(move || {
                        let Some(app) = app_weak.upgrade() else {
                            return;
                        };
                        let Some(state) = STATE.with(|s| s.borrow().clone()) else {
                            return;
                        };
                        took(&mut state.borrow_mut(), &app, read);
                    });
                });
            if let Err(e) = spawned {
                tracing::warn!("gpx read: {e}");
            }
        },
    );
}

/// The tracks read for the sheet: joined in place of any before, and
/// the line under Choose files... saying what was read, over what span
/// of time in UTC, and what would not. A cancel keeps what was there.
fn took(
    st: &mut State,
    app: &App,
    read: anyhow::Result<Vec<(PathBuf, Result<Track, gpx::Error>)>>,
) {
    let Some(asked) = st.sheets.position.geotag.as_mut() else {
        return;
    };
    let read = match read {
        Ok(read) if read.is_empty() => return,
        Ok(read) => read,
        Err(e) => {
            tracing::warn!("file chooser: {e:#}");
            app.set_geotag_track(chooser::chooser_failed(&e).into());
            return;
        }
    };
    let mut names = Vec::new();
    let mut failed = Vec::new();
    let mut tracks = Vec::new();
    for (path, track) in read {
        let name = file_name(&path);
        match track {
            Ok(track) => {
                names.push(name);
                tracks.push(track);
            }
            // Why goes to the log: the parser's words, or the system's,
            // are no sentence of the window's.
            Err(e) => {
                tracing::warn!("{}: {e}", path.display());
                failed.push(tr!(
                    // Geotag from GPX menu: the line beside Choose files...,
                    // a GPX file that could not be read
                    "{name} could not be read; see the log",
                    name = name
                ));
            }
        }
    }
    let track = (!tracks.is_empty()).then(|| Track::joined(tracks));
    let mut words = match &track {
        Some(t) => tr!(
            // Geotag from GPX menu: the line beside Choose files...; the
            // GPX files read, by name, their points, and the time they
            // span ({span})
            "{names} · {n} point · {span}" | "{names} · {n} points · {span}" % t.points(),
            names = names.join(", "),
            span = t.span().map(span_words).unwrap_or_default()
        ),
        None => String::new(),
    };
    if !failed.is_empty() {
        if !words.is_empty() {
            words.push_str("; ");
        }
        words.push_str(&failed.join("; "));
    }
    if track.is_some() {
        asked.track = track;
    }
    app.set_geotag_track(words.into());
    show(st, app);
}

/// A track's span in UTC, from its first point's time to its last's,
/// the day said once when both fall on it.
fn span_words(span: (i64, i64)) -> String {
    let (from, to) = geotag::span_ends(span);
    // Geotag from GPX menu: the time a GPX track spans; {from} is a date
    // and time, {to} a time, or a date and time on another day
    tr!("{from} to {to} UTC", from = from, to = to)
}

/// The sheet answered: Geotag (`yes`) places every frame the plan
/// places, as one step, and closes it; Cancel closes it. A Geotag with
/// nothing to place keeps it up.
pub(crate) fn answered(state: &Rc<Shared>, app: &App, worker: &Rc<Worker>, yes: bool) {
    let (placed, already): (Vec<(Key, Position)>, Already) = {
        let mut st = state.borrow_mut();
        if yes {
            show(&mut st, app);
            if !app.get_geotag_ready() {
                return;
            }
        }
        let Some(asked) = st.sheets.position.geotag.take() else {
            app.set_geotag_open(false);
            return;
        };
        if !yes {
            app.set_geotag_open(false);
            return;
        }
        let already = Already::of(&asked.plan);
        let placed = asked
            .frames
            .into_iter()
            .zip(asked.plan)
            .filter_map(|(c, o)| match o {
                Outcome::Placed { found, .. } => Some((c.key, found.position)),
                _ => None,
            })
            .collect();
        (placed, already)
    };
    app.set_geotag_open(false);
    if placed.is_empty() {
        return;
    }
    let (keys, positions): (Vec<Key>, Vec<Position>) = placed.into_iter().unzip();
    crate::rows::request(
        state,
        app,
        worker,
        keys,
        crate::rows::Scope::File,
        crate::rows::Request::Position,
        Box::new(move |state, app, _, at| {
            let changes: Vec<(usize, Change)> = at
                .into_iter()
                .zip(positions)
                .filter_map(|(c, p)| Some((c?, Change::Position(Some(p)))))
                .collect();
            let n = changes.len();
            let next = {
                let mut st = state.borrow_mut();
                crate::panel::browser::set_meta_each(&mut st, app, &changes)
            };
            if let Some(row) = next {
                app.invoke_select(row as i32);
            }
            app.set_status(geotagged_words(n, already).into());
        }),
    );
}

/// Of the frames a geotag found on the track that had a position
/// already, how many took the track's and how many kept their own.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
struct Already {
    replaced: usize,
    kept: usize,
}

impl Already {
    fn of(plan: &[Outcome]) -> Already {
        plan.iter().fold(Already::default(), |mut a, o| {
            match o {
                Outcome::Placed {
                    replacing: true, ..
                } => a.replaced += 1,
                Outcome::Kept(_) => a.kept += 1,
                _ => {}
            }
            a
        })
    }
}

/// What the status line says once a geotag has placed `n` frames: the
/// count, and what became of the positions the frames had, so a run
/// that kept or replaced some says so after the sheet has gone.
fn geotagged_words(n: usize, already: Already) -> String {
    // Status line, after a geotag: the frames given a position
    let mut words = tr!("geotagged {n} frame" | "geotagged {n} frames" % n);
    if already.replaced > 0 {
        words.push_str(&tr!(
            // Status line, after a geotag, glued after the count: of the
            // frames geotagged, those whose position was replaced
            "; {n} had a position, now replaced"
                | "; {n} had positions, now replaced" % already.replaced
        ));
    }
    if already.kept > 0 {
        words.push_str(&tr!(
            // Status line, after a geotag, glued after the count: the
            // frames on the track that kept the position they had
            "; {n} kept the position it had" | "; {n} kept the positions they had" % already.kept
        ));
    }
    words
}

/// A click on frame `row`'s line: a frame the geotag would place is
/// left out, and one left out put back; any other line, which the
/// geotag leaves as it is anyway, does nothing.
pub(crate) fn row_clicked(st: &mut State, app: &App, row: usize) {
    let Some(asked) = st.sheets.position.geotag.as_mut() else {
        return;
    };
    match asked.plan.get(row) {
        Some(Outcome::Placed { .. }) => {
            asked.left_out.insert(row);
        }
        Some(Outcome::LeftOut(_)) => {
            asked.left_out.remove(&row);
        }
        _ => return,
    }
    show(st, app);
}

pub(crate) fn install(app: &App, state: &Rc<Shared>, worker: &Rc<Worker>) {
    {
        let (state, app_weak) = (state.clone(), app.as_weak());
        app.on_geotag_row_clicked(move |row| {
            if let (Some(app), Ok(row)) = (app_weak.upgrade(), usize::try_from(row)) {
                row_clicked(&mut state.borrow_mut(), &app, row);
            }
        });
    }
    {
        let (state, app_weak) = (state.clone(), app.as_weak());
        app.on_geotag_asked(move || {
            if let Some(app) = app_weak.upgrade() {
                ask(&state, &app);
            }
        });
    }
    {
        let (state, app_weak) = (state.clone(), app.as_weak());
        app.on_geotag_choose(move || {
            if let Some(app) = app_weak.upgrade() {
                choose(&state.borrow(), &app);
            }
        });
    }
    {
        let (state, app_weak) = (state.clone(), app.as_weak());
        app.on_geotag_edited(move || {
            if let Some(app) = app_weak.upgrade() {
                show(&mut state.borrow_mut(), &app);
            }
        });
    }
    {
        let (state, worker, app_weak) = (state.clone(), worker.clone(), app.as_weak());
        app.on_geotag_answered(move |yes| {
            if let Some(app) = app_weak.upgrade() {
                answered(&state, &app, &worker, yes);
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::panel::cull::enter_cull;
    use crate::testing::{folder, state_for, window};
    use greycard_edit_io::gpx::Point;
    use slint::Model;

    /// A track through a day at 10:00 UTC, a point a minute for an hour,
    /// east along the equator a thousandth of a degree a minute.
    fn walk() -> Track {
        let ten = greycard_core::exif::seconds_of("2026-11-21 10:00:00").unwrap();
        Track::new([(0..=60)
            .map(|m| Point {
                at: (ten + m * 60) * 1000,
                position: Position::new(0.0, f64::from(m as i32) / 1000.0, None).unwrap(),
            })
            .collect::<Vec<_>>()])
    }

    /// The list's place of the fixed zone `minutes` east of UTC.
    fn fixed(minutes: i32) -> i32 {
        (FIXED_FROM + zones().iter().position(|&z| z == minutes).unwrap()) as i32
    }

    /// A frame at `time`; one that `has_position` has the walk's
    /// start, the equator at the meridian.
    fn chosen(name: &str, time: Option<&str>, has_position: bool) -> Chosen {
        Chosen {
            key: Key::file(name),
            name: name.into(),
            taken: time.and_then(greycard_core::exif::seconds_of),
            time: time.unwrap_or_default().into(),
            had: has_position.then(|| Position::new(0.0, 0.0, None).unwrap()),
        }
    }

    /// The sheet's preview over a track: the counts, each frame's line,
    /// and the button, as the zone, the correction, the tolerance and
    /// Replace move; a correction that does not read, and no track,
    /// leave it off.
    #[test]
    fn the_preview_counts_and_lines_follow_the_fields() {
        let app = window(1);
        let (state, _worker) = state_for(&app, folder(1));
        app.set_geotag_zones(ModelRc::new(VecModel::from(zone_names())));
        app.set_geotag_withins(ModelRc::new(VecModel::from(
            WITHINS
                .iter()
                .map(|&s| within_words(s).into())
                .collect::<Vec<slint::SharedString>>(),
        )));
        let utc_plus_1 = fixed(60);
        app.set_geotag_zone_index(utc_plus_1);
        app.set_geotag_within_index(WITHINS.iter().position(|&s| s == WITHIN).unwrap() as i32);
        app.set_geotag_correction("+0:00:00".into());
        app.set_geotag_replace(false);
        state.borrow_mut().sheets.position.geotag = Some(Asked::new(
            vec![
                chosen("a.tif", Some("2026-11-21 11:30:00"), false),
                chosen("b.tif", Some("2026-11-21 11:10:20"), true),
                chosen("c.tif", Some("2026-11-21 13:00:00"), false),
                chosen("d.tif", None, false),
            ],
            None,
        ));
        show(&mut state.borrow_mut(), &app);
        assert!(!app.get_geotag_ready());
        assert!(app.get_geotag_refusal().contains("GPX track"));

        state
            .borrow_mut()
            .sheets
            .position
            .geotag
            .as_mut()
            .unwrap()
            .track = Some(walk());
        show(&mut state.borrow_mut(), &app);
        assert_eq!(
            app.get_geotag_summary(),
            "2 of 4 frames match. 2 are outside the track and stay as they are.\n\
             1 of them has a position already and keeps it."
        );
        let said: Vec<String> = (0..4)
            .map(|i| app.get_geotag_rows().row_data(i).unwrap().said.to_string())
            .collect();
        assert_eq!(
            said,
            [
                "0 s from the nearest point",
                // Its own at the meridian, the track's 10:10:20 a
                // hundredth of a degree east of it.
                "keeps its position, 1.1 km from the track's",
                "no point within 5 min",
                "no capture time"
            ]
        );
        assert_eq!(app.get_geotag_count(), 1);
        assert!(app.get_geotag_ready());
        // The lines of frames left as they are stand out.
        let off: Vec<bool> = (0..4)
            .map(|i| app.get_geotag_rows().row_data(i).unwrap().off)
            .collect();
        assert_eq!(off, [false, false, true, true]);

        // Replace: the frame with a position takes the track's.
        app.set_geotag_replace(true);
        show(&mut state.borrow_mut(), &app);
        assert_eq!(app.get_geotag_count(), 2);
        assert!(app.get_geotag_summary().contains("will be replaced"));
        // Further than 50 m: its line says how far and is marked, and
        // the summary counts it. Its 10:10:20 lies between the points at
        // 10:10 and 10:11, 20 s from the nearer.
        let b = app.get_geotag_rows().row_data(1).unwrap();
        assert_eq!(
            b.said.as_str(),
            "20 s from the nearest point; moves its position 1.1 km"
        );
        assert!(b.far);
        assert!(
            app.get_geotag_summary()
                .contains("1 replaced position moves more than 50 m"),
            "{}",
            app.get_geotag_summary()
        );
        // Left out, it moves nothing, and nothing is marked.
        app.invoke_geotag_row_clicked(1);
        assert!(!app.get_geotag_rows().row_data(1).unwrap().far);
        assert!(!app.get_geotag_summary().contains("more than"));
        app.invoke_geotag_row_clicked(1);
        // A clock two hours fast, corrected, brings c on.
        app.set_geotag_correction("-2:00:00".into());
        show(&mut state.borrow_mut(), &app);
        let c = app.get_geotag_rows().row_data(2).unwrap().said.to_string();
        assert_eq!(c, "0 s from the nearest point");
        // A correction that does not read leaves Geotag off.
        app.set_geotag_correction("soon".into());
        show(&mut state.borrow_mut(), &app);
        assert!(!app.get_geotag_ready());
        assert!(app.get_geotag_refusal().contains("+1:00:00"));
    }

    /// Geotag places the frames the plan places, as one step culling's
    /// undo takes back whole; Cancel places nothing.
    #[test]
    fn geotag_places_the_frames_in_one_step_and_undo_takes_it_back() {
        let app = window(3);
        let (state, _worker) = state_for(&app, folder(3));
        app.invoke_select(0);
        state.borrow_mut().views.picked = vec![0, 1, 2];
        enter_cull(&mut state.borrow_mut(), &app, 0);
        app.invoke_geotag_asked();
        assert!(app.get_geotag_open());
        // No camera times under these: stand some in, and the track.
        {
            let mut st = state.borrow_mut();
            let asked = st.sheets.position.geotag.as_mut().unwrap();
            asked.frames[0].taken = greycard_core::exif::seconds_of("2026-11-21 10:05:00");
            asked.frames[1].taken = greycard_core::exif::seconds_of("2026-11-21 10:30:30");
            asked.track = Some(walk());
        }
        app.set_geotag_zone_index(fixed(0));
        app.invoke_geotag_edited();
        assert_eq!(app.get_geotag_count(), 2);
        // Cancel: nothing.
        app.invoke_geotag_answered(false);
        assert!(!app.get_geotag_open());
        let positions = |st: &State| -> Vec<Option<Position>> {
            st.sidecars
                .iter()
                .map(|s| s.meta.position.and_then(greycard_edit::meta::Place::at))
                .collect()
        };
        assert_eq!(positions(&state.borrow()), [None, None, None]);

        app.invoke_geotag_asked();
        {
            let mut st = state.borrow_mut();
            let asked = st.sheets.position.geotag.as_mut().unwrap();
            asked.frames[0].taken = greycard_core::exif::seconds_of("2026-11-21 10:05:00");
            asked.frames[1].taken = greycard_core::exif::seconds_of("2026-11-21 10:30:30");
            asked.track = Some(walk());
        }
        app.set_geotag_zone_index(fixed(0));
        app.invoke_geotag_edited();
        app.invoke_geotag_answered(true);
        assert!(!app.get_geotag_open());
        let placed = positions(&state.borrow());
        assert_eq!(placed[0], Position::new(0.0, 0.005, None));
        assert_eq!(placed[1], Position::new(0.0, 0.0305, None));
        assert_eq!(placed[2], None, "no capture time");
        assert_eq!(app.get_status().as_str(), "geotagged 2 frames");
        app.invoke_undo();
        assert_eq!(positions(&state.borrow()), [None, None, None]);
    }

    /// The sheet opens on what the window knows, and each frame's XMP
    /// and head are read off the window's thread: until they land
    /// nothing is planned, a read for a sheet asked for again since is
    /// let go, and once landed another tool's position in the XMP is the
    /// frame's, kept for the window.
    #[test]
    fn the_frames_files_are_read_off_the_window_and_landed() {
        let dir =
            std::env::temp_dir().join(format!("greycard-geotag-reads-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let raw = dir.join("IMG_0001.CR3");
        std::fs::write(&raw, b"raw").unwrap();
        std::fs::write(
            greycard_edit_io::xmp::short_path(&raw),
            r#"<x:xmpmeta xmlns:x="adobe:ns:meta/"><rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#"><rdf:Description rdf:about="" xmlns:exif="http://ns.adobe.com/exif/1.0/" exif:GPSLatitude="50,49.776720N" exif:GPSLongitude="0,51.426240W"/></rdf:RDF></x:xmpmeta>"#,
        )
        .unwrap();
        let app = window(1);
        let (state, _worker) = state_for(&app, vec![raw.clone()]);
        app.invoke_select(0);
        // The METADATA line read the XMP of the frame on screen as it
        // was chosen; let that go, as for a frame chosen and not shown.
        crate::panel::position::moved(&mut state.borrow_mut(), &[0]);
        app.set_geotag_zones(ModelRc::new(VecModel::from(zone_names())));
        app.set_geotag_within_index(WITHINS.iter().position(|&s| s == WITHIN).unwrap() as i32);
        let unread = open(&mut state.borrow_mut(), &app).expect("a frame to geotag");
        assert_eq!(unread.len(), 1);
        assert!(unread[0].xmp && unread[0].head, "no row, nothing kept");
        let generation = state.borrow().sheets.position.geotag_asks;
        {
            let mut st = state.borrow_mut();
            let asked = st.sheets.position.geotag.as_mut().unwrap();
            assert!(asked.reading);
            assert_eq!(asked.frames[0].had, None, "nothing read yet");
            asked.frames[0].taken = greycard_core::exif::seconds_of("2026-11-21 10:05:00");
            asked.track = Some(walk());
        }
        app.set_geotag_zone_index(fixed(0));
        app.set_geotag_correction("+0:00:00".into());
        show(&mut state.borrow_mut(), &app);
        assert!(!app.get_geotag_ready(), "nothing planned while reading");
        assert_eq!(app.get_geotag_summary(), "");

        let read: Vec<Read> = unread.into_iter().map(Unread::read).collect();
        landed(&mut state.borrow_mut(), &app, generation - 1, Vec::new());
        assert!(
            state
                .borrow()
                .sheets
                .position
                .geotag
                .as_ref()
                .unwrap()
                .reading,
            "an older ask's read is let go"
        );
        landed(&mut state.borrow_mut(), &app, generation, read);
        let here = Position::new(50.829612, -0.857104, None);
        {
            let st = state.borrow();
            let asked = st.sheets.position.geotag.as_ref().unwrap();
            assert!(!asked.reading);
            assert_eq!(asked.frames[0].had, here, "the XMP's position");
            assert!(crate::panel::position::beside_kept(&st, &raw), "kept");
        }
        // The frame has no camera time to land: stand one in again.
        state
            .borrow_mut()
            .sheets
            .position
            .geotag
            .as_mut()
            .unwrap()
            .frames[0]
            .taken = greycard_core::exif::seconds_of("2026-11-21 10:05:00");
        show(&mut state.borrow_mut(), &app);
        assert!(
            app.get_geotag_summary().contains("has a position already"),
            "{}",
            app.get_geotag_summary()
        );
        drop(state);
        crate::testing::remove_dir_retry(&dir);
    }

    /// The track line says each file read, the points, and the span in
    /// UTC, so a camera's times can be laid against it by eye.
    #[test]
    fn the_track_line_says_its_span_in_utc() {
        let app = window(1);
        let (state, _worker) = state_for(&app, folder(1));
        state.borrow_mut().sheets.position.geotag = Some(Asked::new(
            vec![chosen("a.tif", Some("2026-11-21 11:30:00"), false)],
            None,
        ));
        took(
            &mut state.borrow_mut(),
            &app,
            Ok(vec![(PathBuf::from("/walks/walk.gpx"), Ok(walk()))]),
        );
        assert_eq!(
            app.get_geotag_track(),
            "walk.gpx · 61 points · 2026-11-21 10:00:00 to 11:00:00 UTC"
        );
    }

    /// A file that would not read is named on the track line, and why
    /// goes to the log alone.
    #[test]
    fn a_track_that_would_not_read_is_named_and_why_is_logged() {
        let app = window(1);
        let (state, _worker) = state_for(&app, folder(1));
        state.borrow_mut().sheets.position.geotag = Some(Asked::new(
            vec![chosen("a.tif", Some("2026-11-21 11:30:00"), false)],
            None,
        ));
        took(
            &mut state.borrow_mut(),
            &app,
            Ok(vec![
                (PathBuf::from("/walks/walk.gpx"), Ok(walk())),
                (PathBuf::from("/walks/bad.gpx"), Err(gpx::Error::NoPoints)),
            ]),
        );
        assert_eq!(
            app.get_geotag_track(),
            "walk.gpx · 61 points · 2026-11-21 10:00:00 to 11:00:00 UTC; \
             bad.gpx could not be read; see the log"
        );
    }

    /// A click on a line Geotag writes leaves its frame out, and a click
    /// on it again puts it back; a line it leaves as it is anyway takes
    /// no click. A frame left out stays out as the fields change, Replace
    /// turned on included, and the count and the summary follow.
    #[test]
    fn a_click_on_a_line_leaves_its_frame_out_and_again_puts_it_back() {
        let app = window(1);
        let (state, _worker) = state_for(&app, folder(1));
        app.set_geotag_zones(ModelRc::new(VecModel::from(zone_names())));
        app.set_geotag_zone_index(fixed(0));
        app.set_geotag_within_index(WITHINS.iter().position(|&s| s == WITHIN).unwrap() as i32);
        app.set_geotag_correction("+0:00:00".into());
        app.set_geotag_replace(false);
        state.borrow_mut().sheets.position.geotag = Some(Asked::new(
            vec![
                chosen("a.tif", Some("2026-11-21 10:05:00"), false),
                chosen("b.tif", Some("2026-11-21 10:30:00"), true),
                chosen("c.tif", Some("2026-11-21 13:00:00"), false),
            ],
            Some(walk()),
        ));
        show(&mut state.borrow_mut(), &app);
        let lines = |app: &App| -> Vec<(bool, bool)> {
            (0..3)
                .map(|i| {
                    let r = app.get_geotag_rows().row_data(i).unwrap();
                    (r.will, r.left)
                })
                .collect()
        };
        assert_eq!(lines(&app), [(true, false), (false, false), (false, false)]);
        assert_eq!(app.get_geotag_count(), 1);

        app.invoke_geotag_row_clicked(0);
        assert_eq!(lines(&app)[0], (false, true));
        assert_eq!(app.get_geotag_count(), 0);
        assert!(!app.get_geotag_ready());
        assert!(app.get_geotag_summary().contains("left out by hand"));
        // A line kept, or off the track, takes no click.
        app.invoke_geotag_row_clicked(1);
        app.invoke_geotag_row_clicked(2);
        assert_eq!(lines(&app), [(false, true), (false, false), (false, false)]);

        // Replace on: b is written, a stays out until clicked back.
        app.set_geotag_replace(true);
        show(&mut state.borrow_mut(), &app);
        assert_eq!(lines(&app), [(false, true), (true, false), (false, false)]);
        app.invoke_geotag_row_clicked(0);
        assert_eq!(lines(&app), [(true, false), (true, false), (false, false)]);
        assert_eq!(app.get_geotag_count(), 2);
        assert!(!app.get_geotag_summary().contains("left out"));
    }

    /// After a geotag the status line says how many frames were placed,
    /// and of those found that had a position, how many took the
    /// track's and how many kept their own.
    #[test]
    fn a_geotag_says_what_became_of_the_positions_there_were() {
        let found = geotag::Match {
            position: Position::new(0.0, 0.0, None).unwrap(),
            gap: 0,
        };
        let plan = [
            Outcome::Placed {
                found,
                replacing: false,
            },
            Outcome::Placed {
                found,
                replacing: true,
            },
            Outcome::Kept(found),
            Outcome::Kept(found),
            Outcome::Outside,
            Outcome::Untimed,
        ];
        let already = Already::of(&plan);
        assert_eq!(
            already,
            Already {
                replaced: 1,
                kept: 2
            }
        );
        assert_eq!(
            geotagged_words(2, already),
            "geotagged 2 frames; 1 had a position, now replaced; \
             2 kept the positions they had"
        );
        assert_eq!(geotagged_words(1, Already::default()), "geotagged 1 frame");
    }

    /// A distance reads in meters under a kilometer and in kilometers to
    /// a tenth past it; a replaced position is marked only past 50 m,
    /// and a frame keeping its own, or placed where it had none, never.
    #[test]
    fn a_move_is_said_in_meters_and_marked_past_fifty() {
        assert_eq!(distance_words(3.4), "3 m");
        assert_eq!(distance_words(999.4), "999 m");
        assert_eq!(distance_words(999.6), "1.0 km");
        assert_eq!(distance_words(12_345.0), "12.3 km");
        let found = |lon| geotag::Match {
            position: Position::new(0.0, lon, None).unwrap(),
            gap: 0,
        };
        let had = Position::new(0.0, 0.0, None);
        let replaces = |lon| Outcome::Placed {
            found: found(lon),
            replacing: true,
        };
        // A ten-thousandth of a degree is 11 m; a thousandth, 111 m.
        assert!(!moves_far(had, Some(&replaces(0.0001))));
        assert!(moves_far(had, Some(&replaces(0.001))));
        assert!(!moves_far(had, Some(&Outcome::Kept(found(0.001)))));
        let fresh = Outcome::Placed {
            found: found(0.001),
            replacing: false,
        };
        assert!(!moves_far(None, Some(&fresh)));
        assert_eq!(moved_by(None, Some(&fresh)), None);
        let m = moved_by(had, Some(&Outcome::Kept(found(0.001)))).unwrap();
        assert!((m - 111.2).abs() < 0.1, "{m}");
    }

    #[test]
    fn a_gap_and_a_tolerance_read_as_they_are_said() {
        assert_eq!(gap_words(0), "0 s from the nearest point");
        assert_eq!(gap_words(2_400), "2 s from the nearest point");
        assert_eq!(gap_words(59_400), "59 s from the nearest point");
        assert_eq!(gap_words(150_000), "3 min from the nearest point");
        assert_eq!(within_words(300), "5 min");
        assert_eq!(within_words(3600), "60 min");
        assert_eq!(zone_names()[0], "Same as this machine");
        assert_eq!(zone_names()[fixed(0) as usize], "UTC");
        assert_eq!(zone_names().len(), zones().len() + FIXED_FROM);
    }
}
