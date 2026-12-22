use super::*;

/// The pack the tests read: greycard-film's made pack, handed to the
/// engine for the process ([`use_made_pack`]), so these run everywhere.
fn test_pack() -> Arc<Pack> {
    use_made_pack()
}

/// The real pack, where `GREYCARD_FILM_DATA` names one: for the ignored
/// tests that check what only its stocks can say.
fn real_pack() -> Arc<Pack> {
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
    for (grain, slide) in [(false, false), (true, false), (true, true)] {
        let mut f = film(&pack);
        f.grain = grain;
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
            let Applied::Printed(dev, _) = apply_on_device(&ctx, &img, &stage, &|| false).unwrap()
            else {
                panic!("gave way unasked")
            };
            print!("grain {grain}, slide {slide}, {size:?}: ");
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
        let Applied::Printed(dev, _) = apply_on_device(&ctx, &img, &stage, &|| false).unwrap()
        else {
            panic!("gave way unasked")
        };
        print!("{filter:?}: ");
        assert_device_print(&pack, &stage, &img, &dev, &cpu);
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
    let short = apply_on_device(&ctx, &img, &stage, &|| false);
    assert!(matches!(
        short,
        Err(greycard_gpu::Error::OutOfMemory { .. })
    ));
    // What the walk does with it, at the size of the picture it holds.
    ctx.film_short_of_memory(img.width, img.height);
    let failures = ctx.memory_failures();
    match apply_on_device(&ctx, &img, &stage, &|| false) {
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
    let r = apply_on_device(&ctx, &img, &stage, &|| true).unwrap();
    assert!(matches!(r, Applied::GaveWay));
    let asked = std::cell::Cell::new(0);
    let give_way = || {
        asked.set(asked.get() + 1);
        asked.get() > 20
    };
    let r = apply_on_device(&ctx, &img, &stage, &give_way).unwrap();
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
    let r = apply_on_device(&ctx, &img, &stage, &give_way).unwrap();
    assert!(matches!(r, Applied::GaveWay));
    assert!(
        ctx.film_seconds_per_megapixel().is_none(),
        "none from a print that gave way"
    );
    stage.size = Some((32, 24));
    let r = apply_on_device(&ctx, &img, &stage, &|| false).unwrap();
    assert!(matches!(r, Applied::Printed(_, _)));
    assert!(
        ctx.film_seconds_per_megapixel().is_none(),
        "none from a quick print"
    );
    stage.size = None;
    let r = apply_on_device(&ctx, &img, &stage, &|| false).unwrap();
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
    assert!(
        papers(&pack)
            .iter()
            .all(|s| pack.profile(&s.id).unwrap().is_print())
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
                let g = guide.at(at as f32 + 0.5, h as f32 / 2.0 + 0.5);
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
