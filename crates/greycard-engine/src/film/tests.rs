use super::*;

/// The pack the tests read: greycard-film's made pack, handed to the
/// engine for the process ([`use_made_pack`]), so these run everywhere.
fn test_pack() -> Arc<Pack> {
    use_made_pack()
}

/// The real pack, where `GREYCARD_FILM_DATA` names one: for the ignored
/// tests that check what only its stocks can say.
pub(crate) fn real_pack() -> Arc<Pack> {
    let dir = std::env::var_os(greycard_film::DATA_ENV)
        .unwrap_or_else(|| panic!("{} names no film pack", greycard_film::DATA_ENV));
    Arc::new(Pack::open(std::path::Path::new(&dir)).expect("the film pack reads"))
}

/// Called by [`model`] between taking the cache out and putting it
/// back: a thread named [`HELD_BUILDER`] waits there until let go.
pub(super) fn building() {
    if std::thread::current().name() != Some(HELD_BUILDER) {
        return;
    }
    let (lock, cv) = &*HOLD;
    let mut g = lock.lock().unwrap();
    g.0 = true;
    cv.notify_all();
    while !g.1 {
        g = cv.wait(g).unwrap();
    }
}

const HELD_BUILDER: &str = "film test: a build held";

/// The prints on a pool's thread running now: what the pool test reads.
static POOL_PRINTS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// A print on a pool's thread, counted while it runs.
pub(super) struct PoolPrint;

impl PoolPrint {
    pub(super) fn begin() -> Self {
        POOL_PRINTS.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        PoolPrint
    }
}

impl Drop for PoolPrint {
    fn drop(&mut self) {
        POOL_PRINTS.fetch_sub(1, std::sync::atomic::Ordering::SeqCst);
    }
}
/// Where a print of this thread's was made, or asked for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Print {
    /// Asked of the device, before anything is made for it.
    AskedOfDevice,
    /// Printed on the device.
    OnDevice,
    /// Printed on the CPU.
    OnCpu,
}

/// A print noted, and the size it printed at.
pub(crate) type Noted = (Print, (usize, usize));

thread_local! {
    /// The prints this thread asked for and made, each at its size,
    /// since [`take_prints`] last read them.
    static PRINTS: std::cell::RefCell<Vec<Noted>> =
        const { std::cell::RefCell::new(Vec::new()) };
}

pub(super) fn note_print(print: Print, size: (usize, usize)) {
    PRINTS.with(|p| p.borrow_mut().push((print, size)));
}

/// The prints this thread asked for and made since this was last
/// asked, in order, each at the size it printed at.
pub(crate) fn take_prints() -> Vec<Noted> {
    PRINTS.with(|p| std::mem::take(&mut *p.borrow_mut()))
}

thread_local! {
    static LAPS: std::cell::RefCell<Vec<(&'static str, f64)>> =
        const { std::cell::RefCell::new(Vec::new()) };
}

/// Where the last print on the device on this thread spent its time.
pub(super) fn note_laps(parts: Vec<(&'static str, f64)>) {
    LAPS.with(|l| *l.borrow_mut() = parts);
}

pub(crate) fn take_laps() -> Vec<(&'static str, f64)> {
    LAPS.with(|l| std::mem::take(&mut *l.borrow_mut()))
}

thread_local! {
    static MADE: Cell<usize> = const { Cell::new(0) };
}

/// A held slider's film made for the device.
pub(super) fn note_made() {
    MADE.with(|m| m.set(m.get() + 1));
}

/// How many were made on this thread since this was last asked.
pub(crate) fn take_made() -> usize {
    MADE.with(|m| m.replace(0))
}

/// Whether the held build has begun, and whether it is let go.
static HOLD: std::sync::LazyLock<(Mutex<(bool, bool)>, std::sync::Condvar)> =
    std::sync::LazyLock::new(|| (Mutex::new((false, false)), std::sync::Condvar::new()));

/// A frame of every color the tests need: a ramp across, the hue
/// turning down, and a light in one corner, linear Rec.2020.
fn frame(w: usize, h: usize) -> WorkingImage {
    let mut img = WorkingImage::new(w, h);
    for y in 0..h {
        for x in 0..w {
            let t = x as f32 / w as f32;
            let s = y as f32 / h as f32;
            let i = (y * w + x) * 3;
            img.data[i] = 0.02 + 0.5 * t * (1.0 - s);
            img.data[i + 1] = 0.02 + 0.4 * t;
            img.data[i + 2] = 0.02 + 0.5 * t * s;
            if x < 3 && y < 3 {
                img.data[i..i + 3].copy_from_slice(&[8.0, 7.0, 5.0]);
            }
        }
    }
    img
}

fn film(pack: &Pack) -> greycard_edit::Film {
    let negative = default_negative(pack).unwrap();
    greycard_edit::Film {
        enabled: true,
        paper: default_paper(pack, &negative).unwrap(),
        negative,
        ..Default::default()
    }
}

/// What the finish should be handed of `stage`'s film, on a model of its
/// own.
pub(crate) fn print_with(pack: &Arc<Pack>, stage: &FilmStage) -> FilmPrint {
    let p = stage_params(stage);
    read_print(
        &model(pack, &stage.negative, &stage.paper, &p).unwrap(),
        stage,
    )
}

/// What the finish reads of a print's greys is where the stage prints a
/// flat field of each, for a negative, one with an Exposure of its own,
/// one behind a filter, and a slide; and [`apply_with`] hands it over
/// with the print.
#[test]
fn the_greys_read_are_the_greys_printed() {
    let pack = Arc::new(greycard_film::testing::synthetic_pack_bw_plausible());
    let mut plain = film(&pack);
    plain.negative = "test_film".into();
    plain.paper = "test_paper".into();
    plain.grain = false;
    plain.halation = false;
    let with = |change: &dyn Fn(&mut greycard_edit::Film)| {
        let mut f = plain.clone();
        change(&mut f);
        f
    };
    let mut seen = Vec::new();
    for (what, f) in [
        ("a negative", plain.clone()),
        ("an exposure", with(&|f| f.exposure = 0.75)),
        (
            "a filter",
            with(&|f| {
                f.negative = "test_bw".into();
                f.filter = greycard_edit::LensFilter::Red;
            }),
        ),
        ("a slide", with(&|f| f.negative = "test_slide".into())),
        (
            "a slide's exposure",
            with(&|f| {
                f.negative = "test_slide".into();
                f.exposure = 0.75;
            }),
        ),
    ] {
        let stage = stage_with(&pack, &f, 1.25).unwrap();
        assert_eq!(stage.scan, what.starts_with("a slide"));
        let greys = FilmPrint::GREYS.map(|stops| {
            let mut flat = WorkingImage::new(16, 16);
            flat.data.fill(0.18 * (stops - 1.25).exp2());
            let Applied::Printed(out, read) = apply_with(&pack, flat, &stage, &|| false).unwrap()
            else {
                panic!("gave way unasked")
            };
            assert_eq!(read, print_with(&pack, &stage), "{what}");
            let px = &out.data[(8 * 16 + 8) * 3..][..3];
            let y = 0.2627 * px[0] + 0.6780 * px[1] + 0.0593 * px[2];
            (y / 0.18).log2()
        });
        let read = print_with(&pack, &stage);
        let printed = FilmPrint::of(1.25, greys);
        assert!(
            read.near(&printed, 0.01),
            "{what}: {read:?} against {printed:?}"
        );
        assert!(!seen.contains(&read), "{what} reads as another");
        seen.push(read);
    }
}

/// The stage's print is greycard-film's own render of the frame for
/// the same settings, to the bit: the CPU reference the stage is held
/// to.
#[test]
fn the_stage_prints_as_greycard_film_renders() {
    let pack = test_pack();
    let mut f = film(&pack);
    f.exposure = 0.5;
    let stage = stage_with(&pack, &f, 1.25).unwrap();
    // Tall enough for several bands at its coarse pitch.
    let img = frame(40, 700);
    let Applied::Printed(out, _) = apply_with(&pack, img.clone(), &stage, &|| false).unwrap()
    else {
        panic!("gave way unasked")
    };
    // Directly: the model built afresh with the same settings.
    let base = stage.print_stops + 0.5;
    let p = Params {
        exposure_ev: 1.25,
        print_exposure: 2f64.powf((base - 0.5) as f64),
        ..Params::new()
    };
    let profile = pack.profile(&stage.negative).unwrap();
    let sp = SpatialParams::for_film(profile, pixel_um(FORMAT_MM, 40, 700), SEED);
    let direct = Film::new(&pack, &stage.negative, &stage.paper, &p, &sp)
        .unwrap()
        .render(
            &Image {
                w: 40,
                h: 700,
                data: img.data.clone(),
            },
            PATH,
            3,
        );
    assert_eq!(out.data, direct.data);
    assert!(out.data.iter().all(|v| v.is_finite()));
    // And it printed: not the scene back.
    assert_ne!(out.data, img.data);
}

/// A sidecar from before the amounts, its Halation and Grain on or off,
/// prints as greycard-film's own defaults with each off pass left out,
/// which is how the switches printed, to the bit; and an amount set to
/// none or the film's own prints as the switch did.
#[test]
fn an_older_sidecars_switches_print_as_they_did() {
    let pack = test_pack();
    let names = film(&pack);
    let img = frame(60, 40);
    let print = |f: &greycard_edit::Film| {
        let stage = stage_with(&pack, f, 0.5).unwrap();
        match apply_with(&pack, img.clone(), &stage, &|| false).unwrap() {
            Applied::Printed(out, _) => (out, stage),
            Applied::GaveWay => panic!("gave way unasked"),
        }
    };
    let mut seen: Vec<Vec<f32>> = Vec::new();
    for (halation, grain) in [(true, true), (true, false), (false, true), (false, false)] {
        let json = format!(
            r#"{{"version": 10, "film": {{"enabled": true, "negative": "{}", "paper": "{}", "base": 0.25, "exposure": 0.5, "halation": {halation}, "grain": {grain}}}}}"#,
            names.negative, names.paper
        );
        let old = greycard_edit::Edit::from_json(&json).unwrap().film;
        let (out, stage) = print(&old);
        assert_eq!(stage.print_stops, -0.25);
        let p = Params {
            exposure_ev: 0.5,
            print_exposure: 2f64.powf(-0.25),
            ..Params::new()
        };
        let profile = pack.profile(&stage.negative).unwrap();
        let mut sp = SpatialParams::for_film(profile, pixel_um(FORMAT_MM, 60, 40), SEED);
        if !halation {
            sp.halation = None;
        }
        if !grain {
            sp.grain = None;
        }
        let direct = Film::new(&pack, &stage.negative, &stage.paper, &p, &sp)
            .unwrap()
            .render(
                &Image {
                    w: 60,
                    h: 40,
                    data: img.data.clone(),
                },
                PATH,
                3,
            );
        assert_eq!(out.data, direct.data, "{halation} {grain}");
        let mut set = names.clone();
        set.base = Some(0.25);
        set.exposure = 0.5;
        set.set_halation(if halation { 1.0 } else { 0.0 });
        set.set_grain(if grain { 1.0 } else { 0.0 });
        assert_eq!(print(&set).0.data, out.data, "{halation} {grain}");
        assert!(!seen.contains(&out.data), "each is a print of its own");
        seen.push(out.data);
    }
    // And between them, others.
    for amount in [0.5, 2.0] {
        let mut set = names.clone();
        set.base = Some(0.25);
        set.exposure = 0.5;
        set.set_halation(amount);
        let glow = print(&set).0.data;
        set.set_halation(1.0);
        set.set_grain(amount);
        let grain = print(&set).0.data;
        for data in [glow, grain] {
            assert!(!seen.contains(&data), "{amount}");
            seen.push(data);
        }
    }
}

/// The grain's color at an amount of its own reaches the stage and the
/// print, both ways past the brightness's and with either at none; at
/// the brightness's own amount it is the stage, and so the print, that
/// is not split; and a print of one color, a black and white film's or
/// paper's, has none and says so to the finish.
#[test]
fn a_split_grain_reaches_the_print() {
    let pack = Arc::new(greycard_film::testing::synthetic_pack_for_frames());
    let img = frame(60, 40);
    let print = |f: &greycard_edit::Film| {
        let stage = stage_with(&pack, f, 0.0).unwrap();
        match apply_with(&pack, img.clone(), &stage, &|| false).unwrap() {
            Applied::Printed(out, _) => out.data,
            Applied::GaveWay => panic!("nothing asked it to"),
        }
    };
    let mut f = film(&pack);
    f.base = Some(0.25);
    let mut seen = Vec::new();
    for (brightness, color) in [
        (1.0, None),
        (1.0, Some(0.0)),
        (1.0, Some(2.0)),
        (0.0, Some(1.0)),
    ] {
        f.set_grain(brightness);
        f.set_grain_color(color);
        let stage = stage_with(&pack, &f, 0.0).unwrap();
        assert_eq!((stage.grain, stage.grain_color), (brightness, color));
        let out = print(&f);
        assert!(!seen.contains(&out), "{brightness} {color:?}");
        seen.push(out);
    }
    for amount in [0.0, 0.5, 1.0, 1.5] {
        f.set_grain(amount);
        f.set_grain_color(None);
        let one = stage_with(&pack, &f, 0.0).unwrap();
        f.set_grain_color(Some(amount));
        assert_eq!(stage_with(&pack, &f, 0.0).unwrap(), one, "{amount}");
    }
    assert!(!one_color(&pack, &f.negative, &f.paper));
    // Black and white film on its own print, and color film on it.
    let mut both = greycard_film::testing::synthetic_pack_for_frames();
    let bw = greycard_film::testing::synthetic_pack_bw();
    for id in ["test_bw", "test_bw_print"] {
        both.profiles.insert(id.into(), bw.profiles[id].clone());
    }
    for (negative, paper, want) in [
        ("test_bw", "test_bw_print", true),
        ("test_film", "test_bw_print", true),
        ("test_slide", "test_bw_print", false),
        ("test_film", "test_paper", false),
    ] {
        assert_eq!(
            one_color(&both, negative, paper),
            want,
            "{negative} {paper}"
        );
    }
    let pack = Arc::new(bw);
    let mut f = greycard_edit::Film {
        enabled: true,
        negative: "test_bw".into(),
        paper: "test_bw_print".into(),
        base: Some(0.0),
        ..Default::default()
    };
    f.set_grain_color(Some(0.25));
    let stage = stage_with(&pack, &f, 0.0).unwrap();
    assert_eq!(
        (stage.grain, stage.grain_color, stage.one_color),
        (1.0, None, true)
    );
    assert_eq!(
        print_with(&pack, &stage),
        print_with(&pack, &stage).in_one_color(true)
    );
}

/// How far the grain moves the mean luminance `f` prints a flat field
/// at, in stops against the print with none: a row a tone, from
/// [`TONES`], of 50, 100, 150, and 200. Each row begins with the
/// luminance printed with none.
fn grains_shifts(pack: &Arc<Pack>, f: &greycard_edit::Film) -> Vec<(f64, [f64; 4])> {
    let mut f = f.clone();
    f.set_halation(0.0);
    let (w, h) = (256, 256);
    // The pitch of a 24 MP frame, on a patch of it.
    let films = [0.0, 0.5, 1.0, 1.5, 2.0].map(|amount| {
        f.set_grain(amount);
        let stage = stage_with(pack, &f, 0.0).unwrap();
        film_for(pack, &stage, 6000, 4000).unwrap()
    });
    TONES
        .iter()
        .map(|stops| {
            let flat = Image {
                w,
                h,
                data: vec![0.18 * stops.exp2(); w * h * 3],
            };
            let [none, rest @ ..] = films.each_ref().map(|film| {
                let sum: f64 = film
                    .render(&flat, PATH, 4)
                    .data
                    .chunks(3)
                    .map(|p| f64::from(0.2627 * p[0] + 0.6780 * p[1] + 0.0593 * p[2]))
                    .sum();
                sum / (w * h) as f64
            });
            let moved = rest.map(|m| (m / none).log2());
            println!("{stops:+} stops prints {none:.4}, moved {moved:+.4?}");
            (none, moved)
        })
        .collect()
}

/// The tones [`grains_shifts`] prints, stops over mid grey.
const TONES: [f32; 11] = [
    -10.0, -8.0, -6.0, -4.0, -3.0, -2.0, -1.0, 0.0, 2.0, 4.0, 6.0,
];

/// On a soft paper the grain's amount leaves every tone it prints where
/// it was. The made one prints nothing darker than a light grey, so
/// this says nothing of blacks.
#[test]
fn the_grains_amount_holds_a_soft_papers_tones() {
    let pack = test_pack();
    for (stops, (_, moved)) in TONES.iter().zip(grains_shifts(&pack, &film(&pack))) {
        for m in moved {
            assert!(m.abs() < 0.02, "{stops}: {moved:?}");
        }
    }
}

/// On a very steep paper the grain brightens the darker midtones, at
/// the film's own amount as past it: the paper's curve turns an even
/// swing of density into an uneven one of light. The lift goes about as
/// the amount squared, and is little at black, at mid grey, and above.
#[test]
fn the_grain_lifts_a_steep_papers_midtones() {
    let pack = Arc::new(greycard_film::testing::synthetic_pack_bw_steep());
    let mut f = film(&pack);
    f.negative = "test_bw".into();
    f.paper = "test_bw_print".into();
    let rows = grains_shifts(&pack, &f);
    assert!(rows[0].0 < 0.01, "a true black: {}", rows[0].0);
    for (stops, (_, moved)) in TONES.iter().zip(&rows) {
        if *stops < -7.0 || *stops > -0.5 {
            assert!(moved[3].abs() < 0.03, "{stops}: {moved:?}");
        }
    }
    let most = |i: usize| rows.iter().map(|r| r.1[i]).fold(0.0, f64::max);
    let (own, twice) = (most(1), most(3));
    println!("the most at 100 {own:+.3}, at 200 {twice:+.3}");
    assert!((0.03..0.1).contains(&own), "{own}");
    assert!((0.15..0.3).contains(&twice), "{twice}");
    assert!((2.5..5.0).contains(&(twice / own)), "{}", twice / own);
}

/// On the device too, an amount at none and at the film's own is the
/// switch's print, to the bit: the stage's against greycard-film's own
/// defaults with each off pass left out, printed there. Color and black
/// and white, which draws one emulsion for all three channels.
#[test]
fn the_switches_print_as_they_did_on_a_device() {
    let Some(ctx) = gpu() else { return };
    let pack = Arc::new(greycard_film::testing::synthetic_pack_bw());
    let img = frame(160, 120);
    let stocks = [
        ("test_film", "test_paper"),
        ("test_slide", "test_paper"),
        ("test_bw", "test_bw_print"),
        ("test_bw_slide", "test_bw_print"),
    ];
    let switches = [(true, true), (true, false), (false, true), (false, false)];
    for ((negative, paper), (halation, grain)) in stocks
        .into_iter()
        .flat_map(|stock| switches.map(|on| (stock, on)))
    {
        let mut f = film(&pack);
        f.negative = negative.into();
        f.paper = paper.into();
        f.set_halation(if halation { 1.0 } else { 0.0 });
        f.set_grain(if grain { 1.0 } else { 0.0 });
        let stage = stage_with(&pack, &f, 0.5).unwrap();
        let printed = with_read(Some(Some(pack.clone())), || {
            apply_on_device(&ctx, &img, &stage, &|| false, &mut |_, _| false)
        });
        let Applied::Printed(out, _) = printed.unwrap() else {
            panic!("gave way unasked")
        };
        let profile = pack.profile(&stage.negative).unwrap();
        let mut sp = SpatialParams::for_film(profile, pixel_um(FORMAT_MM, 160, 120), SEED);
        sp.halation = sp.halation.filter(|_| halation);
        sp.grain = sp.grain.filter(|_| grain);
        let model = model(&pack, &stage.negative, &stage.paper, &stage_params(&stage)).unwrap();
        let p = stage_params(&stage);
        let direct = Film::with_model(model, profile, &p, &sp).unwrap();
        let mut want = img.clone();
        ctx.film_print_image(&mut want, &direct).unwrap();
        assert!(out.data == want.data, "{negative}, {halation} {grain}");
        assert!(out.data != img.data);
    }
}

/// The edit's filter reaches the stage and the model: the print is
/// greycard-film's render with that filter in front of the lens, and
/// another picture than without it; none is the stage as before.
#[test]
fn the_filter_prints_as_greycard_film_renders_it() {
    let pack = test_pack();
    let mut f = film(&pack);
    f.grain = false;
    let plain = stage_with(&pack, &f, 0.0).unwrap();
    assert_eq!(plain.filter, LensFilter::None);
    f.filter = greycard_edit::LensFilter::Red;
    let stage = stage_with(&pack, &f, 0.0).unwrap();
    assert_eq!(stage.filter, LensFilter::Red);
    assert_eq!(stage.print_stops, plain.print_stops, "the same grey match");
    let img = frame(40, 30);
    let print = |s: &FilmStage| match apply_with(&pack, img.clone(), s, &|| false).unwrap() {
        Applied::Printed(out, _) => out,
        Applied::GaveWay => panic!("gave way unasked"),
    };
    let out = print(&stage);
    let p = Params {
        lens_filter: LensFilter::Red,
        print_exposure: 2f64.powf(stage.print_stops as f64),
        ..Params::new()
    };
    let profile = pack.profile(&stage.negative).unwrap();
    let mut sp = SpatialParams::for_film(profile, pixel_um(FORMAT_MM, 40, 30), SEED);
    sp.grain = None;
    let direct = Film::new(&pack, &stage.negative, &stage.paper, &p, &sp)
        .unwrap()
        .render(
            &Image {
                w: 40,
                h: 30,
                data: img.data.clone(),
            },
            PATH,
            3,
        );
    assert_eq!(out.data, direct.data);
    assert_ne!(out.data, print(&plain).data);
    for each in greycard_edit::LensFilter::ALL {
        assert_eq!(
            lens_filter(*each) == LensFilter::None,
            *each == greycard_edit::LensFilter::None
        );
    }
}

/// The grey match lands mid grey where our display curve puts it: a
/// flat 0.18 frame, at no exposure, prints at that luminance, the
/// grain and the halation off.
#[test]
fn a_grey_prints_at_our_display_grey() {
    let pack = test_pack();
    let mut f = film(&pack);
    f.grain = false;
    f.halation = false;
    let stage = stage_with(&pack, &f, 0.0).unwrap();
    let mut img = WorkingImage::new(16, 16);
    img.data.fill(0.18);
    let Applied::Printed(out, _) = apply_with(&pack, img, &stage, &|| false).unwrap() else {
        panic!()
    };
    let px = &out.data[(8 * 16 + 8) * 3..][..3];
    let y = 0.2627 * px[0] + 0.6780 * px[1] + 0.0593 * px[2];
    assert!(
        (y as f64 - exposure::GREYCARD_GREY_DISPLAY).abs() < 0.01,
        "{px:?}: {y}"
    );
}

/// A base recorded in the edit wins over the match this build would
/// make: an edit made under other defaults prints as it did. None
/// takes the match.
#[test]
fn a_recorded_base_wins_over_the_match() {
    let pack = test_pack();
    let mut f = film(&pack);
    let matched = base_for(&pack, &f.negative, &f.paper).unwrap();
    assert_eq!(stage_with(&pack, &f, 0.0).unwrap().print_stops, matched);
    f.base = Some(matched + 0.75);
    f.exposure = 0.25;
    let s = stage_with(&pack, &f, 0.0).unwrap();
    assert_eq!(s.print_stops, matched + 0.5);
    // The same base, found again, is the one kept.
    assert_eq!(base_for(&pack, &f.negative, &f.paper).unwrap(), matched);
}

/// A stock the pack lacks is no stage, with why; the edit keeps it.
#[test]
fn an_unknown_stock_is_no_stage() {
    let pack = test_pack();
    let mut f = film(&pack);
    f.paper = "agfa_signum".into();
    let why = stage_with(&pack, &f, 0.0).unwrap_err();
    assert!(why.contains("agfa_signum"), "{why}");
    f.paper = String::new();
    assert!(stage(&f, 0.0).is_none(), "not acting at all");
}

/// Asked to give way before it starts, the stage stops there.
#[test]
fn the_stage_gives_way_before_it_starts() {
    let pack = test_pack();
    let stage = stage_with(&pack, &film(&pack), 0.0).unwrap();
    let asked = std::cell::Cell::new(0);
    let give_way = || {
        asked.set(asked.get() + 1);
        true
    };
    let r = apply_with(&pack, frame(40, 70), &stage, &give_way).unwrap();
    assert!(matches!(r, Applied::GaveWay));
    assert_eq!(asked.get(), 1);
}

fn gpu() -> Option<greycard_gpu::Context> {
    match greycard_gpu::Context::own() {
        Ok(ctx) => Some(ctx),
        Err(e) => {
            assert!(
                std::env::var_os("GREYCARD_REQUIRE_GPU").is_none_or(|v| v.is_empty()),
                "no device for the film ({e}) and GREYCARD_REQUIRE_GPU is set"
            );
            eprintln!("SKIPPED: no device for the film ({e})");
            None
        }
    }
}

/// How far a device's print is from the CPU's: the worst difference,
/// the share of values past 1e-4, and the mean difference.
fn apart(a: &WorkingImage, b: &WorkingImage) -> (f64, f64, f64) {
    assert_eq!((a.width, a.height), (b.width, b.height));
    let (mut worst, mut past, mut sum) = (0.0f64, 0usize, 0.0f64);
    for (x, y) in a.data.iter().zip(&b.data) {
        let d = *x as f64 - *y as f64;
        assert!(d.is_finite(), "{x} against {y}");
        worst = worst.max(d.abs());
        past += usize::from(d.abs() > 1e-4);
        sum += d;
    }
    let n = a.data.len() as f64;
    (worst, past as f64 / n, sum / n)
}

/// The most of any one row's or column's values, in any channel, past
/// 1e-4: a grain tipped by one in a few pixels a thousand lands
/// anywhere, and a pass wrong along an edge or a band piles up there.
pub(crate) fn most_in_a_line(a: &WorkingImage, b: &WorkingImage) -> f64 {
    let (w, h) = (a.width, a.height);
    let off = |x: usize, y: usize, c: usize| {
        let i = (y * w + x) * 3 + c;
        (a.data[i] as f64 - b.data[i] as f64).abs() > 1e-4
    };
    let mut most = 0.0f64;
    for c in 0..3 {
        for y in 0..h {
            let n = (0..w).filter(|&x| off(x, y, c)).count();
            most = most.max(n as f64 / w as f64);
        }
        for x in 0..w {
            let n = (0..h).filter(|&y| off(x, y, c)).count();
            most = most.max(n as f64 / h as f64);
        }
    }
    most
}

/// A device's print of `stage` from `input` held to the CPU's. Without
/// grain, within 1e-4 everywhere (the per-pixel model's f32 against
/// f64, carried through the passes). With it, a grain's draw may tip
/// where it lands within f32's rounding of a boundary: within 1e-4 but
/// at under 1% of the values; none further from the CPU's than the same
/// grain drawn from another seed moves any value (greycard-gpu's
/// `film_frame` tests say why a tip is at worst a fresh draw); no row
/// or column with half its values past 1e-4, where a pass wrong along
/// an edge or a line would pile them up; and the mean within 1e-4.
pub(crate) fn assert_device_print(
    pack: &Arc<Pack>,
    stage: &FilmStage,
    input: &WorkingImage,
    dev: &WorkingImage,
    cpu: &WorkingImage,
) {
    let (w, h) = (cpu.width, cpu.height);
    let at = stage
        .size
        .filter(|&(qw, qh)| qw > 0 && qh > 0 && qw < w && qh < h);
    let (pw, ph) = at.unwrap_or((w, h));
    let film = film_for(pack, stage, pw, ph).unwrap();
    let (worst, past, mean) = apart(dev, cpu);
    let line = most_in_a_line(dev, cpu);
    if film.plans().grain.is_none() {
        println!("no grain: the worst {worst:.2e}");
        assert!(worst <= 1e-4, "{worst}");
        return;
    }
    let src = match at {
        Some(size) => shrink(input, size),
        None => input.clone(),
    };
    let other = greycard_film::testing::with_seed(&film, film.plans().seed + 1);
    let again = other.render(
        &Image {
            w: pw,
            h: ph,
            data: src.data,
        },
        PATH,
        4,
    );
    let again = WorkingImage {
        width: pw,
        height: ph,
        data: again.data,
    };
    let again = if at.is_some() {
        enlarge(&again, (w, h))
    } else {
        again
    };
    let (fresh, _, _) = apart(&again, cpu);
    println!(
        "the worst {worst:.2e} against a fresh draw's {fresh:.2e}, {:.3}% past 1e-4, {:.1}% at \
         most in a line, mean {mean:.1e}",
        100.0 * past,
        100.0 * line
    );
    assert!(past < 0.01, "{past}");
    assert!(worst <= fresh, "{worst} against {fresh}");
    assert!(line <= 0.5, "{line}");
    assert!(mean.abs() < 1e-4, "{mean}");
}

/// The stage on a device prints the CPU's print, whole and quick, as
/// [`assert_device_print`] holds it; and a slide's scan.
#[test]
fn the_stage_prints_on_a_device_as_on_the_cpu() {
    let Some(ctx) = gpu() else { return };
    let pack = test_pack();
    for (amount, slide) in [
        (0.0, false),
        (1.0, false),
        (1.0, true),
        (0.5, false),
        (2.0, false),
    ] {
        let mut f = film(&pack);
        f.set_grain(amount);
        // The halation's amount beside it, but its own where the grain
        // is off.
        f.set_halation(if amount > 0.0 { amount } else { 1.0 });
        f.exposure = 0.3;
        if slide {
            f.negative = "test_slide".into();
        }
        for size in [None, Some((80, 60))] {
            let mut stage = stage_with(&pack, &f, 0.5).unwrap();
            assert_eq!(stage.scan, slide);
            stage.size = size;
            let img = frame(160, 120);
            let Applied::Printed(cpu, _) =
                apply_with(&pack, img.clone(), &stage, &|| false).unwrap()
            else {
                panic!("gave way unasked")
            };
            let Applied::Printed(dev, _) =
                apply_on_device(&ctx, &img, &stage, &|| false, &mut |_, _| false).unwrap()
            else {
                panic!("gave way unasked")
            };
            print!("amount {amount}, slide {slide}, {size:?}: ");
            assert_device_print(&pack, &stage, &img, &dev, &cpu);
        }
    }
}

/// A filter in front of the lens prints on a device as on the CPU: the
/// filter is in the film's exposing table, which the device reads.
#[test]
fn a_filtered_stage_prints_on_a_device_as_on_the_cpu() {
    let Some(ctx) = gpu() else { return };
    let pack = test_pack();
    let mut f = film(&pack);
    f.grain = false;
    for filter in [
        greycard_edit::LensFilter::Red,
        greycard_edit::LensFilter::Blue,
    ] {
        f.filter = filter;
        let stage = stage_with(&pack, &f, 0.5).unwrap();
        let img = frame(160, 120);
        let Applied::Printed(cpu, _) = apply_with(&pack, img.clone(), &stage, &|| false).unwrap()
        else {
            panic!("gave way unasked")
        };
        let Applied::Printed(dev, _) =
            apply_on_device(&ctx, &img, &stage, &|| false, &mut |_, _| false).unwrap()
        else {
            panic!("gave way unasked")
        };
        print!("{filter:?}: ");
        assert_device_print(&pack, &stage, &img, &dev, &cpu);
    }
}

/// The width of a blur, its standard deviation in pixels, read off what
/// it makes of a point.
fn width_of(blur: &greycard_film::spatial::Blur) -> f64 {
    let n = 2 * blur.reach() + 33;
    let mid = n / 2;
    let mut point = greycard_film::spatial::Plane::zeros(Rect::new(0, 0, n, n));
    point.data[mid * n + mid] = 1.0;
    let spread = blur.apply(&point, n, n, Rect::new(0, 0, n, n), 4);
    let (mut sum, mut square) = (0.0f64, 0.0f64);
    for y in 0..n {
        for x in 0..n {
            let v = f64::from(spread.data[y * n + x]);
            sum += v;
            square += v * (x as f64 - mid as f64).powi(2);
        }
    }
    (square / sum).sqrt()
}

/// Every pass sized in microns is as wide in pixels as the format says:
/// its microns over the long edge's share of a pixel. The three blurs
/// upstream has in pixels are the same at every format.
#[test]
fn a_micron_covers_the_pixels_its_format_gives_it() {
    let pack = test_pack();
    let (w, h) = (9000, 6000);
    let mut f = film(&pack);
    assert_eq!(format_mm(f.format), 35.0, "an edit's own, as ever");
    for &format in FilmFormat::ALL {
        f.format = format;
        let of = |w, h| {
            let stage = stage_with(&pack, &f, 0.0).unwrap();
            format!("{:?}", film_for(&pack, &stage, w, h).unwrap().plans())
        };
        assert_eq!(of(w, h), of(h, w), "a portrait's as a landscape's");
    }
    f.format = FilmFormat::Mm35;
    let profile = pack.profile(&f.negative).unwrap();
    let glow = greycard_film::frame::Halation::for_film(profile).first_sigma_um[0];
    let at = |format: FilmFormat, f: &mut greycard_edit::Film| {
        f.format = format;
        film_for(&pack, &stage_with(&pack, f, 0.0).unwrap(), w, h).unwrap()
    };
    let small = at(FilmFormat::Mm35, &mut f);
    let (glare, unsharp) = (small.plans().glare.unwrap(), small.plans().unsharp.unwrap());
    let grain = small.plans().grain.unwrap();
    let mut last = f64::INFINITY;
    for &format in FilmFormat::ALL {
        let film = at(format, &mut f);
        let plans = film.plans();
        let (_, bounces, _) = plans.halation.unwrap().halo.as_ref().unwrap();
        // The blurs' kernels are upstream's, up to a twelfth wider than
        // the Gaussian they are named for (§897).
        let want = glow / (format_mm(format) * 1000.0 / w as f64);
        let got = width_of(&bounces[0].parts[0].1);
        println!("{}: the glow {got:.2} px, {want:.2} asked", format.name());
        assert!((got / want - 1.0).abs() < 0.12, "{got} against {want}");
        assert!(got < last, "narrower on a larger format");
        last = got;
        // Crystals a pixel by its area on the film, their clouds by
        // its side.
        let times = format_mm(format) / FORMAT_MM;
        let own = plans.grain.unwrap();
        for (a, b) in own
            .layers
            .iter()
            .flatten()
            .zip(grain.layers.iter().flatten())
        {
            assert!((a.n / b.n / times.powi(2) - 1.0).abs() < 1e-9);
            assert!((b.cloud_sigma / a.cloud_sigma / times - 1.0).abs() < 1e-9);
        }
        assert_eq!(own.last, grain.last, "the scan's own, in pixels");
        assert_eq!(plans.glare.unwrap().1, glare.1);
        assert_eq!(plans.unsharp.unwrap().0, unsharp.0);
    }
}

/// Every format's print on a device is the CPU's, whole, quick, and
/// reduced as a held slider's.
#[test]
fn every_format_prints_on_a_device_as_on_the_cpu() {
    let Some(ctx) = gpu() else { return };
    let pack = test_pack();
    let img = frame(320, 240);
    let mut seen: Vec<Vec<f32>> = Vec::new();
    for &format in FilmFormat::ALL {
        let mut f = film(&pack);
        f.format = format;
        for (size, reduced_by) in [(None, 1), (Some((120, 90)), 1), (None, 3)] {
            let mut stage = stage_with(&pack, &f, 0.5).unwrap();
            assert_eq!(stage.format, format);
            stage.size = size;
            stage.reduced_by = reduced_by;
            let Applied::Printed(cpu, _) =
                apply_with(&pack, img.clone(), &stage, &|| false).unwrap()
            else {
                panic!("gave way unasked")
            };
            let Applied::Printed(dev, _) =
                apply_on_device(&ctx, &img, &stage, &|| false, &mut |_, _| false).unwrap()
            else {
                panic!("gave way unasked")
            };
            print!("{}, {size:?}, by {reduced_by}: ", format.name());
            assert_device_print(&pack, &stage, &img, &dev, &cpu);
            assert!(!seen.contains(&cpu.data), "a print of its own");
            seen.push(cpu.data);
        }
    }
}

/// A picture reduced and then printed, as a held slider's is, looks as
/// the whole print does once reduced, at every format: no further from
/// it on a larger one than on 35 mm. Without the grain, whose strength
/// `the_grain_is_as_strong_from_the_held_print_to_the_whole` holds.
#[test]
fn a_reduced_print_is_the_whole_seen_small_at_every_format() {
    let pack = test_pack();
    let (w, h) = (1200, 800);
    // Lamps on a ramp: each a few pixels across once reduced.
    let mut img = frame(w, h);
    for (cx, cy) in [(300, 200), (700, 500), (1000, 300)] {
        for y in cy - 12..cy + 12 {
            for x in cx - 12..cx + 12 {
                img.data[(y * w + x) * 3..][..3].copy_from_slice(&[12.0, 10.0, 8.0]);
            }
        }
    }
    let print =
        |img: &WorkingImage, stage: &FilmStage| match apply_with(&pack, img.clone(), stage, &|| {
            false
        })
        .unwrap()
        {
            Applied::Printed(out, _) => out,
            Applied::GaveWay => panic!("gave way unasked"),
        };
    for factor in [2usize, 4] {
        let small = (w / factor, h / factor);
        let mut at_35 = 0.0;
        for &format in FilmFormat::ALL {
            let mut f = film(&pack);
            f.grain = false;
            f.format = format;
            let mut stage = stage_with(&pack, &f, 0.5).unwrap();
            let whole = shrink(&print(&img, &stage), small);
            stage.reduced_by = factor as u32;
            let reduced = print(&shrink(&img, small), &stage);
            let (worst, _, _) = apart(&whole, &reduced);
            let mean = (whole.data.iter().zip(&reduced.data))
                .map(|(a, b)| f64::from((a - b).abs()))
                .sum::<f64>()
                / whole.data.len() as f64;
            println!(
                "{} by {factor}: {mean:.2e} off, {worst:.2e} at most",
                format.name()
            );
            if format == FilmFormat::Mm35 {
                at_35 = mean;
            }
            assert!(mean < 1e-3, "{mean}");
            assert!(mean <= 1.25 * at_35, "{mean} against 35 mm's {at_35}");
        }
    }
}

/// How much of a picture's fine detail a print keeps at 1:1 on a frame
/// 21016 by 11608, a merged panorama's size: the contrast of stripes 4,
/// 8, and 16 pixels from one to the next, against the same print with
/// every pass off, so the stocks' own contrast is left out. The grain
/// averages out over the stripes, and is not counted as detail.
#[test]
fn a_larger_format_keeps_more_detail_on_a_large_picture() {
    const PERIODS: [usize; 3] = [4, 8, 16];
    let pack = test_pack();
    let n = 256;
    let stripes = |period: usize| {
        let mut img = WorkingImage::new(n, n);
        for (i, px) in img.data.as_chunks_mut::<3>().0.iter_mut().enumerate() {
            let turn = std::f32::consts::TAU * (i % n) as f32 / period as f32;
            px.fill(0.18 * (1.0 + 0.2 * turn.cos()));
        }
        Image {
            w: n,
            h: n,
            data: img.data,
        }
    };
    // The green's wave at the period.
    let contrast = |im: &Image, period: usize| -> f64 {
        let (mut re, mut im_) = (0.0f64, 0.0f64);
        for y in 0..n {
            for x in 0..n {
                let turn = std::f64::consts::TAU * (x % period) as f64 / period as f64;
                let v = f64::from(im.at(x, y)[1]);
                re += v * turn.cos();
                im_ += v * turn.sin();
            }
        }
        re.hypot(im_)
    };
    let kept = |format: FilmFormat, halation: f32, grain: f32| -> [f64; 3] {
        let mut f = film(&pack);
        f.format = format;
        f.set_halation(halation);
        f.set_grain(grain);
        let stage = stage_with(&pack, &f, 0.0).unwrap();
        let film = film_for(&pack, &stage, 21016, 11608).unwrap();
        let off = Film::with_model(
            film.model().clone(),
            pack.profile(&stage.negative).unwrap(),
            &stage_params(&stage),
            &SpatialParams::off(1.0),
        )
        .unwrap();
        PERIODS.map(|p| {
            let img = stripes(p);
            contrast(&film.render(&img, PATH, 4), p) / contrast(&off.render(&img, PATH, 4), p)
        })
    };
    let mut all = Vec::new();
    for &format in FilmFormat::ALL {
        let row = kept(format, 1.0, 1.0);
        let words = |k: [f64; 3]| k.map(|v| format!("{:.0}%", 100.0 * v)).join(" ");
        println!(
            "{}: kept at {PERIODS:?} px {}; Grain at 0 {}; Halation at 0 {}",
            format.name(),
            words(row),
            words(kept(format, 1.0, 0.0)),
            words(kept(format, 0.0, 1.0)),
        );
        all.push(row);
    }
    // Sharper at every step up, and well so from 35 mm to 4 × 5.
    for pair in all.windows(2) {
        assert!(pair[1][0] > pair[0][0], "{pair:?}");
    }
    let sheet = FilmFormat::ALL
        .iter()
        .position(|f| *f == FilmFormat::FourFive)
        .unwrap();
    for (small, large) in all[0].iter().zip(&all[sheet]).take(2) {
        assert!(*large > 1.5 * small, "{large} against {small}");
    }
}

/// A quick round that runs the card out of room notes the film's
/// shortage at the frame's size, as the walk notes it; the next quick
/// round of that frame is then held back before anything is asked of
/// the card, where it was once checked at the quick size and asked
/// again on every frame of a drag.
#[test]
fn a_quick_print_short_of_room_holds_the_next_back_untouched() {
    let Some(ctx) = gpu() else { return };
    let pack = test_pack();
    let mut stage = stage_with(&pack, &film(&pack), 0.0).unwrap();
    stage.size = Some((80, 60));
    let img = frame(160, 120);
    ctx.fail_memory_from(Some(1));
    ctx.hold_shortage();
    let short = apply_on_device(&ctx, &img, &stage, &|| false, &mut |_, _| false);
    assert!(matches!(
        short,
        Err(greycard_gpu::Error::OutOfMemory { .. })
    ));
    // What the walk does with it, at the size of the picture it holds.
    ctx.film_short_of_memory(img.width, img.height);
    let failures = ctx.memory_failures();
    match apply_on_device(&ctx, &img, &stage, &|| false, &mut |_, _| false) {
        Err(e) => assert!(e.declined_for_room(), "{e}"),
        Ok(_) => panic!("printed while short"),
    }
    assert_eq!(ctx.memory_failures(), failures, "the card is not asked");
}

/// A decline for the card's free memory is said as it is the first
/// time, and again as one of the card's own room declines, which the
/// walk logs quietly, while frames at that size or more are short too;
/// a smaller one is said afresh.
#[test]
fn a_room_decline_is_said_once_then_quietly() {
    let said = Mutex::new(None);
    let first = room_declined_in(&said, 100, "short".into());
    assert!(!greycard_gpu::declined_for_room(&first));
    let again = room_declined_in(&said, 100, "short".into());
    assert!(greycard_gpu::declined_for_room(&again));
    assert!(greycard_gpu::declined_for_room(&room_declined_in(
        &said,
        200,
        "short".into()
    )));
    assert!(!greycard_gpu::declined_for_room(&room_declined_in(
        &said,
        50,
        "short".into()
    )));
}

/// On a device the stage gives way before it starts, and part way at
/// a dispatch: nothing comes back either time.
#[test]
fn the_stage_on_a_device_gives_way() {
    let Some(ctx) = gpu() else { return };
    let pack = test_pack();
    let stage = stage_with(&pack, &film(&pack), 0.0).unwrap();
    let img = frame(64, 48);
    let r = apply_on_device(&ctx, &img, &stage, &|| true, &mut |_, _| false).unwrap();
    assert!(matches!(r, Applied::GaveWay));
    let asked = std::cell::Cell::new(0);
    let give_way = || {
        asked.set(asked.get() + 1);
        asked.get() > 20
    };
    let r = apply_on_device(&ctx, &img, &stage, &give_way, &mut |_, _| false).unwrap();
    assert!(matches!(r, Applied::GaveWay));
    assert_eq!(asked.get(), 21, "asked until the yes, and no more");
}

/// A whole print on the device notes its rate there; a print that gave
/// way, and a quick print, note none. A new device knows none.
#[test]
fn only_a_whole_print_landed_notes_its_rate() {
    let Some(ctx) = gpu() else { return };
    let pack = test_pack();
    let mut stage = stage_with(&pack, &film(&pack), 0.0).unwrap();
    let img = frame(64, 48);
    assert!(ctx.film_seconds_per_megapixel().is_none(), "a new device");
    let asked = std::cell::Cell::new(0);
    let give_way = || {
        asked.set(asked.get() + 1);
        asked.get() > 20
    };
    let r = apply_on_device(&ctx, &img, &stage, &give_way, &mut |_, _| false).unwrap();
    assert!(matches!(r, Applied::GaveWay));
    assert!(
        ctx.film_seconds_per_megapixel().is_none(),
        "none from a print that gave way"
    );
    stage.size = Some((32, 24));
    let r = apply_on_device(&ctx, &img, &stage, &|| false, &mut |_, _| false).unwrap();
    assert!(matches!(r, Applied::Printed(_, _)));
    assert!(
        ctx.film_seconds_per_megapixel().is_none(),
        "none from a quick print"
    );
    stage.size = None;
    let r = apply_on_device(&ctx, &img, &stage, &|| false, &mut |_, _| false).unwrap();
    assert!(matches!(r, Applied::Printed(_, _)));
    let rate = ctx.film_seconds_per_megapixel().expect("the whole print's");
    assert!(rate > 0.0);
    // The latest stands, slower or not; and the drag's budget reads it.
    ctx.note_film_seconds_per_megapixel(SLOW_RATE);
    assert_eq!(ctx.film_seconds_per_megapixel(), Some(SLOW_RATE));
    assert!(!prints_on_device(&ctx, &stage, (6000, 4000)));
    ctx.note_film_seconds_per_megapixel(0.01);
    assert!(prints_on_device(&ctx, &stage, (6000, 4000)), "0.24 s");
    assert!(!prints_on_device(&ctx, &stage, (10000, 7000)), "0.7 s");
}

const SLOW_RATE: f64 = 10.0;

/// The menus: Pro 400H prints on Portra Endura, Portra 400 on its
/// target, every film offered is a film, and the slides among them
/// are scanned.
#[test]
#[ignore = "needs the real film pack in GREYCARD_FILM_DATA"]
fn the_menus_and_their_defaults() {
    let pack = real_pack();
    let all = films(&pack);
    assert!(all.iter().any(|s| s.id == DEFAULT_NEGATIVE));
    assert!(all.iter().all(|s| pack.profile(&s.id).unwrap().is_film()));
    let slides: Vec<&str> = all
        .iter()
        .filter(|s| scans(&pack, &s.id))
        .map(|s| s.id.as_str())
        .collect();
    eprintln!("{} films, the slides {slides:?}", all.len());
    assert!(slides.contains(&"fujifilm_velvia_100"));
    assert!(!scans(&pack, DEFAULT_NEGATIVE));
    let prints = papers(&pack);
    assert!(
        prints
            .iter()
            .all(|s| pack.profile(&s.id).unwrap().is_print())
    );
    for id in ["kodak_2383", "kodak_2393"] {
        assert!(prints.iter().any(|s| s.id == id), "{id}");
    }
    for id in [
        "kodak_verita_200d",
        "kodak_vision3_50d",
        "kodak_vision3_250d",
        "kodak_vision3_200t",
        "kodak_vision3_500t",
    ] {
        assert!(all.iter().any(|s| s.id == id), "{id}");
        assert_eq!(
            default_paper(&pack, id).as_deref(),
            Some("kodak_2383"),
            "{id}"
        );
    }
    let mut sidecar = greycard_edit::Sidecar::default();
    sidecar.record(greycard_edit::Edit {
        film: greycard_edit::Film {
            enabled: true,
            negative: "kodak_vision3_250d".into(),
            paper: DEFAULT_PAPER.into(),
            ..Default::default()
        },
        ..Default::default()
    });
    let round_tripped =
        greycard_edit::Sidecar::from_json(&sidecar.to_json(), &greycard_edit::Edit::default())
            .unwrap();
    assert_eq!(round_tripped.current().film.paper, DEFAULT_PAPER);
    assert_eq!(
        stage_with(&pack, &round_tripped.current().film, 0.0)
            .unwrap()
            .paper,
        DEFAULT_PAPER
    );
    assert_eq!(
        default_paper(&pack, PRO_400H).as_deref(),
        Some(DEFAULT_PAPER)
    );
    assert_eq!(
        default_paper(&pack, DEFAULT_NEGATIVE),
        pack.profile(DEFAULT_NEGATIVE).unwrap().target_print
    );
}

/// Every film the real pack offers, on the paper a switch-on picks
/// (none for a slide), prints a flat mid grey at our display's grey;
/// a black and white stock prints it grey. With darktable's black and
/// white profiles beside the pack, as `bw_real` reads them, the same.
#[test]
#[ignore = "needs the real film pack in GREYCARD_FILM_DATA"]
fn every_film_prints_mid_grey_at_our_display_grey() {
    let pack = real_pack();
    let mut img = WorkingImage::new(16, 16);
    img.data.fill(0.18);
    for s in films(&pack) {
        let paper = default_paper(&pack, &s.id).unwrap();
        let f = greycard_edit::Film {
            enabled: true,
            negative: s.id.clone(),
            paper: paper.clone(),
            grain: false,
            halation: false,
            ..Default::default()
        };
        let stage = stage_with(&pack, &f, 0.0).unwrap();
        let Applied::Printed(out, _) = apply_with(&pack, img.clone(), &stage, &|| false).unwrap()
        else {
            panic!()
        };
        let px = &out.data[(8 * 16 + 8) * 3..][..3];
        let y = 0.2627 * px[0] + 0.6780 * px[1] + 0.0593 * px[2];
        let spread =
            px.iter().fold(f32::MIN, |a, &b| a.max(b)) - px.iter().fold(f32::MAX, |a, &b| a.min(b));
        let bw = pack.profile(&s.id).unwrap().is_bw();
        println!(
            "{:<28} {:<28} scan {:<5} bw {:<5} base {:+.3} grey {y:.4} spread {spread:.2e}",
            s.id,
            if stage.scan { "-" } else { paper.as_str() },
            stage.scan,
            bw,
            stage.print_stops,
        );
        assert_eq!(stage.scan, scans(&pack, &s.id));
        assert!(
            (y as f64 - exposure::GREYCARD_GREY_DISPLAY).abs() < 0.01,
            "{}: {y}",
            s.id
        );
        if bw {
            assert!(spread < 2e-3, "{}: {px:?}", s.id);
        }
    }
}

/// A black and white negative with no target prints by default on a
/// black and white print stock, never on the first color paper by
/// name; a color one keeps its own target or the color default.
#[test]
fn a_black_and_white_negative_prints_on_its_own_kind_by_default() {
    let pack = greycard_film::testing::synthetic_pack_bw();
    assert!(films(&pack).iter().any(|s| s.id == "test_bw"));
    assert_eq!(
        default_paper(&pack, "test_bw").as_deref(),
        Some("test_bw_print")
    );
    assert_eq!(
        default_paper(&pack, "test_film").as_deref(),
        Some("test_paper")
    );
    let mut pack = pack;
    let mut untargeted = pack.profiles["test_film"].clone();
    untargeted.id = "untargeted".into();
    untargeted.target_print = None;
    pack.profiles.insert(untargeted.id.clone(), untargeted);
    assert_eq!(
        default_paper(&pack, "untargeted").as_deref(),
        Some("test_paper")
    );
}

/// A saved edit keeps the paper it already names when a negative's
/// `target_print` (such as a cine print film under `K75P`) is available
/// and becomes `default_paper`.
#[test]
fn a_saved_edit_keeps_its_paper_over_a_target_print() {
    let mut pack = greycard_film::testing::synthetic_pack();
    let mut print_film = pack.profiles["test_paper"].clone();
    print_film.id = "test_print_film".into();
    print_film.name = "Test Print Film".into();
    print_film.support = greycard_film::pack::Support::Film;
    print_film.viewing_illuminant = greycard_film::Illuminant::Kinoton75P;
    pack.profiles.insert(print_film.id.clone(), print_film);
    pack.profiles
        .get_mut("test_film")
        .unwrap()
        .reference_illuminant = greycard_film::Illuminant::Incandescent;
    pack.profiles.get_mut("test_film").unwrap().target_print = Some("test_print_film".into());
    pack.hashes
        .insert("test".into(), "saved_edit_keeps_paper".into());
    let pack = Arc::new(pack);

    assert_eq!(
        default_paper(&pack, "test_film").as_deref(),
        Some("test_print_film")
    );

    let mut sidecar = greycard_edit::Sidecar::default();
    sidecar.record(greycard_edit::Edit {
        film: greycard_edit::Film {
            enabled: true,
            negative: "test_film".into(),
            paper: "test_paper".into(),
            ..Default::default()
        },
        ..Default::default()
    });
    let round_tripped =
        greycard_edit::Sidecar::from_json(&sidecar.to_json(), &greycard_edit::Edit::default())
            .unwrap();
    assert_eq!(round_tripped.current().film.paper, "test_paper");
    let stage = stage_with(&pack, &round_tripped.current().film, 0.0).unwrap();
    assert_eq!(stage.negative, "test_film");
    assert_eq!(stage.paper, "test_paper");
}

/// The slides are offered among the films, and scanned: the paper
/// stands down (one the pack lacks stops nothing), the grey match moves
/// the film's exposure, and the Exposure brightens; the print is
/// greycard-film's own scan of the frame, to the bit. A black and
/// white reversal film the same.
#[test]
fn a_slide_is_scanned_and_its_paper_stands_down() {
    let pack = Arc::new(greycard_film::testing::synthetic_pack_bw());
    let offered = films(&pack);
    for slide in ["test_slide", "test_bw_slide"] {
        assert!(offered.iter().any(|s| s.id == slide), "{slide}");
        assert!(scans(&pack, slide));
        let mut f = greycard_edit::Film {
            enabled: true,
            negative: slide.into(),
            paper: "no_such_paper".into(),
            grain: false,
            halation: false,
            ..Default::default()
        };
        let stage = with_read(Some(Some(pack.clone())), || {
            assert_eq!(acts_here(&f), Some(true));
            stage_with(&pack, &f, 0.0).unwrap()
        });
        assert!(stage.scan);
        let base = base_for(&pack, slide, "no_such_paper").unwrap();
        assert_eq!(stage.print_stops, base);
        // Mid grey lands on our display's grey.
        let mut img = WorkingImage::new(16, 16);
        img.data.fill(0.18);
        let grey = |stage: &FilmStage| {
            let Applied::Printed(out, _) =
                apply_with(&pack, img.clone(), stage, &|| false).unwrap()
            else {
                panic!()
            };
            let px = &out.data[(8 * 16 + 8) * 3..][..3];
            0.2627 * px[0] + 0.6780 * px[1] + 0.0593 * px[2]
        };
        let y = grey(&stage);
        assert!(
            (y as f64 - exposure::GREYCARD_GREY_DISPLAY).abs() < 0.01,
            "{slide}: {y}"
        );
        // The Exposure brightens it.
        f.exposure = 1.0;
        let brighter = stage_with(&pack, &f, 0.0).unwrap();
        assert_eq!(brighter.print_stops, base + 1.0);
        let lighter = grey(&brighter);
        assert!(lighter > y + 0.02, "{slide}: {y} to {lighter}");
        // greycard-film's scan of the frame, to the bit.
        f.grain = true;
        f.halation = true;
        let stage = stage_with(&pack, &f, 0.5).unwrap();
        let img = frame(40, 60);
        let Applied::Printed(out, _) = apply_with(&pack, img.clone(), &stage, &|| false).unwrap()
        else {
            panic!()
        };
        let p = Params {
            exposure_ev: 0.5 + (base + 1.0) as f64,
            scan_film: true,
            ..Params::new()
        };
        let sp = SpatialParams::for_film(
            pack.profile(slide).unwrap(),
            pixel_um(FORMAT_MM, 40, 60),
            SEED,
        );
        let direct = Film::new(&pack, slide, "no_such_paper", &p, &sp)
            .unwrap()
            .render(
                &Image {
                    w: 40,
                    h: 60,
                    data: img.data.clone(),
                },
                PATH,
                3,
            );
        assert_eq!(out.data, direct.data, "{slide}");
    }
    // A negative still needs its paper.
    let f = greycard_edit::Film {
        enabled: true,
        negative: "test_film".into(),
        paper: "no_such_paper".into(),
        ..Default::default()
    };
    assert!(!scans(&pack, "test_film"));
    assert!(stage_with(&pack, &f, 0.0).is_err());
    with_read(Some(Some(pack.clone())), || {
        assert_eq!(acts_here(&f), Some(false))
    });
}

/// Asked to give way while it prints, the render stops within its
/// next ask and hands nothing back; never asked, it prints to the bit
/// what a print that never asks makes.
#[test]
fn a_print_stops_part_way_when_asked() {
    let pack = test_pack();
    let stage = stage_with(&pack, &film(&pack), 0.0).unwrap();
    let img = frame(300, 450);
    let whole = match apply_with(&pack, img.clone(), &stage, &|| false).unwrap() {
        Applied::Printed(p, _) => p,
        Applied::GaveWay => panic!("gave way unasked"),
    };
    // Yes from the third ask on: the first is before it starts.
    let asked = std::cell::Cell::new(0);
    let raised = std::cell::Cell::new(None);
    let give_way = || {
        asked.set(asked.get() + 1);
        if asked.get() >= 3 && raised.get().is_none() {
            raised.set(Some(Instant::now()));
        }
        asked.get() >= 3
    };
    let r = apply_with(&pack, img.clone(), &stage, &give_way).unwrap();
    let stopped = raised.get().map(|t| t.elapsed());
    assert!(matches!(r, Applied::GaveWay), "asked {}", asked.get());
    // Within a row of each thread's: well under the whole print.
    assert!(
        stopped.unwrap() < Duration::from_millis(500),
        "{stopped:?} after the yes"
    );
    // And a print after it is the print, to the bit.
    let Applied::Printed(again, _) = apply_with(&pack, img, &stage, &|| false).unwrap() else {
        panic!()
    };
    assert_eq!(again.data, whole.data);
}

/// A model built on one thread never holds another that wants the
/// cache or a match found: the build runs with the lock let go.
#[test]
fn a_build_holds_nobody_else() {
    let pack = test_pack();
    let f = film(&pack);
    // A match found already, which another thread reads meanwhile.
    let known = base_for(&pack, &f.negative, &f.paper).unwrap();
    let p2 = pack.clone();
    let builder = std::thread::Builder::new()
        .name(HELD_BUILDER.into())
        .spawn(move || {
            let p = params(0.3, -0.2, false);
            model(&p2, "test_film", "test_paper", &p).is_ok()
        })
        .unwrap();
    {
        let (lock, cv) = &*HOLD;
        let mut g = lock.lock().unwrap();
        while !g.0 {
            g = cv.wait(g).unwrap();
        }
    }
    // The build is held mid-way: another model and the match, on a
    // thread of their own, come back at once.
    let (tx, rx) = std::sync::mpsc::channel();
    let p3 = pack.clone();
    std::thread::spawn(move || {
        let m = model(&p3, "test_film", "test_paper", &params(0.0, 0.0, false)).is_ok();
        let b = base_known(&p3, "test_film", "test_paper");
        let _ = tx.send((m, b));
    });
    let got = rx.recv_timeout(Duration::from_secs(20));
    {
        let (lock, cv) = &*HOLD;
        lock.lock().unwrap().1 = true;
        cv.notify_all();
    }
    assert!(builder.join().unwrap());
    let (m, b) = got.expect("another's build held the cache");
    assert!(m);
    assert_eq!(b, Some(Ok(known)));
}

/// A match that cannot be found is kept as one found is: asked again,
/// it answers from what it kept, and runs no second match.
#[test]
fn a_failed_match_is_kept() {
    let pack = test_pack();
    let me = std::thread::current().id();
    let before = matches_on(me);
    let a = base_for(&pack, "no_such_negative", "test_paper");
    assert!(a.is_err());
    assert_eq!(matches_on(me), before + 1);
    assert_eq!(base_for(&pack, "no_such_negative", "test_paper"), a);
    assert_eq!(matches_on(me), before + 1, "matched again");
    assert_eq!(base_known(&pack, "no_such_negative", "test_paper"), Some(a));
}

/// Without waiting, a stage takes a match found or failed, and one not
/// yet found makes the answer none: it never makes one.
#[test]
fn without_waiting_no_match_is_made() {
    let pack = test_pack();
    let mut f = film(&pack);
    f.paper = "test_paper".into();
    // A pairing nobody matched: the made pack's slide on its paper.
    f.negative = "test_slide".into();
    let me = std::thread::current().id();
    let before = matches_on(me);
    if base_known(&pack, &f.negative, &f.paper).is_none() {
        assert!(without_waiting(|| stage_with(&pack, &f, 0.0)).is_none());
    }
    assert_eq!(matches_on(me), before);
    // Waiting is this thread's again after it.
    assert!(waits());
    // A base recorded needs no match: resolved.
    f.base = Some(0.0);
    assert!(without_waiting(|| stage_with(&pack, &f, 0.0)).is_some());
}

/// The quick round's size: about the size shown, never under the
/// least, and none where it saves too little.
#[test]
fn the_quick_round_prints_at_the_size_shown() {
    assert_eq!(quick(6000, 4000, 0.25), Some((1500, 1000)));
    assert_eq!(quick(6000, 4000, 0.05), Some((512, 341)));
    assert_eq!(quick(6000, 4000, 0.6), None);
    assert_eq!(quick(800, 600, 0.25), None, "the least is over half");
    assert_eq!(quick(6000, 4000, f32::NAN), None);
}

/// A quick stage prints small and lays the print on the frame's size;
/// a flat frame stays flat through the taking down and the laying up.
#[test]
fn a_quick_print_comes_back_at_the_frames_size() {
    let pack = test_pack();
    let mut f = film(&pack);
    f.grain = false;
    f.halation = false;
    let mut stage = stage_with(&pack, &f, 0.0).unwrap();
    let mut img = WorkingImage::new(120, 80);
    img.data.fill(0.18);
    let Applied::Printed(full, _) = apply_with(&pack, img.clone(), &stage, &|| false).unwrap()
    else {
        panic!()
    };
    stage.size = Some((30, 20));
    let Applied::Printed(small, _) = apply_with(&pack, img, &stage, &|| false).unwrap() else {
        panic!()
    };
    assert_eq!((small.width, small.height), (120, 80));
    let mid = |p: &WorkingImage| p.data[(40 * 120 + 60) * 3];
    assert!(
        (mid(&small) - mid(&full)).abs() < 1e-3,
        "{} {}",
        mid(&small),
        mid(&full)
    );
}

#[test]
fn taking_down_and_laying_up_keep_a_flat_field() {
    let mut img = WorkingImage::new(37, 23);
    for (i, v) in img.data.iter_mut().enumerate() {
        *v = [0.2, 0.4, 0.6][i % 3];
    }
    let down = shrink(&img, (10, 7));
    assert!(down.data.chunks(3).all(|p| (p[0] - 0.2).abs() < 1e-5
        && (p[1] - 0.4).abs() < 1e-5
        && (p[2] - 0.6).abs() < 1e-5));
    let up = enlarge(&down, (37, 23));
    assert_eq!((up.width, up.height), (37, 23));
    assert!(up.data.chunks(3).all(|p| (p[1] - 0.4).abs() < 1e-5));
}

/// On a pool's thread the print takes that pool's threads, not the
/// machine's.
#[test]
fn a_pool_bounds_the_print_threads() {
    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(2)
        .build()
        .unwrap();
    assert_eq!(pool.install(threads), 2);
    assert!(threads() >= 1);
}

/// A print on a pool's thread waiting its turn asks its give-way while
/// it waits, and gives way unprinted when asked: it never sits out a
/// whole other print.
#[test]
fn a_print_waiting_its_turn_gives_way() {
    let pack = test_pack();
    let stage = stage_with(&pack, &film(&pack), 0.0).unwrap();
    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(1)
        .build()
        .unwrap();
    // Another print's turn, held for the test's length.
    let held = POOL_TURN.lock().unwrap_or_else(|e| e.into_inner());
    let (tx, rx) = std::sync::mpsc::channel();
    let p = pack.clone();
    std::thread::spawn(move || {
        use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
        let asked = AtomicUsize::new(0);
        // No before it starts; yes while it waits.
        let give_way = || asked.fetch_add(1, SeqCst) >= 1;
        let r = pool.install(|| apply_with(&p, frame(40, 70), &stage, &give_way));
        let _ = tx.send((matches!(r, Ok(Applied::GaveWay)), asked.load(SeqCst)));
    });
    let got = rx.recv_timeout(Duration::from_secs(20));
    drop(held);
    let (gave_way, asked) = got.expect("it sat out the other print");
    assert!(gave_way);
    assert!(asked >= 2);
}

/// Two prints on one pool's threads run one after the other, so the
/// pool's develops keep to its count of threads between them.
#[test]
fn prints_on_a_pool_run_one_at_a_time() {
    use std::sync::atomic::Ordering::SeqCst;
    let pack = test_pack();
    let stage = stage_with(&pack, &film(&pack), 0.0).unwrap();
    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(2)
        .build()
        .unwrap();
    let both = std::sync::Barrier::new(2);
    let overlap = std::sync::atomic::AtomicBool::new(false);
    pool.scope(|s| {
        for _ in 0..2 {
            s.spawn(|_| {
                both.wait();
                // Asked while this print runs: another of the pool's
                // running at the same moment?
                let give_way = || {
                    if POOL_PRINTS.load(SeqCst) > 1 {
                        overlap.store(true, SeqCst);
                    }
                    false
                };
                let r = apply_with(&pack, frame(300, 450), &stage, &give_way);
                assert!(matches!(r, Ok(Applied::Printed(_, _))));
            });
        }
    });
    assert!(!overlap.load(SeqCst), "two of the pool's prints at once");
}

/// The key takes the film in only where it acts here: with the pack
/// read and both stocks. A stock the pack lacks, or no pack, keys as no
/// film; before the read answers, neither, with this process's salt.
#[test]
fn the_key_takes_the_film_where_it_acts_here() {
    let pack = test_pack();
    let mut edit = greycard_edit::Edit {
        film: film(&pack),
        ..Default::default()
    };
    let read = Some(pack.clone());
    with_read(Some(read.clone()), || {
        assert_eq!(acts_here(&edit.film), Some(true));
        assert!(matches!(keyed(&edit), (Cow::Borrowed(_), None)));
    });
    with_read(Some(None), || {
        assert_eq!(acts_here(&edit.film), Some(false));
        let (k, salt) = keyed(&edit);
        assert!(!k.film.enabled && salt.is_none());
    });
    with_read(None, || {
        assert_eq!(acts_here(&edit.film), None);
        assert_eq!(keyed(&edit).1, Some(unread_salt()));
    });
    edit.film.paper = "agfa_signum".into();
    with_read(Some(read), || {
        assert_eq!(acts_here(&edit.film), Some(false));
        let (k, _) = keyed(&edit);
        assert!(!k.film.enabled && k.film.paper == "agfa_signum");
        edit.film.enabled = false;
        assert!(matches!(keyed(&edit), (Cow::Borrowed(_), None)));
    });
}

/// The timings the notes quote, on the real pack at 24 MP (6000 by
/// 4000): the whole print, the quick round at a fit view's zoom (0.25,
/// the print at 1500 by 1000 laid on the frame), and how long a print
/// takes to stop once asked. Run in release with `--ignored
/// --nocapture`.
#[test]
#[ignore = "a timing, on the real film pack in GREYCARD_FILM_DATA"]
fn time_the_print() {
    let pack = real_pack();
    let f = film(&pack);
    let mut stage = stage_with(&pack, &f, 0.0).unwrap();
    let img = frame(6000, 4000);
    let t = Instant::now();
    assert!(matches!(
        apply_with(&pack, img.clone(), &stage, &|| false).unwrap(),
        Applied::Printed(_, _)
    ));
    let full = t.elapsed();
    stage.size = quick(6000, 4000, 0.25);
    let t = Instant::now();
    assert!(matches!(
        apply_with(&pack, img.clone(), &stage, &|| false).unwrap(),
        Applied::Printed(_, _)
    ));
    let quick_round = t.elapsed();
    stage.size = None;
    let mut worst = Duration::ZERO;
    let mut each = Vec::new();
    for after in (1..=9).map(|i| i * 400u64) {
        let start = Instant::now();
        let raised = std::cell::Cell::new(None);
        let give_way = || {
            let yes = start.elapsed() > Duration::from_millis(after);
            if yes && raised.get().is_none() {
                raised.set(Some(Instant::now()));
            }
            yes
        };
        let r = apply_with(&pack, img.clone(), &stage, &give_way).unwrap();
        assert!(matches!(r, Applied::GaveWay));
        let took = raised.get().unwrap().elapsed();
        each.push((after, took.as_millis()));
        worst = worst.max(took);
    }
    eprintln!("film stop latency (raised after ms, stopped in ms): {each:?}");
    eprintln!(
        "film timing at 6000x4000 on {} threads: full print {:.2} s, quick round {:.3} s, \
         stop within {:.0} ms",
        threads(),
        full.as_secs_f64(),
        quick_round.as_secs_f64(),
        worst.as_secs_f64() * 1e3
    );
}

/// A color negative printed on a black and white print film, as the
/// paper menu now offers 2302 to any negative: it is not refused but
/// develops, a finite picture that rises with the light (gently, on the
/// made-up stocks) and is grey, as a black and white print is,
/// whatever the negative's colors.
#[test]
fn a_color_negative_prints_on_a_black_and_white_print_film() {
    let pack = Arc::new(greycard_film::testing::synthetic_pack_bw());
    assert!(papers(&pack).iter().any(|s| s.id == "test_bw_print"));
    let f = greycard_edit::Film {
        enabled: true,
        negative: "test_film".into(),
        paper: "test_bw_print".into(),
        grain: false,
        halation: false,
        ..Default::default()
    };
    let stage = with_read(Some(Some(pack.clone())), || {
        assert_eq!(acts_here(&f), Some(true));
        stage_with(&pack, &f, 0.0).unwrap()
    });
    assert!(!stage.scan);
    let img = frame(40, 60);
    let Applied::Printed(out, _) = apply_with(&pack, img.clone(), &stage, &|| false).unwrap()
    else {
        panic!("printed")
    };
    assert!(out.data.iter().all(|v| v.is_finite()));
    let luma = |px: &[f32]| 0.2627 * px[0] + 0.6780 * px[1] + 0.0593 * px[2];
    let (lo, hi) = out
        .data
        .chunks(3)
        .map(luma)
        .fold((f32::MAX, f32::MIN), |(a, b), y| (a.min(y), b.max(y)));
    assert!(hi - lo > 0.05, "a picture, not a flat field: {lo} to {hi}");
    let worst = out
        .data
        .chunks(3)
        .map(|v| {
            v.iter().fold(f32::MIN, |a, b| a.max(*b)) - v.iter().fold(f32::MAX, |a, b| a.min(*b))
        })
        .fold(0.0f32, f32::max);
    assert!(worst < 1e-2, "grey: {worst}");
    // Brighter light prints lighter.
    let grey = |level: f32| {
        let mut img = WorkingImage::new(8, 8);
        img.data.fill(level);
        let Applied::Printed(out, _) = apply_with(&pack, img, &stage, &|| false).unwrap() else {
            panic!("printed")
        };
        luma(&out.data[(4 * 8 + 4) * 3..][..3])
    };
    let (dark, light) = (grey(0.05), grey(0.5));
    assert!(light > dark + 0.01, "{dark} {light}");
}

/// The menus' groups come from each profile's own fields: color
/// negatives, slides, and black and white among the films (a black and
/// white reversal film with black and white, not the slides); papers,
/// print films, and black and white among the prints. A group with no
/// stock is left out, and each keeps the menu's own order.
#[test]
fn the_menus_group_stocks_by_their_kind() {
    let mut pack = greycard_film::testing::synthetic_pack_bw();
    let mut cine = pack.profiles["test_paper"].clone();
    cine.id = "test_print_film".into();
    cine.name = "A print film".into();
    cine.support = greycard_film::pack::Support::Film;
    pack.profiles.insert(cine.id.clone(), cine);
    let ids = |g: &[Stock]| g.iter().map(|s| s.id.clone()).collect::<Vec<_>>();
    let summary = |stocks: &[Stock]| {
        grouped(stocks)
            .into_iter()
            .map(|(k, g)| (k, ids(&g)))
            .collect::<Vec<_>>()
    };
    assert_eq!(
        summary(&films(&pack)),
        [
            (Kind::ColorNegative, vec!["test_film".to_string()]),
            (Kind::Slide, vec!["test_slide".into()]),
            (
                Kind::BlackAndWhite,
                vec!["test_bw".into(), "test_bw_slide".into()]
            ),
        ]
    );
    assert_eq!(
        summary(&papers(&pack)),
        [
            (Kind::Paper, vec!["test_paper".to_string()]),
            (Kind::PrintFilm, vec!["test_print_film".into()]),
            (Kind::BlackAndWhite, vec!["test_bw_print".into()]),
        ]
    );
    // Before the black and white stocks arrive: no such group.
    let color = greycard_film::testing::synthetic_pack_for_frames();
    let kinds: Vec<Kind> = grouped(&films(&color)).iter().map(|g| g.0).collect();
    assert_eq!(kinds, [Kind::ColorNegative, Kind::Slide]);
    let kinds: Vec<Kind> = grouped(&papers(&color)).iter().map(|g| g.0).collect();
    assert_eq!(kinds, [Kind::Paper]);
}

/// Every profile lands in a group, whatever its fields, so none is
/// dropped from a menu; within a group the given order holds.
#[test]
fn every_stock_is_listed_in_some_group_in_its_order() {
    use greycard_film::pack::{Channels, Polarity, Stage, Support};
    let base = greycard_film::testing::synthetic_pack_bw().profiles["test_film"].clone();
    let mut stocks = Vec::new();
    for channels in [Channels::Color, Channels::Bw] {
        for stage in [Stage::Filming, Stage::Printing] {
            for support in [Support::Film, Support::Paper] {
                for polarity in [Polarity::Negative, Polarity::Positive] {
                    let p = greycard_film::Profile {
                        channels,
                        stage,
                        support,
                        polarity,
                        ..base.clone()
                    };
                    stocks.push(Stock {
                        id: format!("{}", stocks.len()),
                        name: format!("z{}", 99 - stocks.len()),
                        kind: kind_of(&p),
                    });
                }
            }
        }
    }
    let groups = grouped(&stocks);
    let mut listed: Vec<String> = groups.iter().flat_map(|g| ids_of(&g.1)).collect();
    assert_eq!(listed.len(), stocks.len(), "{groups:?}");
    listed.sort_by_key(|id| id.parse::<usize>().unwrap());
    assert_eq!(listed, ids_of(&stocks));
    for (_, g) in &groups {
        let at: Vec<usize> = g.iter().map(|s| s.id.parse().unwrap()).collect();
        assert!(at.is_sorted(), "{at:?}");
    }
    // A color slide is a slide; black and white goes with black and
    // white whatever its polarity or support.
    let kind = |c, s, su, p| {
        kind_of(&greycard_film::Profile {
            channels: c,
            stage: s,
            support: su,
            polarity: p,
            ..base.clone()
        })
    };
    use Channels::*;
    assert_eq!(
        kind(Color, Stage::Filming, Support::Film, Polarity::Positive),
        Kind::Slide
    );
    assert_eq!(
        kind(Bw, Stage::Filming, Support::Film, Polarity::Positive),
        Kind::BlackAndWhite
    );
    assert_eq!(
        kind(Bw, Stage::Printing, Support::Film, Polarity::Positive),
        Kind::BlackAndWhite
    );
}

fn ids_of(g: &[Stock]) -> Vec<String> {
    g.iter().map(|s| s.id.clone()).collect()
}

/// Midtones over a film's print moves the regions it moves without the
/// film: its bell and the region readings are both the scene's, so the
/// baseline and the Exposure the film has spent are missing from the
/// two alike. A region as bright as the face in this dark room is past
/// the bell's reach with the film and without.
#[test]
fn midtones_moves_a_print_where_it_moves_the_scene() {
    use greycard_render::finish::{Baked, FRAME_TYPICAL, Source, finish_pixel_with, guide_plane};
    let pack = test_pack();
    // Stops over mid grey before any exposure, and each band's width:
    // dark walls, a lit one, a face, and a lamp.
    let bands = [
        (-5.0f32, 100),
        (-3.6, 160),
        (-2.0, 60),
        (-0.3, 110),
        (1.1, 20),
    ];
    let (w, h) = (bands.iter().map(|b| b.1).sum::<usize>(), 120);
    let row: Vec<f32> = bands
        .iter()
        .flat_map(|&(stops, n)| std::iter::repeat_n(0.18 * 2f32.powf(stops), n * 3))
        .collect();
    let scene = WorkingImage {
        width: w,
        height: h,
        data: row.repeat(h),
    };
    let guide = guide_plane(&scene);
    assert!(guide.range[0] < FRAME_TYPICAL[0], "a low-key frame");
    let mut f = film(&pack);
    f.grain = false;
    let linear = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
    for exposure in [0.0f32, 1.0] {
        let mut edit = greycard_edit::Edit::default();
        edit.light.exposure = exposure;
        let stops = Source::SCENE.baseline(&edit.light) + exposure;
        let stage = stage_with(&pack, &f, stops).unwrap();
        let Applied::Printed(print, _) =
            apply_with(&pack, scene.clone(), &stage, &|| false).unwrap()
        else {
            panic!("gave way unasked")
        };
        let read = print_with(&pack, &stage);
        let mut x = 0;
        let moved: Vec<bool> = bands
            .iter()
            .map(|&(_, n)| {
                let at = x + n / 2;
                x += n;
                let k = (h / 2 * w + at) * 3;
                let g = guide.between(at as f32 + 0.5, h as f32 / 2.0 + 0.5);
                let moves = |picture: &WorkingImage, source: Source| {
                    let px = [0, 1, 2].map(|c| picture.data[k + c]);
                    let shown = |midtones: f32| {
                        let mut e = edit.clone();
                        e.light.tone.midtones = midtones;
                        finish_pixel_with(
                            px,
                            &Baked::global(&e, source),
                            &[],
                            0.0,
                            None,
                            None,
                            Some((g, guide.range)),
                            None,
                            None,
                            &linear,
                        )[1]
                    };
                    1.0 - shown(-2.0) / shown(0.0)
                };
                let (off, on) = (
                    moves(&scene, Source::SCENE),
                    moves(&print, Source::Film(read)),
                );
                assert_eq!(
                    off > 0.01,
                    on > 0.01,
                    "at {at}, exposure {exposure}: {off} {on}"
                );
                on > 0.01
            })
            .collect();
        assert_eq!(
            moved,
            [true, true, true, false, false],
            "exposure {exposure}"
        );
    }
}

/// Shadows and Whites over the made film's print move the regions of a
/// dark room they move with no film: Shadows leaves the lit wall alone
/// at an Exposure that takes it out of the shadows, and Whites leaves
/// the darkest wall alone, under the frame's median. Whites is held
/// only there: the made film prints all the frame within a quarter of a
/// stop, where the white point hardly eases in over its pivot.
#[test]
fn shadows_and_whites_keep_to_the_scenes_regions_on_a_print() {
    use greycard_render::finish::{Baked, FilmPrint, Source, finish_pixel_with};
    let pack = test_pack();
    let (range, linear) = (
        [-3.18, 0.7],
        [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
    );
    let mut f = film(&pack);
    f.grain = false;
    f.halation = false;
    for exposure in [0.0f32, 1.0] {
        let mut edit = greycard_edit::Edit::default();
        edit.light.exposure = exposure;
        let stops = Source::SCENE.baseline(&edit.light) + exposure;
        let stage = stage_with(&pack, &f, stops).unwrap();
        let read = print_with(&pack, &stage);
        for region in [-5.0f32, -3.6, -2.0, -0.9, -0.3, 1.1] {
            let mut flat = WorkingImage::new(16, 16);
            flat.data.fill(0.18 * region.exp2());
            let Applied::Printed(print, _) =
                apply_with(&pack, flat.clone(), &stage, &|| false).unwrap()
            else {
                panic!("gave way unasked")
            };
            let moves = |picture: &WorkingImage, source: Source, slider: usize| {
                let k = (8 * 16 + 8) * 3;
                let px = [0, 1, 2].map(|c| picture.data[k + c]);
                let shown = |v: f32| {
                    let mut e = edit.clone();
                    let t = &mut e.light.tone;
                    *[&mut t.shadows, &mut t.whites, &mut t.highlights][slider] = v;
                    let guide = Some((region, range));
                    let global = Baked::global(&e, source);
                    finish_pixel_with(
                        px,
                        &global,
                        &[],
                        0.0,
                        None,
                        None,
                        guide,
                        None,
                        None,
                        &linear,
                    )[1]
                };
                (shown(2.0) - shown(0.0)) * 255.0
            };
            let row = [0, 1, 2].map(|s| {
                [
                    moves(&flat, Source::SCENE, s),
                    moves(&print, Source::Film(FilmPrint::default()), s),
                    moves(&print, Source::Film(read), s),
                ]
            });
            let [shadows, whites, highlights] = row;
            if region <= -3.6 || region == -2.0 {
                assert_eq!(
                    shadows[0] > 2.0,
                    shadows[2] > 2.0,
                    "at {region}: {shadows:?}"
                );
            }
            if region == -5.0 {
                assert!(whites[0].abs() < 1.0 && whites[2].abs() < 1.0, "{whites:?}");
            }
            // The highlights' span and its regions move together.
            assert!(
                (highlights[1] - highlights[2]).abs() < 0.1,
                "at {region}: {highlights:?}"
            );
        }
    }
}

/// `input` walked as the window's develop under `edit`, on the CPU: the
/// picture the finish is handed, its kind, and its regions' plane.
fn walked(
    input: &crate::walk::Input,
    edit: &greycard_edit::Edit,
) -> (
    Arc<WorkingImage>,
    greycard_render::finish::Source,
    Arc<greycard_render::finish::Guide>,
) {
    use crate::stages::{Purpose, stages};
    use crate::walk::{Buf, Kept, NoHold, NoModels, plan, walk};
    let steps = stages(edit, &Purpose::Viewport, &input.facts(0), None);
    let places = plan(&steps, &Purpose::Viewport, false);
    let walked = walk(
        &steps,
        &places,
        input,
        &mut Kept::new(),
        &mut NoModels,
        &mut None,
        &NoHold,
    )
    .unwrap();
    let Buf::Working(image) = walked.buf else {
        panic!("the walk ends in the working space");
    };
    let guide = walked.taps.guide.expect("the regions' plane");
    (image, walked.meta.source, guide)
}

/// What Auto asks before it reads a print: the stock an edit's film is
/// printed on here, which is the drawn print's until the film, its
/// paper, its filter, or its print's exposure changes, and no other
/// setting. None for a film off or one this pack lacks, and no answer
/// while the pair's grey match is still to find.
#[test]
fn the_stock_here_is_the_drawn_prints_until_the_film_changes() {
    let pack = test_pack();
    let on = greycard_edit::Film {
        base: Some(-0.5),
        ..film(&pack)
    };
    let mut edit = greycard_edit::Edit {
        film: on.clone(),
        ..Default::default()
    };
    edit.light.exposure = 0.7;
    let input = crate::walk::Input::Raw(crate::walk::tests::frame());
    let guide = walked(&input, &edit).2;
    let before = guide.before_film.as_ref().expect("the scene");
    let drawn = Some(Some(before.stock().clone()));
    assert_eq!(stock_here(&on), drawn);
    let mut same = on.clone();
    same.set_grain(0.3);
    same.set_halation(0.0);
    assert_eq!(stock_here(&same), drawn);

    let changed = |change: fn(&mut greycard_edit::Film)| {
        let mut f = on.clone();
        change(&mut f);
        stock_here(&f)
    };
    assert_eq!(changed(|f| f.enabled = false), Some(None));
    assert_eq!(changed(|f| f.negative = "not_a_film".into()), Some(None));
    for other in [
        changed(|f| f.negative = "test_slide".into()),
        changed(|f| f.filter = greycard_edit::LensFilter::Red),
        changed(|f| f.exposure += 0.2),
        changed(|f| f.base = Some(0.1)),
    ] {
        assert!(matches!(other, Some(Some(_))), "{other:?}");
        assert_ne!(other, drawn);
    }
    // A pairing no test finds the match of.
    let unmatched = changed(|f| {
        f.base = None;
        f.negative = "test_slide".into();
        f.paper = "test_film".into();
    });
    let known = base_known(&pack, "test_slide", "test_film").is_some();
    assert_eq!(unmatched.is_none(), !known);
}

/// Auto on the raws named by `GREYCARD_AUTO_RAWS` (paths split by `:`)
/// with no film and with each of `GREYCARD_AUTO_FILMS` (ids split by
/// `:`) from the real pack, and what the finish shows at the default
/// and at Auto: encoded quantiles, and the shares at black and white.
/// On the develop taken down to about 1500 across, which prints in
/// seconds in a debug build. The grid is read as the window reads it.
#[test]
#[ignore = "needs the real film pack in GREYCARD_FILM_DATA, and raws"]
fn auto_on_named_raws_and_films() {
    use greycard_edit::auto::{Histogram, auto_light_kept};
    use greycard_render::finish::{
        Baked, BeforeFilm, Guide, Source, encode, finish_pixel_with, guide_luminance, guide_plane,
    };
    let grid = |image: &WorkingImage| -> Vec<[f32; 3]> {
        let step = (image.width / 512).max(1);
        let on = |n: usize| (step / 2..n).step_by(step);
        on(image.height)
            .flat_map(|y| on(image.width).map(move |x| image.pixel(x, y)))
            .collect()
    };
    let pack = real_pack();
    let var = |k: &str| std::env::var(k).unwrap_or_else(|_| panic!("{k} names none"));
    let (raws, films) = (var("GREYCARD_AUTO_RAWS"), var("GREYCARD_AUTO_FILMS"));
    let to = greycard_render::export::Space::Srgb.matrix();
    let shows =
        |what: &str, edit: &greycard_edit::Edit, image: &WorkingImage, at: (Source, &Guide)| {
            let (source, guide) = at;
            let baked = Baked::global(edit, source);
            let mut shown: Vec<f32> = Vec::new();
            let (mut black, mut white) = (0usize, 0usize);
            for y in (0..image.height).step_by(2) {
                for x in (0..image.width).step_by(2) {
                    let px = image.pixel(x, y);
                    let g = guide.at(x as f32 + 0.5, y as f32 + 0.5, guide_luminance(px));
                    let guide = Some((g, guide.frame_range()));
                    let o =
                        finish_pixel_with(px, &baked, &[], 0.0, None, None, guide, None, None, &to)
                            .map(|v| (encode(v) * 255.0).round());
                    black += usize::from(o.iter().all(|v| *v <= 0.0));
                    white += usize::from(o.iter().any(|v| *v >= 255.0));
                    shown.push(0.2126 * o[0] + 0.7152 * o[1] + 0.0722 * o[2]);
                }
            }
            shown.sort_by(f32::total_cmp);
            let n = shown.len();
            let q = [0.005, 0.03, 0.25, 0.5, 0.75, 0.97, 0.995]
                .map(|q| shown[((n - 1) as f64 * q) as usize].round());
            let share = |k: usize| 100.0 * k as f64 / n as f64;
            println!(
                "    {what:7} {q:?} black {:.2}% white {:.2}%",
                share(black),
                share(white)
            );
        };
    for raw in raws.split(':') {
        let frame = greycard_core::decode::decode_path(std::path::Path::new(raw)).unwrap();
        let input = crate::walk::Input::Raw(Arc::new(frame));
        let plain = greycard_edit::Edit::default();
        let (scene, source, _) = walked(&input, &plain);
        let k = (scene.width / 1500).max(1);
        let scene = shrink(&scene, (scene.width / k, scene.height / k));
        let guide = guide_plane(&scene);
        let baseline = source.baseline(&plain.light);
        let set = auto_light_kept(&Histogram::of_pixels(&grid(&scene)), baseline, None);
        println!("{raw}\n  no film: {set:?}");
        shows("default", &plain, &scene, (source, &guide));
        let mut at = plain.clone();
        at.light = set.applied(&plain.light);
        shows("auto", &at, &scene, (source, &guide));
        for id in films.split(':') {
            let mut edit = plain.clone();
            edit.film = film(&pack);
            edit.film.negative = id.into();
            edit.film.paper = default_paper(&pack, id).unwrap();
            let print = |edit: &greycard_edit::Edit| {
                let stops = baseline + edit.light.exposure;
                let stage = stage_with(&pack, &edit.film, stops).unwrap();
                let Applied::Printed(print, read) =
                    apply_with(&pack, scene.clone(), &stage, &|| false).unwrap()
                else {
                    panic!("gave way unasked")
                };
                let before = BeforeFilm::of(&scene, source, stage.stock());
                (
                    guide.over(&print).with_before_film(before),
                    print,
                    Source::Film(read),
                )
            };
            let auto = |guide: &Guide, kind: Source, edit: &greycard_edit::Edit| {
                let Source::Film(print) = kind else {
                    unreachable!("a print's")
                };
                let before = guide.before_film.as_ref().unwrap();
                before.auto_light(print, edit).expect("a raw's scene")
            };
            let (over, picture, kind) = print(&edit);
            let set = auto(&over, kind, &edit);
            println!("  {id}: {set:?}");
            shows("default", &edit, &picture, (kind, &over));
            edit.light = set.applied(&edit.light);
            let (over, picture, kind) = print(&edit);
            assert_eq!(auto(&over, kind, &edit), set, "a second press");
            shows("auto", &edit, &picture, (kind, &over));
        }
    }
}

/// The format a switch-on starts at, by the picture's long edge: 35 mm up
/// to 10000 pixels, then the smallest that keeps 3.5 µm on a pixel, and
/// the largest past them all.
#[test]
fn the_format_picked_is_the_smallest_that_keeps_the_pitch() {
    use FilmFormat::*;
    for (long, want) in [
        (6000, Mm35),
        (9504, Mm35),
        (10_000, Mm35),
        (10_001, SixSix),
        (11_648, SixSix),
        (16_000, SixSix),
        (16_001, SixSeven),
        (20_000, SixSeven),
        (20_001, SixNine),
        (21_016, SixNine),
        (24_000, SixNine),
        (24_001, FourFive),
        (34_285, FourFive),
        (34_286, EightTen),
        (70_000, EightTen),
        (200_000, EightTen),
    ] {
        assert_eq!(format_for((long, 100)), want, "{long}");
        assert_eq!(format_for((100, long)), want, "{long} on end");
        let pitch = format_mm(want) * 1000.0 / f64::from(long);
        assert!(pitch >= PICKED_UM || long > 70_000, "{long}: {pitch}");
    }
    assert_eq!(format_for((0, 0)), Mm35);
}

/// An edit with Film on from before the formats has none written, and on
/// a picture a switch-on would pick a larger one for it still prints at
/// 35 mm, to the bit, and is written back as it was.
#[test]
fn an_edit_without_a_format_prints_at_35_mm_on_a_large_picture() {
    let pack = test_pack();
    let names = film(&pack);
    let json = format!(
        r#"{{"version": 10, "film": {{"enabled": true, "negative": "{}", "paper": "{}", "base": 0.25}}}}"#,
        names.negative, names.paper
    );
    let edit = greycard_edit::Edit::from_json(&json).unwrap();
    let (w, h) = (10_400, 6);
    assert_ne!(format_for((w as u32, h as u32)), FilmFormat::Mm35);
    assert!(edit.film.chosen());
    let img = frame(w, h);
    let print = |f: &greycard_edit::Film| {
        let stage = stage_with(&pack, f, 0.0).unwrap();
        match apply_with(&pack, img.clone(), &stage, &|| false).unwrap() {
            Applied::Printed(out, _) => (out.data, stage),
            Applied::GaveWay => panic!("gave way unasked"),
        }
    };
    let (out, stage) = print(&edit.film);
    let p = Params {
        exposure_ev: 0.0,
        print_exposure: 2f64.powf(0.25),
        ..Params::new()
    };
    let profile = pack.profile(&stage.negative).unwrap();
    let sp = SpatialParams::for_film(profile, pixel_um(FORMAT_MM, w, h), SEED);
    let direct = Film::new(&pack, &stage.negative, &stage.paper, &p, &sp)
        .unwrap()
        .render(
            &Image {
                w,
                h,
                data: img.data.clone(),
            },
            PATH,
            3,
        );
    assert!(out == direct.data, "35 mm to the bit");
    let mut larger = edit.film.clone();
    larger.format = FilmFormat::SixSix;
    assert!(print(&larger).0 != out, "another format is another print");
    assert!(!edit.to_json().contains("\"format\""));
}
