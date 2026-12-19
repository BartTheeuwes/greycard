//! Where a frame was, from when it was taken and a track
//! (jessolmstead/greycard#318): what the Geotag from GPX sheet
//! previews and then writes.
//!
//! A camera's clock keeps no zone, so a frame's capture time is a wall
//! clock: greycard reads it as seconds as though it were UTC
//! (`greycard_core::exif::seconds_of`), the frame's shift already on
//! it. A geotag adds the sheet's clock correction, then takes off the
//! camera's zone at that wall time (the caller's to say, since "this
//! computer's" zone depends on the date), and looks the moment up on
//! the track, whose times are UTC.
//!
//! The rule, within one segment of the track and never across a break
//! in it: points either side within the tolerance are interpolated;
//! otherwise the nearest within it is taken; otherwise the frame is
//! not on the track. Over several segments an interpolated place wins
//! over a nearest one, and then the smaller gap.

use greycard_edit::meta::Position;

use crate::gpx::{Point, Track};

/// The tolerance a geotag starts at, in seconds: five minutes.
pub const WITHIN: i64 = 5 * 60;

/// The tolerances offered, in seconds, [`WITHIN`] among them.
pub const WITHINS: [i64; 7] = [60, 120, WITHIN, 600, 900, 1800, 3600];

/// The zones a camera's clock is set to, in minutes east of UTC, west
/// first: every half hour from -12:00 to +14:00, and the four on a
/// quarter hour (Nepal's +05:45, Eucla's +08:45, and the Chatham
/// Islands' +12:45 and +13:45).
pub fn zones() -> Vec<i32> {
    let mut zones: Vec<i32> = (-24..=28).map(|half| half * 30).collect();
    zones.extend([5 * 60 + 45, 8 * 60 + 45, 12 * 60 + 45, 13 * 60 + 45]);
    zones.sort_unstable();
    zones
}

/// A zone by name: `UTC`, and `UTC+05:45` or `UTC-03:30` either side.
pub fn zone_name(minutes: i32) -> String {
    if minutes == 0 {
        return "UTC".into();
    }
    let sign = if minutes < 0 { '-' } else { '+' };
    let m = minutes.unsigned_abs();
    format!("UTC{sign}{:02}:{:02}", m / 60, m % 60)
}

/// A moment, in milliseconds since the epoch in UTC, as the sheet says
/// it: `YYYY-MM-DD HH:MM:SS`, the fraction of a second left off.
pub fn utc_words(ms: i64) -> String {
    let t = greycard_core::exif::date_time_at(ms.div_euclid(1000));
    match (t.get(..4), t.get(5..7), t.get(8..)) {
        (Some(y), Some(m), Some(rest)) if t.len() == 19 => format!("{y}-{m}-{rest}"),
        _ => t,
    }
}

/// A track's span ([`Track::span`]) in UTC: its first and last points'
/// times, the last without its day when both fall on the same one. The
/// window puts the words between them.
pub fn span_ends((first, last): (i64, i64)) -> (String, String) {
    let (a, b) = (utc_words(first), utc_words(last));
    let to = match (a.get(..10), b.get(..10), b.get(11..)) {
        (Some(day), Some(other), Some(time)) if day == other => time.to_string(),
        _ => b.clone(),
    };
    (a, to)
}

/// The Earth's mean radius, in metres (IUGG's).
const EARTH_RADIUS: f64 = 6_371_008.8;

/// How far apart `a` and `b` are along the ground, in metres: the great
/// circle on a sphere of the Earth's mean radius (haversine), the
/// altitudes left out. Off from the ellipsoid by under half a percent,
/// which is centimetres at the distances a position replaced moves.
pub fn distance(a: Position, b: Position) -> f64 {
    let (la, lb) = (a.lat().to_radians(), b.lat().to_radians());
    let dlat = lb - la;
    let dlon = (b.lon() - a.lon()).to_radians();
    let h = (dlat / 2.0).sin().powi(2) + la.cos() * lb.cos() * (dlon / 2.0).sin().powi(2);
    2.0 * EARTH_RADIUS * h.sqrt().min(1.0).asin()
}

/// A frame's place on a track, and how far in time it was taken from
/// the nearest point, in milliseconds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Match {
    pub position: Position,
    pub gap: i64,
}

/// Where on `track` the moment `at` (milliseconds since the epoch, in
/// UTC) was, looking no further than `within` milliseconds either side;
/// none when no point is that near.
pub fn locate(track: &Track, at: i64, within: i64) -> Option<Match> {
    track
        .segments()
        .iter()
        .filter_map(|s| in_segment(s, at, within))
        .min_by_key(|&(between, m)| (!between, m.gap))
        .map(|(_, m)| m)
}

/// [`locate`] within one segment, sorted by time; with whether the
/// place lies between two points.
fn in_segment(points: &[Point], at: i64, within: i64) -> Option<(bool, Match)> {
    let next = points.partition_point(|p| p.at <= at);
    let before = next
        .checked_sub(1)
        .map(|i| &points[i])
        .filter(|p| at - p.at <= within);
    let after = points.get(next).filter(|p| p.at - at <= within);
    let found = |p: &Point, gap| Match {
        position: p.position,
        gap,
    };
    match (before, after) {
        (Some(b), _) if b.at == at => Some((true, found(b, 0))),
        (Some(b), Some(a)) => {
            let t = (at - b.at) as f64 / (a.at - b.at) as f64;
            Some((
                true,
                Match {
                    position: between(b.position, a.position, t),
                    gap: (at - b.at).min(a.at - at),
                },
            ))
        }
        (Some(b), None) => Some((false, found(b, at - b.at))),
        (None, Some(a)) => Some((false, found(a, a.at - at))),
        (None, None) => None,
    }
}

/// The place `t` of the way from `a` to `b`, along a straight line in
/// degrees, the short way across the date line. The altitude is
/// interpolated when both have one, else the nearer's.
fn between(a: Position, b: Position, t: f64) -> Position {
    let lerp = |x: f64, y: f64| x + (y - x) * t;
    let mut to = b.lon();
    if to - a.lon() > 180.0 {
        to -= 360.0;
    } else if a.lon() - to > 180.0 {
        to += 360.0;
    }
    let mut lon = lerp(a.lon(), to);
    if lon > 180.0 {
        lon -= 360.0;
    } else if lon < -180.0 {
        lon += 360.0;
    }
    let alt = match (a.alt(), b.alt()) {
        (Some(x), Some(y)) => Some(lerp(x, y)),
        _ if t < 0.5 => a.alt(),
        _ => b.alt(),
    };
    Position::new(lerp(a.lat(), b.lat()), lon, alt).unwrap_or(a)
}

/// The moment a frame was taken, in milliseconds since the epoch in
/// UTC: `taken` (its camera's wall clock as seconds, its shift on it)
/// moved by `correction` seconds, less the camera's zone at that wall
/// time, `zone` giving seconds east of UTC.
pub fn utc_of(taken: i64, correction: i64, zone: impl Fn(i64) -> i64) -> i64 {
    let local = taken.saturating_add(correction);
    local.saturating_sub(zone(local)).saturating_mul(1000)
}

/// A frame as a geotag sees it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Frame {
    /// Its capture time as [`utc_of`] takes it; none when the frame
    /// has none.
    pub taken: Option<i64>,
    /// Whether it has a position already: one set here, its XMP's,
    /// or its camera's.
    pub has_position: bool,
}

/// What the sheet asks for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Settings {
    /// Seconds added to the camera's clock.
    pub correction: i64,
    /// The tolerance, in seconds.
    pub within: i64,
    /// Whether a frame with a position already takes the track's.
    pub replace: bool,
}

/// What a geotag would do to a frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    /// It takes the track's position; `replacing` one it had.
    Placed { found: Match, replacing: bool },
    /// It is on the track and keeps the position it has.
    Kept(Match),
    /// It is on the track and would take the track's position, but was
    /// left out by hand ([`leave_out`]): it stays as it is.
    LeftOut(Match),
    /// No point is near enough its time.
    Outside,
    /// It has no capture time to match by.
    Untimed,
}

/// `plan` with the frames `out` (places in it) left out: each that would
/// take the track's position is [`Outcome::LeftOut`] instead, and any
/// other is as it was, since it takes nothing to leave out.
pub fn leave_out(plan: &mut [Outcome], out: impl IntoIterator<Item = usize>) {
    for i in out {
        if let Some(o) = plan.get_mut(i)
            && let Outcome::Placed { found, .. } = *o
        {
            *o = Outcome::LeftOut(found);
        }
    }
}

/// When each of `frames` was taken, in milliseconds since the epoch in
/// UTC ([`utc_of`]), with the camera's zone at a wall time said by
/// `zone`; none for a frame with no capture time.
pub fn moments(frames: &[Frame], correction: i64, zone: impl Fn(i64) -> i64) -> Vec<Option<i64>> {
    frames
        .iter()
        .map(|f| f.taken.map(|taken| utc_of(taken, correction, &zone)))
        .collect()
}

/// What a geotag would do to each of `frames`, in order, with the
/// camera's zone at a wall time said by `zone`, as [`moments`] takes
/// it.
pub fn plan(
    frames: &[Frame],
    track: &Track,
    zone: impl Fn(i64) -> i64,
    settings: &Settings,
) -> Vec<Outcome> {
    let within = settings.within.saturating_mul(1000);
    frames
        .iter()
        .zip(moments(frames, settings.correction, zone))
        .map(|(f, at)| {
            let Some(at) = at else {
                return Outcome::Untimed;
            };
            match locate(track, at, within) {
                None => Outcome::Outside,
                Some(found) if f.has_position && !settings.replace => Outcome::Kept(found),
                Some(found) => Outcome::Placed {
                    found,
                    replacing: f.has_position,
                },
            }
        })
        .collect()
}

/// A plan counted, for the sheet's lines.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Tally {
    pub frames: usize,
    /// On the track, placed, kept or left out.
    pub matched: usize,
    /// Of those placed or kept, the ones with a position already.
    pub already: usize,
    /// The ones that take the track's position: the button's count.
    pub placed: usize,
    /// On the track and left out by hand.
    pub left_out: usize,
    /// Not on the track, untimed included.
    pub outside: usize,
}

impl Tally {
    pub fn of(outcomes: &[Outcome]) -> Tally {
        outcomes.iter().fold(Tally::default(), |mut t, o| {
            t.frames += 1;
            match o {
                Outcome::Placed { replacing, .. } => {
                    t.matched += 1;
                    t.placed += 1;
                    t.already += usize::from(*replacing);
                }
                Outcome::Kept(_) => {
                    t.matched += 1;
                    t.already += 1;
                }
                Outcome::LeftOut(_) => {
                    t.matched += 1;
                    t.left_out += 1;
                }
                Outcome::Outside | Outcome::Untimed => t.outside += 1,
            }
            t
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const S: i64 = 1000;

    fn at(t: i64, lat: f64, lon: f64, alt: Option<f64>) -> Point {
        Point {
            at: t * S,
            position: Position::new(lat, lon, alt).unwrap(),
        }
    }

    fn place(m: Option<Match>) -> Option<(f64, f64, Option<f64>, i64)> {
        m.map(|m| (m.position.lat(), m.position.lon(), m.position.alt(), m.gap))
    }

    /// One segment: (0 s, 10°N 20°E, 100 m) to (100 s, 20°N 40°E, 200 m),
    /// then (1000 s, 30°N 40°E, no altitude).
    fn walk() -> Track {
        Track::new([vec![
            at(100, 20.0, 40.0, Some(200.0)),
            at(0, 10.0, 20.0, Some(100.0)),
            at(1000, 30.0, 40.0, None),
        ]])
    }

    #[test]
    fn points_either_side_within_the_tolerance_are_interpolated() {
        let track = walk();
        assert_eq!(
            place(locate(&track, 25 * S, 300 * S)),
            Some((12.5, 25.0, Some(125.0), 25 * S))
        );
        // On a point, that point, no gap.
        assert_eq!(
            place(locate(&track, 100 * S, 300 * S)),
            Some((20.0, 40.0, Some(200.0), 0))
        );
        // Either side within it, the bound itself included.
        assert_eq!(
            place(locate(&track, 50 * S, 50 * S)),
            Some((15.0, 30.0, Some(150.0), 50 * S))
        );
        // One side without an altitude: the nearer's.
        assert_eq!(
            place(locate(&track, 400 * S, 600 * S)).unwrap().2,
            Some(200.0)
        );
        assert_eq!(place(locate(&track, 700 * S, 600 * S)).unwrap().2, None);
    }

    #[test]
    fn otherwise_the_nearest_within_it_and_otherwise_none() {
        let track = walk();
        // 300 s after a point and 600 s before the next: the first.
        assert_eq!(
            place(locate(&track, 400 * S, 300 * S)),
            Some((20.0, 40.0, Some(200.0), 300 * S))
        );
        assert_eq!(
            place(locate(&track, 750 * S, 300 * S)),
            Some((30.0, 40.0, None, 250 * S))
        );
        // Before the track and after it, within and not.
        assert_eq!(place(locate(&track, -60 * S, 300 * S)).unwrap().3, 60 * S);
        assert_eq!(place(locate(&track, 1200 * S, 300 * S)).unwrap().3, 200 * S);
        assert_eq!(locate(&track, -301 * S, 300 * S), None);
        assert_eq!(locate(&track, 550 * S, 300 * S), None);
        assert_eq!(locate(&Track::default(), 0, 300 * S), None);
    }

    #[test]
    fn a_break_between_segments_is_never_interpolated_across() {
        let track = Track::new([
            vec![at(0, 10.0, 20.0, None)],
            vec![at(100, 20.0, 40.0, None)],
        ]);
        assert_eq!(
            place(locate(&track, 40 * S, 300 * S)),
            Some((10.0, 20.0, None, 40 * S))
        );
        assert_eq!(
            place(locate(&track, 60 * S, 300 * S)),
            Some((20.0, 40.0, None, 40 * S))
        );
        // Over overlapping segments, a place between two points wins
        // over a nearer lone one.
        let both = Track::new([
            vec![at(0, 0.0, 0.0, None), at(100, 0.0, 10.0, None)],
            vec![at(45, 50.0, 50.0, None)],
        ]);
        assert_eq!(
            place(locate(&both, 50 * S, 300 * S)),
            Some((0.0, 5.0, None, 50 * S))
        );
    }

    /// A degree of latitude is about 111.2 km, a thousandth of one about
    /// 111 m; one place is no way from itself, and the date line is
    /// crossed the short way.
    #[test]
    fn a_distance_is_along_the_ground_in_metres() {
        let p = |lat, lon| Position::new(lat, lon, None).unwrap();
        assert!((distance(p(50.0, 0.0), p(51.0, 0.0)) - 111_195.0).abs() < 10.0);
        assert!((distance(p(50.0, 0.0), p(50.001, 0.0)) - 111.2).abs() < 0.1);
        // A degree of longitude by the cosine of the latitude.
        let east = distance(p(60.0, 0.0), p(60.0, 1.0));
        assert!(
            (east - 111_195.0 * 60f64.to_radians().cos()).abs() < 50.0,
            "{east}"
        );
        assert_eq!(distance(p(50.8, -0.85), p(50.8, -0.85)), 0.0);
        let over = distance(p(0.0, 179.9), p(0.0, -179.9));
        assert!((over - 22_239.0).abs() < 5.0, "{over}");
        // The altitude is left out.
        let high = Position::new(50.0, 0.0, Some(1000.0)).unwrap();
        assert_eq!(distance(p(50.0, 0.0), high), 0.0);
    }

    #[test]
    fn the_date_line_is_crossed_the_short_way() {
        let track = Track::new([vec![at(0, 0.0, 179.0, None), at(100, 0.0, -179.0, None)]]);
        let lon = |t| locate(&track, t * S, 300 * S).unwrap().position.lon();
        assert_eq!(lon(25), 179.5);
        assert_eq!(lon(75), -179.5);
        let back = Track::new([vec![at(0, 0.0, -179.0, None), at(100, 0.0, 179.0, None)]]);
        assert_eq!(
            locate(&back, 25 * S, 300 * S).unwrap().position.lon(),
            -179.5
        );
    }

    #[test]
    fn the_zones_run_west_to_east_by_name() {
        let zones = zones();
        assert_eq!(zones.first(), Some(&-720));
        assert_eq!(zones.last(), Some(&840));
        assert!(zones.windows(2).all(|w| w[0] < w[1]));
        for z in [0, 60, -210, 330, 345, 525, 765, 825] {
            assert!(zones.contains(&z), "{z}");
        }
        assert_eq!(zones.len(), 53 + 4);
        assert_eq!(zone_name(0), "UTC");
        assert_eq!(zone_name(345), "UTC+05:45");
        assert_eq!(zone_name(-210), "UTC-03:30");
        assert_eq!(zone_name(-720), "UTC-12:00");
        assert!(WITHINS.contains(&WITHIN));
        assert!(WITHINS.windows(2).all(|w| w[0] < w[1]));
    }

    #[test]
    fn a_track_s_span_is_said_in_utc_its_day_once_when_it_keeps_to_one() {
        let ms = |date: &str| greycard_core::exif::seconds_of(date).unwrap() * S;
        assert_eq!(utc_words(ms("2026-11-21 09:05:07")), "2026-11-21 09:05:07");
        assert_eq!(
            span_ends((ms("2026-11-21 09:05:07"), ms("2026-11-21 13:20:00"))),
            ("2026-11-21 09:05:07".into(), "13:20:00".into())
        );
        assert_eq!(
            span_ends((ms("2026-11-21 23:00:00"), ms("2026-11-22 01:10:00"))),
            ("2026-11-21 23:00:00".into(), "2026-11-22 01:10:00".into())
        );
        // A fraction of a second is not said.
        assert_eq!(
            utc_words(ms("2026-11-21 09:05:07") + 999),
            "2026-11-21 09:05:07"
        );
    }

    #[test]
    fn a_frame_s_moment_is_its_clock_corrected_and_its_zone_taken_off() {
        // 14:00 on a camera an hour east of UTC, two minutes slow: 13:02.
        let two_pm = 14 * 3600;
        assert_eq!(utc_of(two_pm, 120, |_| 3600), (13 * 3600 + 120) * S);
        // The zone is asked at the corrected wall time.
        let summer = |local: i64| if local >= two_pm { 3600 } else { 0 };
        assert_eq!(utc_of(two_pm - 60, 60, summer), 13 * 3600 * S);
        assert_eq!(utc_of(two_pm - 60, 0, summer), (two_pm - 60) * S);
    }

    #[test]
    fn a_plan_places_keeps_or_leaves_each_frame_and_counts_them() {
        let track = walk();
        let frame = |taken: Option<i64>, has_position| Frame {
            taken,
            has_position,
        };
        // Wall clock an hour ahead of UTC.
        let zone = |_: i64| 3600;
        let frames = [
            frame(Some(3600 + 50), false),
            frame(Some(3600 + 100), true),
            frame(Some(3600 + 550), false),
            frame(None, false),
            // A clock an hour slow.
            frame(Some(50), false),
        ];
        let keep = Settings {
            correction: 0,
            within: WITHIN,
            replace: false,
        };
        let plan_kept = plan(&frames, &track, zone, &keep);
        assert!(matches!(
            plan_kept[0],
            Outcome::Placed {
                replacing: false,
                ..
            }
        ));
        assert!(matches!(plan_kept[1], Outcome::Kept(m) if m.gap == 0));
        assert_eq!(plan_kept[2], Outcome::Outside);
        assert_eq!(plan_kept[3], Outcome::Untimed);
        assert_eq!(plan_kept[4], Outcome::Outside, "an hour out");
        assert_eq!(
            Tally::of(&plan_kept),
            Tally {
                frames: 5,
                matched: 2,
                already: 1,
                placed: 1,
                left_out: 0,
                outside: 3,
            }
        );
        // Replacing, the frame with a position takes the track's.
        let replace = Settings {
            replace: true,
            ..keep
        };
        let replaced = plan(&frames, &track, zone, &replace);
        assert!(matches!(
            replaced[1],
            Outcome::Placed {
                replacing: true,
                ..
            }
        ));
        assert_eq!(Tally::of(&replaced).placed, 2);
        assert_eq!(Tally::of(&replaced).already, 1);
        // The slow clock corrected brings the last frame on.
        let corrected = Settings {
            correction: 3600,
            ..keep
        };
        let on = plan(&frames, &track, zone, &corrected);
        assert!(matches!(on[4], Outcome::Placed { .. }));

        // Left out by hand: a frame that would be placed, replacing or
        // not, stays as it is and is counted apart; one kept, outside,
        // untimed or past the end is as it was.
        let mut out = replaced.clone();
        leave_out(&mut out, [0, 1, 2, 3, 9]);
        assert!(matches!(out[0], Outcome::LeftOut(m) if m.gap == 50 * S));
        assert!(matches!(out[1], Outcome::LeftOut(_)));
        assert_eq!(&out[2..], &replaced[2..]);
        let t = Tally::of(&out);
        assert_eq!((t.placed, t.left_out, t.matched), (0, 2, 2));
        let mut kept = plan_kept.clone();
        leave_out(&mut kept, [1]);
        assert_eq!(kept, plan_kept, "a frame keeping its position");
    }
}
