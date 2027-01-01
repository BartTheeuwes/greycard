use super::*;
use crate::fixture::{
    self, R5, write_frame, write_frame_of_a_bracket, write_frame_with_subseconds,
};

/// A manual frame `stops` from 1/100 s at f/8 and ISO 100 by its shutter,
/// `ms` milliseconds in.
fn frame(ms: i64, stops: f64) -> Frame {
    Frame {
        taken: Some(1000 + ms.div_euclid(1000)),
        milliseconds: Some(ms.rem_euclid(1000) as u16),
        shutter: Some(0.01 * stops.exp2()),
        aperture: Some(8.0),
        iso: Some(100),
        bias: Some(0.0),
        program: Some(1),
        focal: Some(24.0),
        camera: "Canon EOS R5".into(),
        serial: Some("1".into()),
        orientation: Some(Orientation::Normal),
        said: None,
        any_kind: false,
        apart: false,
    }
}

/// Frames at these stops, `every` milliseconds apart.
fn shot(every: i64, stops: &[f64]) -> Vec<Frame> {
    (0..)
        .zip(stops)
        .map(|(i, &s)| frame(i * every, s))
        .collect()
}

/// The same by the camera's word.
fn said(every: i64, stops: &[f64]) -> Vec<Frame> {
    let mut frames = shot(every, stops);
    frames.iter_mut().for_each(|f| f.said = Some(true));
    frames
}

fn grouped(frames: &[Frame]) -> Vec<Vec<usize>> {
    group(frames).into_iter().map(|b| b.frames).collect()
}

fn whole(n: usize) -> Vec<Vec<usize>> {
    vec![(0..n).collect()]
}

const NONE: [Vec<usize>; 0] = [];

/// Three, five, seven, and nine frames in each order a camera shoots, with
/// its word and without; and the middle exposure found in each.
#[test]
fn a_bracket_of_each_size_in_each_order() {
    for n in [3i32, 5, 7, 9] {
        let half = n / 2;
        let rising: Vec<i32> = (-half..=half).collect();
        let falling: Vec<i32> = rising.iter().rev().copied().collect();
        let middle_then = |rest: &[i32]| -> Vec<i32> {
            std::iter::once(0)
                .chain(rest.iter().copied().filter(|&s| s != 0))
                .collect()
        };
        let near: Vec<i32> = (1..=half).flat_map(|s| [-s, s]).collect();
        let sides: Vec<i32> = (1..=half).map(|s| -s).chain(1..=half).collect();
        for order in [
            rising.clone(),
            falling.clone(),
            middle_then(&rising),
            middle_then(&falling),
            middle_then(&near),
            middle_then(&sides),
        ] {
            let stops: Vec<f64> = order.iter().map(|&s| f64::from(s)).collect();
            for frames in [shot(200, &stops), said(200, &stops)] {
                let found = group(&frames);
                assert_eq!(found.len(), 1, "{order:?}");
                assert_eq!(found[0].frames, whole(n as usize)[0], "{order:?}");
                assert_eq!(order[found[0].middle], 0, "{order:?}");
            }
        }
    }
}

/// An even count: any run of steps, and one that starts at either middle.
#[test]
fn an_even_bracket() {
    assert_eq!(grouped(&said(200, &[0.0, 1.0, 2.0, 3.0])), whole(4));
    assert_eq!(grouped(&said(200, &[0.0, -1.0, 1.0, 2.0])), whole(4));
    assert_eq!(group(&said(200, &[1.0, 0.0]))[0].middle, 1, "the darker");
}

/// A pair is a bracket by the camera's word, or when it was shot quicker
/// than a dial turns; whole seconds cannot say that.
#[test]
fn a_pair_wants_a_word_or_no_time_to_turn_a_dial() {
    assert_eq!(grouped(&said(3000, &[0.0, 2.0])), whole(2));
    assert_eq!(grouped(&shot(300, &[0.0, 2.0])), whole(2));
    // The photographer changed the exposure between two shots.
    assert_eq!(grouped(&shot(900, &[0.0, 2.0])), NONE);
    let mut seconds = shot(300, &[0.0, 2.0]);
    seconds.iter_mut().for_each(|f| f.milliseconds = None);
    assert_eq!(grouped(&seconds), NONE);
}

/// Steps by the shutter are every other test's; here by the aperture and
/// by the ISO.
#[test]
fn the_step_may_be_the_apertures_or_the_isos() {
    let mut aperture = shot(200, &[0.0; 3]);
    for (f, n) in aperture.iter_mut().zip([8.0, 11.0, 5.6]) {
        f.aperture = Some(n);
    }
    assert_eq!(grouped(&aperture), whole(3));

    let mut iso = shot(200, &[0.0; 3]);
    for (f, (iso, bias)) in iso.iter_mut().zip([(400, 0.0), (100, -2.0), (1600, 2.0)]) {
        (f.iso, f.bias) = (Some(iso), Some(bias));
    }
    assert_eq!(grouped(&iso), whole(3), "the compensation asked for it");
    // The same ISOs with nothing asking are the camera's own, unless it
    // says they are a bracket.
    iso.iter_mut().for_each(|f| f.bias = Some(0.0));
    assert_eq!(grouped(&iso), NONE);
    iso.iter_mut().for_each(|f| f.said = Some(true));
    assert_eq!(grouped(&iso), whole(3));
}

/// The speeds a camera writes for a third of a stop are rounded.
#[test]
fn rounded_third_stops_are_even() {
    let mut frames = said(200, &[0.0; 5]);
    for (f, d) in frames.iter_mut().zip([13.0, 15.0, 10.0, 20.0, 8.0]) {
        f.shutter = Some(1.0 / d);
    }
    assert_eq!(grouped(&frames), whole(5));
}

/// In aperture priority the meter moves the shutter: a bracket only where
/// the compensation moved with it.
#[test]
fn a_metered_change_is_no_bracket() {
    let mut frames = shot(200, &[0.0, -2.0, 2.0]);
    frames.iter_mut().for_each(|f| f.program = Some(3));
    assert_eq!(grouped(&frames), NONE);
    for (f, bias) in frames.iter_mut().zip([0.0, -2.0, 2.0]) {
        f.bias = Some(bias);
    }
    assert_eq!(grouped(&frames), whole(3));
    // Nothing known of how it was set.
    frames
        .iter_mut()
        .for_each(|f| (f.program, f.bias) = (None, None));
    assert_eq!(grouped(&frames), NONE);
    // The camera's word outranks the guess.
    frames.iter_mut().for_each(|f| f.said = Some(true));
    assert_eq!(grouped(&frames), whole(3));
}

#[test]
fn a_burst_at_one_exposure_is_no_bracket() {
    assert_eq!(grouped(&shot(100, &[0.0; 12])), NONE);
    assert_eq!(grouped(&said(100, &[0.0; 12])), NONE);
    assert!(changing(&shot(100, &[0.0; 12])).is_empty());
}

/// A dial turned: in the middle of a burst, over more frames than a
/// bracket has, and a stop at a time with a look between.
#[test]
fn a_dial_turned_is_no_bracket() {
    assert_eq!(
        grouped(&shot(200, &[0.0, 0.0, 0.0, 1.0, 2.0, 2.0, 2.0])),
        NONE
    );
    let ramp: Vec<f64> = (0..14).map(f64::from).collect();
    assert_eq!(grouped(&shot(200, &ramp)), NONE);
    assert_eq!(grouped(&shot(2000, &[0.0, 1.0, 2.0])), NONE);
}

/// Long exposures tried by hand, the dial turned in the seconds after
/// each: rising or falling, whichever end the camera stamps.
#[test]
fn long_exposures_dialed_by_hand_are_no_bracket() {
    for times in [[8.0, 16.0, 32.0], [32.0, 16.0, 8.0]] {
        for at_start in [true, false] {
            let mut frames = shot(0, &[0.0; 3]);
            let mut clock = 0;
            for (f, t) in frames.iter_mut().zip(times) {
                let end = clock + t as i64;
                f.taken = Some(if at_start { clock } else { end });
                f.shutter = Some(t);
                clock = end + 3;
            }
            assert_eq!(grouped(&frames), NONE, "{times:?} {at_start}");
        }
    }
    // The camera's own, rising and stamped at the start, is one.
    let mut frames = shot(0, &[0.0; 3]);
    for (f, (taken, t)) in frames.iter_mut().zip([(0, 2.0), (2, 8.0), (10, 32.0)]) {
        (f.taken, f.shutter) = (Some(taken), Some(t));
    }
    assert_eq!(grouped(&frames), whole(3));
}

/// A timelapse whose exposure is ramped, by hand or by its meter, and a
/// portrait session with one change of a stop.
#[test]
fn a_ramp_and_a_change_are_no_bracket() {
    let mut ramp = shot(5000, &[0.0, 0.0, 1.0, 1.0, 2.0, 2.0, 3.0]);
    assert_eq!(grouped(&ramp), NONE);
    let thirds: Vec<f64> = (0..20).map(|i| f64::from(i) / 3.0).collect();
    assert_eq!(grouped(&shot(1000, &thirds)), NONE);
    ramp.iter_mut().for_each(|f| f.program = Some(3));
    assert_eq!(grouped(&ramp), NONE);
    assert_eq!(
        grouped(&shot(1500, &[0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0])),
        NONE
    );
}

/// Manual with an ISO of the camera's own, following a player from the
/// shade into the sun and back.
#[test]
fn an_auto_iso_is_no_bracket() {
    let mut frames = shot(100, &[0.0; 6]);
    for (f, iso) in frames.iter_mut().zip([800, 400, 1600, 800, 400, 200]) {
        f.iso = Some(iso);
    }
    assert_eq!(grouped(&frames), NONE);
}

/// EXIF's word on a bracket of something else: the exposures are one, or
/// follow the light. A Canon's own word is of the exposure.
#[test]
fn exifs_word_may_be_of_another_bracket() {
    let metered = |stops: &[f64]| {
        let mut frames = said(1000, stops);
        for f in &mut frames {
            (f.any_kind, f.program) = (true, Some(3));
        }
        frames
    };
    assert_eq!(grouped(&metered(&[0.0; 6])), NONE);
    assert_eq!(grouped(&metered(&[0.0, 0.33, 0.33, 0.67, 1.0])), NONE);
    assert_eq!(grouped(&metered(&[0.0, 1.0, 2.0])), NONE);
    assert_eq!(grouped(&metered(&[0.0, -2.0, 2.0])), whole(3));
    // The compensation asked for them.
    let mut asked = metered(&[0.0, 0.33]);
    asked[1].bias = Some(0.33);
    assert_eq!(grouped(&asked), whole(2));
    let mut canon = metered(&[0.0, 0.33]);
    canon.iter_mut().for_each(|f| f.any_kind = false);
    assert_eq!(grouped(&canon), whole(2));
    // The range widened by a stop of ISO a frame, the shutter manual.
    let mut range = said(100, &[0.0; 3]);
    for (f, iso) in range.iter_mut().zip([200, 400, 800]) {
        (f.any_kind, f.iso) = (true, Some(iso));
    }
    assert_eq!(grouped(&range), NONE);
}

/// Two bodies of one model shot at once, each at its own exposure: no
/// pairs, whether they give their serial numbers or not; and a fraction
/// of a second that is always zero is not known.
#[test]
fn two_bodies_make_no_pairs() {
    let mut frames = shot(150, &[0.0, 2.0, 0.0, 2.0]);
    frames.iter_mut().for_each(|f| f.serial = None);
    assert_eq!(grouped(&frames), NONE);
    for (i, f) in frames.iter_mut().enumerate() {
        f.serial = Some((i % 2).to_string());
    }
    assert_eq!(grouped(&frames), NONE);
    let mut zeros = shot(300, &[0.0, 2.0]);
    zeros[1].milliseconds = Some(0);
    assert_eq!(grouped(&zeros), NONE);
}

/// No exposure, a zero one, and numbers no camera writes.
#[test]
fn frames_with_no_exposure_are_in_none() {
    for bad in [None, Some(0.0), Some(f64::NAN), Some(f64::INFINITY)] {
        let mut frames = said(200, &[0.0, -2.0, 2.0]);
        frames[1].shutter = bad;
        assert_eq!(grouped(&frames), NONE, "{bad:?}");
        assert!(changing(&frames).is_empty(), "{bad:?}");
    }
}

/// A camera that says it was not bracketing is believed, whatever the
/// frames look like.
#[test]
fn a_camera_that_says_no_is_believed() {
    let mut frames = shot(200, &[0.0, -2.0, 2.0]);
    assert_eq!(grouped(&frames), whole(3));
    frames.iter_mut().for_each(|f| f.said = Some(false));
    assert_eq!(grouped(&frames), NONE);
}

/// Uneven steps, and an order no camera shoots.
#[test]
fn a_shape_no_camera_shoots_is_no_bracket() {
    for frames in [shot(200, &[0.0, -1.0, 2.0]), said(200, &[0.0, -1.0, 2.0])] {
        assert!(grouped(&frames).iter().all(|b| b.len() < 3));
    }
    assert_eq!(grouped(&said(200, &[-1.0, 1.0, 0.0])), [[0, 1]]);
}

/// Two brackets with nothing between them, in every order; and with the
/// light changed between them.
#[test]
fn brackets_back_to_back_are_two() {
    let two = vec![vec![0, 1, 2], vec![3, 4, 5]];
    for one in [[0.0, -2.0, 2.0], [-2.0, 0.0, 2.0], [2.0, 0.0, -2.0]] {
        let both = [one, one].concat();
        assert_eq!(grouped(&shot(200, &both)), two, "{one:?}");
        assert_eq!(grouped(&said(200, &both)), two, "{one:?}");
    }
    assert_eq!(grouped(&said(200, &[0.0, -2.0, 2.0, 0.3, -1.7, 2.3])), two);
    assert_eq!(grouped(&said(200, &[0.0, 2.0, 0.0, 2.0])), [[0, 1], [2, 3]]);
}

/// A panorama of brackets is a bracket a view, in the order they were
/// taken; a frame shot before, after, or between them is in none.
#[test]
fn a_panorama_of_brackets_is_a_bracket_a_view() {
    let views: Vec<f64> = [0.0, -2.0, 2.0].repeat(6);
    let want: Vec<Vec<usize>> = (0..6).map(|v| (3 * v..3 * v + 3).collect()).collect();
    assert_eq!(grouped(&said(1000, &views)), want);
    assert_eq!(grouped(&shot(1000, &views)), want);

    let stray = said(1000, &[0.0, 0.0, -2.0, 2.0, 0.0, 0.0, -2.0, 2.0, 0.0]);
    assert_eq!(grouped(&stray), [[1, 2, 3], [5, 6, 7]]);
    // The first frame of the first view deleted.
    let cut = said(1000, &[-2.0, 2.0, 0.0, -2.0, 2.0, 0.0, -2.0, 2.0]);
    assert_eq!(grouped(&cut), [vec![0, 1], vec![2, 3, 4], vec![5, 6, 7]]);
}

/// The time between frames is counted from the end of the exposure.
#[test]
fn a_long_exposure_takes_its_time() {
    // 8, 2, and 32 s: the last is stamped as the second ends, or, where
    // the camera stamps the end, much later.
    let mut frames = shot(0, &[0.0; 4]);
    for (f, (taken, t)) in frames
        .iter_mut()
        .zip([(0, 8.0), (9, 2.0), (12, 32.0), (80, 8.0)])
    {
        (f.taken, f.milliseconds, f.shutter) = (Some(taken), None, Some(t));
    }
    assert_eq!(grouped(&frames), [[0, 1, 2]]);
    (frames[1].taken, frames[2].taken) = (Some(3), Some(36));
    assert_eq!(grouped(&frames), [[0, 1, 2]], "stamped at the end");
    // A dark frame after each long one: by the camera's word alone.
    for (f, taken) in frames.iter_mut().zip([0, 17, 22, 80]) {
        f.taken = Some(taken);
    }
    assert_eq!(grouped(&frames), NONE);
    frames.iter_mut().for_each(|f| f.said = Some(true));
    assert_eq!(grouped(&frames)[0], [0, 1, 2]);
    // The same wait between short frames is another picture.
    let mut short = shot(0, &[0.0, -2.0, 2.0]);
    for (f, taken) in short.iter_mut().zip([0, 9, 12]) {
        (f.taken, f.milliseconds) = (Some(taken), None);
    }
    assert_eq!(grouped(&short), NONE);
}

/// Another body, focal length, or way up, a frame already in a stack, and
/// one the camera does not say is bracketed each end a bracket.
#[test]
fn what_a_bracket_does_not_reach_over() {
    let stops = [0.0, -2.0, 2.0];
    let changes: [fn(&mut Frame); 6] = [
        |f| f.camera = "Canon EOS R6".into(),
        |f| f.serial = Some("2".into()),
        |f| f.focal = Some(35.0),
        |f| f.orientation = Some(Orientation::Rotate90),
        |f| f.apart = true,
        |f| f.said = None,
    ];
    for (i, change) in changes.iter().enumerate() {
        let mut frames = said(1000, &stops);
        change(&mut frames[2]);
        assert_eq!(grouped(&frames), [[0, 1]], "{i}");
        let mut frames = said(1000, &stops);
        change(&mut frames[1]);
        // Two bodies shooting at once are two runs; the rest are cut.
        let want: &[[usize; 2]] = if i == 0 { &[[0, 2]] } else { &[] };
        assert_eq!(grouped(&frames), want, "{i}");
    }
    // A frame with no time is not there at all.
    let mut frames = said(1000, &[0.0, -2.0, 0.0, 2.0]);
    frames[2].taken = None;
    assert_eq!(grouped(&frames), [[0, 1, 3]]);
}

/// Frames of one second go by its fraction, and by the order given where
/// one of them does not say it.
#[test]
fn a_seconds_frames_go_by_its_fraction_when_all_say_it() {
    let mut frames = said(300, &[-2.0, 0.0, 2.0]);
    frames.reverse();
    assert_eq!(grouped(&frames), [[2, 1, 0]]);
    frames[1].milliseconds = None;
    assert_eq!(grouped(&frames), [[0, 1, 2]]);
}

/// The frames whose heads are read: those that changed and one either side.
#[test]
fn only_what_changed_is_looked_into() {
    let mut stops = vec![0.0; 10];
    stops[4] = 1.0;
    assert_eq!(changing(&shot(200, &stops)), [2, 3, 4, 5, 6]);
    // Not over ten seconds, nor to a stacked frame.
    assert!(changing(&shot(20_000, &[0.0, 1.0])).is_empty());
    let mut frames = shot(200, &[0.0, 1.0]);
    frames[1].apart = true;
    assert!(changing(&frames).is_empty());
}

/// Files `0.tif` on, a bracket's exposures by the shutter, half a second
/// apart.
fn write(dir: &Path, name: &str, i: u32, denominator: u32, said: bool) {
    let taken = format!("2026:12:29 10:00:{:02}", i / 2);
    let frame = fixture::Frame {
        taken: &taken,
        shutter: (1, denominator),
        ..R5
    };
    let half = if i.is_multiple_of(2) { "00" } else { "50" };
    let path = dir.join(name);
    if said {
        write_frame_of_a_bracket(&path, &frame, i as u16, half);
    } else {
        write_frame_with_subseconds(&path, &frame, i as u16, Some(half));
    }
}

/// A folder of the index: the camera's word read from the files' heads
/// alone, two brackets found with their middles, a stacked frame left and
/// the burst after them never opened.
#[test]
fn a_folders_brackets_by_the_word_in_its_files() {
    let dir = crate::index::tests::scratch("brackets");
    for (i, d) in (0..).zip([400, 1600, 100, 400, 1600, 100, 100, 100, 100, 100]) {
        write(&dir, &format!("{i}.tif"), i, d, i < 6);
    }
    let mut lib = Library::open_in_memory().unwrap();
    lib.index_tree(&dir, &mut |_| {}).unwrap();
    let beats = AtomicUsize::new(0);
    let beat = || {
        beats.fetch_add(1, Ordering::Relaxed);
    };
    let names = |found: &Found| -> Vec<Vec<String>> {
        let name = |r: &Row| r.path.file_stem().unwrap().to_string_lossy().into_owned();
        found
            .brackets
            .iter()
            .map(|b| b.rows.iter().map(name).collect())
            .collect()
    };
    let found = brackets_in(&lib, &dir, &|_| false, &beat, 2).unwrap();
    assert_eq!(names(&found), [["0", "1", "2"], ["3", "4", "5"]]);
    assert!(found.brackets.iter().all(|b| b.middle == 0));
    assert_eq!(found.read, 7, "the six that change and the one after");
    assert_eq!(beats.load(Ordering::Relaxed), 7);

    let leave = |p: &Path| p.ends_with("4.tif");
    let found = brackets_in(&lib, &dir, &leave, &beat, 2).unwrap();
    assert_eq!(names(&found), [["0", "1", "2"]]);
}

/// Groups of a folder's frames, a stack each: a bracket is of one group
/// alone, and what is in none is named, a file the index does not hold
/// too; each head is read once.
#[test]
fn a_groups_brackets_are_its_own() {
    let dir = crate::index::tests::scratch("brackets-groups");
    for (i, d) in (0..).zip([400, 1600, 100, 400, 1600, 100, 100, 100]) {
        write(&dir, &format!("{i}.tif"), i, d, i < 6);
    }
    let mut lib = Library::open_in_memory().unwrap();
    lib.index_tree(&dir, &mut |_| {}).unwrap();
    let beats = AtomicUsize::new(0);
    let beat = || {
        beats.fetch_add(1, Ordering::Relaxed);
        true
    };
    let group = |names: &[&str]| -> HashSet<PathBuf> {
        names.iter().map(|n| dir.join(format!("{n}.tif"))).collect()
    };
    let stems = |paths: &[PathBuf]| -> Vec<String> {
        let stem = |p: &PathBuf| p.file_stem().unwrap().to_string_lossy().into_owned();
        paths.iter().map(stem).collect()
    };
    let groups = [
        group(&["0", "1", "2"]),
        group(&["3", "4", "5", "gone"]),
        group(&["6", "7"]),
        group(&["0", "1", "2", "3", "4", "5"]),
    ];
    let found = brackets_of(&lib, &dir, &groups, &beat, 2).unwrap();
    let of: Vec<Vec<Vec<String>>> = found
        .iter()
        .map(|o| {
            let paths = |b: &Shots| b.rows.iter().map(|r| r.path.clone()).collect::<Vec<_>>();
            o.brackets.iter().map(|b| stems(&paths(b))).collect()
        })
        .collect();
    assert_eq!(of[0], [["0", "1", "2"]]);
    assert_eq!(of[1], [["3", "4", "5"]]);
    assert!(of[2].is_empty());
    assert_eq!(of[3], [["0", "1", "2"], ["3", "4", "5"]]);
    let rest: Vec<Vec<String>> = found.iter().map(|o| stems(&o.rest)).collect();
    assert_eq!(rest, [vec![], vec!["gone"], vec!["6", "7"], vec![]]);
    assert_eq!(beats.load(Ordering::Relaxed), 6);

    // Told to stop, no thread reads a second head.
    let read = AtomicUsize::new(0);
    let stop = || {
        read.fetch_add(1, Ordering::Relaxed);
        false
    };
    brackets_of(&lib, &dir, &groups, &stop, 2).unwrap();
    assert!((1..=2).contains(&read.load(Ordering::Relaxed)));
}

/// The fixture without the word, and with no program to go by, is none.
#[test]
fn a_folder_with_no_word_is_guessed_at_and_left() {
    let dir = crate::index::tests::scratch("brackets-unsaid");
    for (i, d) in (0..).zip([400, 1600, 100]) {
        write(&dir, &format!("{i}.tif"), i, d, false);
    }
    let mut lib = Library::open_in_memory().unwrap();
    lib.index_tree(&dir, &mut |_| {}).unwrap();
    let found = brackets_in(&lib, &dir, &|_| false, &|| (), 2).unwrap();
    assert!(found.brackets.is_empty());
    assert_eq!(found.read, 3);
}

/// What stands for a raw beside it has no time: its picture, its DNG, and
/// the DNG merged from it. A picture and a DNG of their own keep theirs.
#[test]
fn a_raws_other_files_are_not_there() {
    let dir = crate::index::tests::scratch("brackets-beside");
    for name in ["a.tif", "b.tif", "a-HDR.tif", "c.tif", "d-1.tif"] {
        write_frame(&dir.join(name), &R5, 0);
    }
    let mut lib = Library::open_in_memory().unwrap();
    lib.index_tree(&dir, &mut |_| {}).unwrap();
    // The rows renamed: the rule reads names and the kind of mosaic.
    for (from, to, mosaic) in [
        ("a.tif", "a.CR3", "bayer"),
        ("b.tif", "a.dng", "bayer"),
        ("a-HDR.tif", "a-HDR.dng", "none"),
        ("c.tif", "A.tif", "none"),
        ("d-1.tif", "d-1.dng", "none"),
    ] {
        lib.conn
            .execute(
                "UPDATE files SET path = ?, mosaic = ? WHERE name = ?",
                params![path_bytes(&dir.join(to)), mosaic, from],
            )
            .unwrap();
    }
    let mut there: Vec<String> = lib
        .bracket_rows(&dir)
        .unwrap()
        .into_iter()
        .filter(|r| r.frame.taken.is_some())
        .map(|r| r.path.file_name().unwrap().to_string_lossy().into_owned())
        .collect();
    there.sort();
    assert_eq!(there, ["a.CR3", "d-1.dng"]);
    // Of a stack of them all, the merge is told from the copies.
    let all = ["a.CR3", "a.dng", "a-HDR.dng", "A.tif", "d-1.dng"];
    let group = all.iter().map(|n| dir.join(n)).collect();
    let of = brackets_of(&lib, &dir, &[group], &|| true, 2).unwrap();
    assert_eq!(of[0].merged, [dir.join("a-HDR.dng")]);
    assert_eq!(of[0].rest, [dir.join("a.CR3"), dir.join("d-1.dng")]);
}

/// An uneven bracket [`group`] has in pieces is one again; brackets shot
/// back to back, the light moving between them or not, stay apart, and so
/// do two that did not follow each other.
#[test]
fn pieces_of_one_bracket_are_joined_and_brackets_are_not() {
    let sizes = |frames: &[Frame]| -> (usize, Vec<usize>) {
        let found = group(frames);
        let pieces = found.len();
        let of = joined(found, frames);
        (pieces, of.iter().map(|b| b.frames.len()).collect())
    };
    // Dialed by hand: two steps, a jump, two steps.
    let mut dialed = said(200, &[0.0, 1.0, 3.0, 4.0]);
    assert_eq!(sizes(&dialed), (2, vec![4]));
    let whole = joined(group(&dialed), &dialed);
    assert_eq!(whole[0].middle, 1, "the darker of the middle two");
    // Small steps, and then a wide one either way.
    let wide = said(200, &[0.0, -0.3, 0.3, -1.9, 1.9]);
    assert_eq!(sizes(&wide), (2, vec![5]));
    // Two brackets, in one light, and with a third of a stop between.
    let same = said(200, &[0.0, -2.0, 2.0, 0.0, -2.0, 2.0]);
    assert_eq!(sizes(&same), (2, vec![3, 3]));
    let drift = said(200, &[0.0, -2.0, 2.0, 0.33, -1.67, 2.33]);
    assert_eq!(sizes(&drift), (2, vec![3, 3]));
    // A minute between the pieces.
    dialed[2..]
        .iter_mut()
        .for_each(|f| f.taken = f.taken.map(|t| t + 60));
    assert_eq!(sizes(&dialed), (2, vec![2, 2]));
}
