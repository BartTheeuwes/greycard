//! A GPX track, as a GPS logger or a phone's tracker exports one: the
//! timed points a geotag matches frames against (jessolmstead/greycard#318).
//!
//! Only the track is read: each `trk`'s `trkseg`s, each a segment of
//! its own, and in each the `trkpt`s with their `time` and, when they
//! have one, their `ele`. Routes and waypoints carry no time a frame
//! can be matched by, and are passed over. Elements are known by their
//! local names, so GPX 1.0 and 1.1 read alike, and so does a file
//! that forgot its namespace.
//!
//! A point with no time, a time that will not read, or a place off the
//! globe is passed over, and the rest of its segment kept. A time with
//! no zone is UTC, as GPX says every time is. A segment's points are
//! sorted by time, since a matcher looks between neighbours and some
//! exporters write the points as they were synced, not as they were
//! taken.

use std::path::Path;

use greycard_edit::meta::Position;

/// The most of a GPX file read: a day's track at a point a second is a
/// few tens of megabytes, and a file larger than this is not a track.
pub const MOST: usize = 256 << 20;

/// Why a GPX file gave no track.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("gpx: {0}")]
    Io(#[from] std::io::Error),
    #[error("gpx: larger than {} MiB", MOST >> 20)]
    TooLarge,
    #[error("gpx: {0}")]
    Xml(String),
    /// A file that reads and holds no point with a time and a place.
    #[error("gpx: no timed points")]
    NoPoints,
}

/// One point of a track: when, in milliseconds since the Unix epoch in
/// UTC, and where.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Point {
    pub at: i64,
    pub position: Position,
}

/// A track: its segments, each a run of points the logger took without
/// a break, sorted by time and never empty.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Track {
    segments: Vec<Vec<Point>>,
}

impl Track {
    /// A track of `segments`, each sorted by time, the empty ones left
    /// out: for points from anywhere else than a GPX file.
    pub fn new(segments: impl IntoIterator<Item = Vec<Point>>) -> Track {
        Track {
            segments: segments
                .into_iter()
                .filter(|s| !s.is_empty())
                .map(|mut s| {
                    s.sort_by_key(|p| p.at);
                    s
                })
                .collect(),
        }
    }

    /// The track in a GPX document.
    pub fn read(xml: &str) -> Result<Track, Error> {
        let doc = roxmltree::Document::parse(xml).map_err(|e| Error::Xml(e.to_string()))?;
        let named =
            |n: &roxmltree::Node<'_, '_>, name: &str| n.is_element() && n.tag_name().name() == name;
        let segments: Vec<Vec<Point>> = doc
            .descendants()
            .filter(|n| named(n, "trkseg"))
            .map(|seg| {
                let mut points: Vec<Point> = seg
                    .children()
                    .filter(|n| named(n, "trkpt"))
                    .filter_map(|pt| point(&pt, &named))
                    .collect();
                points.sort_by_key(|p| p.at);
                points
            })
            .filter(|points| !points.is_empty())
            .collect();
        if segments.is_empty() {
            return Err(Error::NoPoints);
        }
        Ok(Track { segments })
    }

    /// The track in the GPX file at `path`, read no further than a byte
    /// past [`MOST`].
    pub fn read_file(path: &Path) -> Result<Track, Error> {
        use std::io::Read;
        let mut bytes = Vec::new();
        std::fs::File::open(path)?
            .take(MOST as u64 + 1)
            .read_to_end(&mut bytes)?;
        if bytes.len() > MOST {
            return Err(Error::TooLarge);
        }
        Track::read(&String::from_utf8_lossy(&bytes))
    }

    /// Several tracks as one: every segment of each, in the order given.
    /// A matcher looks within a segment, never across two, so tracks
    /// that overlap in time join without one's points read between the
    /// other's.
    pub fn joined(tracks: impl IntoIterator<Item = Track>) -> Track {
        Track {
            segments: tracks.into_iter().flat_map(|t| t.segments).collect(),
        }
    }

    /// The segments, each sorted by time and never empty.
    pub fn segments(&self) -> &[Vec<Point>] {
        &self.segments
    }

    /// How many points, across every segment.
    pub fn points(&self) -> usize {
        self.segments.iter().map(Vec::len).sum()
    }

    /// The first point's time and the last's; none for a track with no
    /// points, which only [`Track::default`] is.
    pub fn span(&self) -> Option<(i64, i64)> {
        let first = self
            .segments
            .iter()
            .filter_map(|s| s.first())
            .map(|p| p.at)
            .min()?;
        let last = self
            .segments
            .iter()
            .filter_map(|s| s.last())
            .map(|p| p.at)
            .max()?;
        Some((first, last))
    }
}

/// A `trkpt` as a point: none when it has no time that reads, or no
/// place on the globe. An elevation that will not read is none.
fn point(
    pt: &roxmltree::Node<'_, '_>,
    named: &impl Fn(&roxmltree::Node<'_, '_>, &str) -> bool,
) -> Option<Point> {
    let number = |s: &str| s.trim().parse::<f64>().ok();
    let lat = number(pt.attribute("lat")?)?;
    let lon = number(pt.attribute("lon")?)?;
    let child = |name: &str| {
        pt.children()
            .find(|n| named(n, name))
            .and_then(|n| n.text())
    };
    let at = utc_millis(child("time")?)?;
    let ele = child("ele").and_then(number);
    Some(Point {
        at,
        position: Position::new(lat, lon, ele)?,
    })
}

/// An XML Schema date and time, as GPX writes one, in milliseconds
/// since the Unix epoch in UTC: `YYYY-MM-DDThh:mm:ss`, a fraction of a
/// second to any length (read to the millisecond), and a zone, `Z` or
/// `±hh:mm` (or `±hhmm`, `±hh`), none being UTC. None for anything else.
pub fn utc_millis(text: &str) -> Option<i64> {
    let text = text.trim();
    let head = text.get(..19)?;
    // XML Schema's dashes; EXIF's colons are no GPX time.
    if head.as_bytes()[4] != b'-' {
        return None;
    }
    let seconds = greycard_core::exif::seconds_of(head)?;
    let mut tail = text.get(19..)?;
    let mut millis = 0i64;
    if let Some(fraction) = tail.strip_prefix('.') {
        let digits = fraction.bytes().take_while(u8::is_ascii_digit).count();
        if digits == 0 {
            return None;
        }
        millis = fraction[..digits]
            .bytes()
            .chain(std::iter::repeat(b'0'))
            .take(3)
            .fold(0, |n, d| n * 10 + i64::from(d - b'0'));
        tail = &fraction[digits..];
    }
    let offset = zone_seconds(tail)?;
    Some((seconds - offset) * 1000 + millis)
}

/// A zone's offset east of UTC in seconds: `Z` or nothing is none,
/// `±hh:mm`, `±hhmm` and `±hh` an offset, held to fourteen hours, as
/// every real zone is. None for anything else.
fn zone_seconds(zone: &str) -> Option<i64> {
    if zone.is_empty() || zone.eq_ignore_ascii_case("z") {
        return Some(0);
    }
    let sign = match zone.as_bytes()[0] {
        b'+' => 1,
        b'-' => -1,
        _ => return None,
    };
    let digits: String = zone[1..].chars().filter(|c| *c != ':').collect();
    let colons = zone[1..].matches(':').count();
    if !digits.bytes().all(|b| b.is_ascii_digit())
        || !matches!((digits.len(), colons), (2, 0) | (4, 0) | (4, 1))
        || (colons == 1 && zone.as_bytes().get(3) != Some(&b':'))
    {
        return None;
    }
    let hours: i64 = digits[..2].parse().ok()?;
    let minutes: i64 = match &digits[2..] {
        "" => 0,
        m => m.parse().ok()?,
    };
    if hours > 14 || minutes > 59 {
        return None;
    }
    Some(sign * (hours * 3600 + minutes * 60))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 2026-11-21T13:46:51Z in milliseconds.
    const AT: i64 = 1_795_268_811_000;

    fn gpx(body: &str) -> String {
        format!(
            r#"<?xml version="1.0" encoding="UTF-8"?>
<gpx version="1.1" creator="test" xmlns="http://www.topografix.com/GPX/1/1">
{body}
</gpx>"#
        )
    }

    #[test]
    fn a_time_is_read_to_the_millisecond_in_utc() {
        assert_eq!(utc_millis("2026-11-21T13:46:51Z"), Some(AT));
        assert_eq!(utc_millis(" 2026-11-21T13:46:51z "), Some(AT));
        assert_eq!(utc_millis("2026-11-21 13:46:51Z"), Some(AT));
        assert_eq!(utc_millis("2026-11-21T13:46:51"), Some(AT));
        assert_eq!(utc_millis("2026-11-21T13:46:51.5Z"), Some(AT + 500));
        assert_eq!(utc_millis("2026-11-21T13:46:51.123456Z"), Some(AT + 123));
        assert_eq!(utc_millis("2026-11-21T14:46:51+01:00"), Some(AT));
        assert_eq!(utc_millis("2026-11-21T14:16:51+0030"), Some(AT));
        assert_eq!(utc_millis("2026-11-21T08:46:51-05"), Some(AT));
        assert_eq!(utc_millis("2026-11-22T00:16:51.250+10:30"), Some(AT + 250));
        for bad in [
            "",
            "2026-11-21",
            "2026-11-21T13:46",
            "2026-11-21X13:46:51Z",
            "2026:11:21T13:46:51Z",
            "2026-11-21T13:46:51.Z",
            "2026-11-21T13:46:51+1:00",
            "2026-11-21T13:46:51+15:00",
            "2026-11-21T13:46:51+01:60",
            "2026-11-21T13:46:51 UTC",
            "2026-02-30T13:46:51Z",
            "2026-11-21T13:46:5é",
        ] {
            assert_eq!(utc_millis(bad), None, "{bad}");
        }
    }

    #[test]
    fn a_track_is_its_timed_points_by_segment_in_time_order() {
        let track = Track::read(&gpx(r#"
<metadata><time>2026-11-21T00:00:00Z</time></metadata>
<wpt lat="1" lon="1"><time>2026-11-21T13:00:00Z</time></wpt>
<trk><name>walk</name>
 <trkseg>
  <trkpt lat="50.829612" lon="-0.857104"><ele>3.2</ele><time>2026-11-21T13:46:53Z</time></trkpt>
  <trkpt lat="50.8296" lon="-0.8571"><time>2026-11-21T13:46:51Z</time></trkpt>
  <trkpt lat="50.83" lon="-0.86"></trkpt>
  <trkpt lat="95" lon="0"><time>2026-11-21T13:46:52Z</time></trkpt>
  <trkpt lat="50.83" lon="-0.86"><ele>high</ele><time>2026-11-21T13:46:55Z</time></trkpt>
 </trkseg>
 <trkseg></trkseg>
 <trkseg>
  <trkpt lat="-33.5" lon="151.25"><time>2026-11-21T15:00:00Z</time></trkpt>
 </trkseg>
</trk>"#))
        .unwrap();
        assert_eq!(track.segments().len(), 2);
        assert_eq!(track.points(), 4);
        let first = &track.segments()[0];
        assert_eq!(
            first.iter().map(|p| p.at).collect::<Vec<_>>(),
            [AT, AT + 2000, AT + 4000]
        );
        assert_eq!(
            first[1].position,
            Position::new(50.829612, -0.857104, Some(3.2)).unwrap()
        );
        assert_eq!(first[2].position.alt(), None);
        assert_eq!(track.segments()[1][0].position.lat(), -33.5);
        // To the second segment's 15:00:00.
        assert_eq!(track.span(), Some((AT, AT + 4_389_000)));
    }

    #[test]
    fn gpx_1_0_and_a_file_with_no_namespace_read_alike() {
        let body = r#"<trk><trkseg><trkpt lat="1" lon="2"><time>2026-11-21T13:46:51Z</time></trkpt></trkseg></trk>"#;
        let one = Track::read(&gpx(body)).unwrap();
        let ten = Track::read(&format!(
            r#"<gpx version="1.0" xmlns="http://www.topografix.com/GPX/1/0">{body}</gpx>"#
        ))
        .unwrap();
        let bare = Track::read(&format!("<gpx>{body}</gpx>")).unwrap();
        assert_eq!(one, ten);
        assert_eq!(one, bare);
    }

    #[test]
    fn a_file_with_no_timed_point_or_no_xml_is_no_track() {
        assert!(matches!(Track::read(&gpx("")), Err(Error::NoPoints)));
        assert!(matches!(
            Track::read(&gpx(
                r#"<trk><trkseg><trkpt lat="1" lon="2"/></trkseg></trk>"#
            )),
            Err(Error::NoPoints)
        ));
        assert!(matches!(Track::read("<gpx>"), Err(Error::Xml(_))));
        assert!(matches!(Track::read("walk.gpx"), Err(Error::Xml(_))));
    }

    #[test]
    fn tracks_join_segment_by_segment() {
        let one = |t: &str| {
            Track::read(&gpx(&format!(
                r#"<trk><trkseg><trkpt lat="1" lon="2"><time>{t}</time></trkpt></trkseg></trk>"#
            )))
            .unwrap()
        };
        let joined = Track::joined([one("2026-11-21T13:46:55Z"), one("2026-11-21T13:46:51Z")]);
        assert_eq!(joined.segments().len(), 2);
        assert_eq!(joined.points(), 2);
        assert_eq!(joined.span(), Some((AT, AT + 4000)));
        assert_eq!(Track::default().span(), None);
    }

    #[test]
    fn a_file_is_read_from_disk_and_one_past_the_cap_is_refused() {
        let dir = greycard_core::testing::Scratch::new("gpx-read");
        let path = dir.join("walk.gpx");
        std::fs::write(
            &path,
            gpx(r#"<trk><trkseg><trkpt lat="1" lon="2"><time>2026-11-21T13:46:51Z</time></trkpt></trkseg></trk>"#),
        )
        .unwrap();
        assert_eq!(Track::read_file(&path).unwrap().points(), 1);
        assert!(matches!(
            Track::read_file(&dir.join("gone.gpx")),
            Err(Error::Io(_))
        ));
    }
}
