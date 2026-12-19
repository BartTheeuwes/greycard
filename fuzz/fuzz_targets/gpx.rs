//! A GPX track, as a geotag reads one from a file anyone may have made:
//! read without a panic, and a track read holds points, every segment
//! of it sorted by time and none empty; joined with itself, it is
//! twice the points over the same span.
#![no_main]

use greycard_edit_io::gpx::Track;
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let Ok(text) = std::str::from_utf8(data) else {
        return;
    };
    let Ok(track) = Track::read(text) else {
        return;
    };
    assert!(track.points() > 0, "a track read with no points");
    for segment in track.segments() {
        assert!(!segment.is_empty(), "an empty segment");
        assert!(
            segment.windows(2).all(|w| w[0].at <= w[1].at),
            "a segment out of time order"
        );
    }
    let (first, last) = track.span().expect("a track with points has a span");
    assert!(first <= last);
    let twice = Track::joined([track.clone(), track.clone()]);
    assert_eq!(twice.points(), 2 * track.points());
    assert_eq!(twice.span(), Some((first, last)));
});
