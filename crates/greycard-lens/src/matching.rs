//! Finding a file's camera and lens in the database. Names are
//! compared as bags of tokens, letters and numbers apart and case
//! aside, so "RF24-105mm F4 L IS USM" as a camera writes it meets
//! "Canon RF 24-105mm F4L IS USM" as the database has it.

use crate::db::{Camera, Database, Lens, LensType};

/// A name as tokens: runs of letters and runs of digits (a decimal
/// point kept inside a number), lower case, with a few tokens dropped
/// that say nothing. A star after letters stays on them, since it
/// names a line of its own (Pentax's "DA*" is not its "DA"), and an
/// "f" is dropped only as an aperture's, before a number or a slash
/// ("F2.8", "f/4"): elsewhere it is a line too ("Pentax-F 28mm").
pub fn tokens(name: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut digits = false;
    let flush = |cur: &mut String, out: &mut Vec<String>, next: Option<char>| {
        if !cur.is_empty() {
            let t = cur.trim_end_matches('.').to_string();
            let aperture = t == "f" && next.is_some_and(|c| c.is_ascii_digit() || c == '/');
            if !t.is_empty() && !aperture && !NOISE.contains(&t.as_str()) {
                out.push(t);
            }
            cur.clear();
        }
    };
    for ch in name.chars() {
        if ch.is_ascii_digit() {
            if !digits {
                flush(&mut cur, &mut out, Some(ch));
            }
            digits = true;
            cur.push(ch);
        } else if ch == '.' && digits && !cur.is_empty() {
            cur.push(ch);
        } else if ch.is_alphabetic() {
            if digits {
                flush(&mut cur, &mut out, Some(ch));
            }
            digits = false;
            cur.extend(ch.to_lowercase());
        } else if ch == '*' && !digits && !cur.is_empty() {
            cur.push(ch);
            flush(&mut cur, &mut out, Some(ch));
        } else {
            flush(&mut cur, &mut out, Some(ch));
            digits = false;
        }
    }
    flush(&mut cur, &mut out, None);
    out
}

/// Tokens that appear or not at a maker's whim.
const NOISE: &[&str] = &["mm", "lens", "the", "asph", "aspherical"];

/// The maker's own tokens, dropped from a name before comparison.
fn without_maker(tokens: Vec<String>, maker: &str) -> Vec<String> {
    without_makers(tokens, [maker])
}

/// The tokens of each of a maker's names, dropped from a name: a body
/// filed under "Ricoh Imaging Company, Ltd." and named "Pentax K-1"
/// is a K-1.
fn without_makers<'a>(
    mut tokens: Vec<String>,
    makers: impl IntoIterator<Item = &'a str>,
) -> Vec<String> {
    let maker: Vec<String> = makers.into_iter().flat_map(self::tokens).collect();
    tokens.retain(|t| !maker.contains(t));
    tokens
}

/// How well a database name fits a name a file gives: one when the
/// tokens are the same set, less as they differ, none when a number
/// on either side is missing from the other (a 24-70 is not a
/// 24-105, whatever else they share).
///
/// A code, three digits with a leading zero (Sigma's year, "Art 019";
/// Tamron's model, "A065"), is never a focal length: read as one, a
/// Mark II's "024" would be the 24 of a 24-70. When both names carry
/// codes they must be the same ones, which tells Tamron's A056 from its
/// A065; when only one does, its codes are left out, since a body and
/// the database each write them or not as they like, but then most of
/// the rest must agree: a name sharing only its numbers and a word or
/// two is another design of the maker's ("85mm f/1.4 EX DG HSM" against
/// "85mm F1.4 DG DN | Art 020" is 0.43; the right ones are 0.67 and up).
pub fn score(file: &[String], db: &[String]) -> Option<f32> {
    let code = |n: &String| n.len() == 3 && n.starts_with('0') && !n.contains('.');
    let codes = |t: &[String]| {
        let mut c: Vec<String> = t.iter().filter(|n| code(n)).cloned().collect();
        c.sort();
        c.dedup();
        c
    };
    let (fc, dc) = (codes(file), codes(db));
    if !fc.is_empty() && !dc.is_empty() && fc != dc {
        return None;
    }
    let keep_codes = !fc.is_empty() && !dc.is_empty();
    let file: Vec<String> = file
        .iter()
        .filter(|t| keep_codes || !code(t))
        .cloned()
        .collect();
    let db: Vec<String> = db
        .iter()
        .filter(|t| keep_codes || !code(t))
        .cloned()
        .collect();
    let (file, db) = (&file[..], &db[..]);
    let numbers = |t: &[String]| {
        t.iter()
            .filter(|t| t.chars().next().is_some_and(|c| c.is_ascii_digit()) && !code(t))
            .cloned()
            .collect::<Vec<_>>()
    };
    let (fn_, dn) = (numbers(file), numbers(db));
    if fn_.is_empty() || dn.is_empty() {
        return None;
    }
    let same_number = |a: &str, b: &str| {
        a == b
            || matches!((a.parse::<f32>(), b.parse::<f32>()), (Ok(x), Ok(y)) if (x - y).abs() < 0.05)
    };
    if !fn_.iter().all(|n| dn.iter().any(|m| same_number(n, m)))
        || !dn.iter().all(|n| fn_.iter().any(|m| same_number(n, m)))
    {
        return None;
    }
    let common = file.iter().filter(|t| db.contains(t)).count();
    let union = file.len() + db.len() - common;
    if union == 0 {
        return None;
    }
    // A name the same but for a code one side leaves out is a hair
    // short of one the same outright, so the entry that is the name wins
    // a tie with one that only resembles it.
    let ignored = !keep_codes && (!fc.is_empty() || !dc.is_empty());
    let s = common as f32 / union as f32;
    if ignored && s < 0.6 {
        return None;
    }
    Some(s - if ignored { 0.001 } else { 0.0 })
}

/// Whether every token of `part` is in `whole` in the same order, with
/// any of `whole`'s others between them. A token the same as the one
/// before it may take that one's match: lensfun's "Stylus1,1s" is
/// `stylus 1 1 s`, and the camera writes "Stylus1s", one 1.
fn in_order(part: &[String], whole: &[String]) -> bool {
    let mut rest = whole.iter();
    let mut before: Option<&String> = None;
    part.iter().all(|t| {
        let found = before == Some(t) || rest.any(|w| w == t);
        before = Some(t);
        found
    })
}

/// How many tokens a name has, one that repeats the one before it not
/// counted: what [`in_order`] needs of the other name.
fn distinct_len(tokens: &[String]) -> usize {
    tokens.len() - tokens.windows(2).filter(|w| w[0] == w[1]).count()
}

#[cfg(feature = "testing")]
thread_local! {
    static CAMERA_LOOKUPS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// How many times this thread has looked a body up with
/// [`Database::camera`], a walk of every camera: for a test that a
/// caller does it once, not once a row.
#[cfg(feature = "testing")]
pub fn camera_lookups() -> usize {
    CAMERA_LOOKUPS.with(std::cell::Cell::get)
}

impl Database {
    /// The camera a file's make and model name, if one does.
    pub fn camera(&self, make: &str, model: &str) -> Option<&Camera> {
        #[cfg(feature = "testing")]
        CAMERA_LOOKUPS.with(|n| n.set(n.get() + 1));
        let named = without_maker(tokens(model), make);
        let mut best: Option<(f32, &Camera)> = None;
        for c in &self.cameras {
            if !c.makers().any(|m| same_maker(m, make)) {
                continue;
            }
            // Each of the body's maker names dropped from both sides:
            // the EXIF's "PENTAX K-1" from "RICOH IMAGING COMPANY,
            // LTD." is the database's "Pentax K-1" filed under Ricoh.
            let file = without_makers(named.clone(), c.makers());
            for m in &c.models {
                let db = without_makers(tokens(m), c.makers());
                if db.is_empty() {
                    continue;
                }
                // The same name, or one that has a word more (a
                // camera's own name has a maker's flourish or two the
                // database left out); a mark or a generation more is
                // another camera. In order, unlike a lens's: a body's
                // tokens are its name, and the same ones moved are
                // another body (the X100T is not the X-T100).
                let s = if db == file {
                    1.0
                } else if in_order(&db, &file) {
                    distinct_len(&db) as f32 / file.len().max(1) as f32
                } else {
                    continue;
                };
                if best.is_none_or(|(b, _)| s > b) {
                    best = Some((s, c));
                }
            }
        }
        best.filter(|(s, _)| *s >= 0.75).map(|(_, c)| c)
    }

    /// The lens a file's lens name names, among those that fit the
    /// camera's mount when the camera is known, that cover `focal`
    /// when it is, and that draw straight lines. When nothing fits
    /// the mount the name is tried across every mount: a third-party
    /// lens is the same glass in each, and the database lists the
    /// mounts its calibrators had. Only then: a native lens spelled a
    /// little differently is nearer than another design off the mount
    /// that spells it alike. On either rung a name whose mount or
    /// format word contradicts the file's is not taken (see
    /// [`contradicts`]), nor another maker's lens for a file naming a
    /// line of its own maker's (see [`strays`]): a wrong correction is
    /// worse than none, and the picker still offers either by hand.
    pub fn lens(
        &self,
        camera: Option<&Camera>,
        lens_make: Option<&str>,
        lens_model: &str,
        focal: Option<f32>,
    ) -> Option<&Lens> {
        let mounts = camera.map(|c| self.mounts_taken(&c.mount));
        let crop = camera.map(|c| c.crop_factor);
        self.lens_for(mounts.as_deref(), crop, lens_make, lens_model, focal)
            .or_else(|| {
                let c = camera?;
                let found = self.lens_for(None, crop, lens_make, lens_model, focal);
                if let Some(l) = found {
                    log::debug!(
                        "lens {lens_model}: none on {}, {} taken off the mount",
                        c.mount,
                        l.name()
                    );
                }
                found
            })
    }

    /// The best match for the name among the lenses on `mounts` (any
    /// mount when none). Of two entries of one name, the calibration
    /// for the body at `crop` (see [`better_for`]); of two names, the
    /// first.
    fn lens_for(
        &self,
        mounts: Option<&[&str]>,
        crop: Option<f32>,
        lens_make: Option<&str>,
        lens_model: &str,
        focal: Option<f32>,
    ) -> Option<&Lens> {
        let named = tokens(lens_model);
        let mut best: Option<(f32, &Lens)> = None;
        for l in &self.lenses {
            if l.kind != LensType::Rectilinear {
                continue;
            }
            if let Some(mounts) = mounts
                && !l.mounts.iter().any(|m| mounts.contains(&m.as_str()))
            {
                continue;
            }
            if let Some(f) = focal
                && let Some((lo, hi)) = l.focal_range()
                && (f < lo * 0.9 || f > hi * 1.1)
            {
                continue;
            }
            // The database's first maker name alone: another of its
            // names dropped from both sides is a word the two no longer
            // share, and a lens of another maker's then ties with the
            // right one ("Meike 85mm f/1.8" against "Meike SL 85mm F1.8
            // STM PRO", filed under "Meke").
            let file = without_maker(named.clone(), &l.maker);
            // The name of the maker's with lines, when one has them: a
            // lens filed under "Ricoh Imaging Company" is Pentax's.
            let lined = l
                .makers()
                .find(|m| lines_of(m).is_some())
                .unwrap_or(&l.maker);
            for m in &l.models {
                let db = without_maker(tokens(m), &l.maker);
                if contradicts(&file, &db, lined) || strays(&named, lens_make, lined, &db) {
                    continue;
                }
                let Some(mut s) = score(&file, &db) else {
                    continue;
                };
                if lens_make.is_some_and(|mk| l.makers().any(|m| same_maker(m, mk))) {
                    s += 0.05;
                }
                let better = match best {
                    None => true,
                    Some((b, o)) => {
                        s > b
                            || (s == b
                                && o.name() == l.name()
                                && crop.is_some_and(|c| better_for(l, o, c)))
                    }
                };
                if better {
                    best = Some((s, l));
                }
            }
        }
        best.filter(|(s, _)| *s >= 0.4).map(|(_, l)| l)
    }
}

/// Whether a lens's calibration covers a body at `crop`: made on a
/// sensor as large as the body's or larger, a twentieth over allowed
/// for the database's rounding. lensfun's own lookup takes no lens
/// calibrated on a smaller sensor than the camera's, "since the
/// mathematical models of the lens can be incorrect for sensor sizes
/// larger than the one used for calibration" (`lfDatabase::FindLenses`).
fn covers(lens: &Lens, crop: f32) -> bool {
    lens.crop_factor <= crop * 1.05
}

/// Whether `a` is the better of two calibrations of one lens for a
/// body at `crop`: one that [`covers`] the body over one that does
/// not, then the one nearer its sensor size. We only prefer here and
/// never refuse: the database calibrates many full-frame lenses on crop
/// bodies alone, and that calibration is the lens's on any body.
fn better_for(a: &Lens, b: &Lens, crop: f32) -> bool {
    match (covers(a, crop), covers(b, crop)) {
        (true, false) => true,
        (false, true) => false,
        _ => nearer(a, b, crop),
    }
}

/// A maker's lines of lenses, each as the words that name it.
type Lines = &'static [&'static [&'static str]];

/// The makers whose lens names say their mount or format in a word,
/// the brands a name of theirs may begin with, and the words, one slice
/// a line of lenses, as tokens: Leica's M, TL (once T), SL, R, and S;
/// Canon's RF, EF, and FD, the S of EF-S and RF-S, the M of EF-M,
/// and its TS-E and MP-E; Nikon's Z and its F lenses' AF and AI
/// (AI-S written "AiS" too); Sony's FE, E, and DT; Pentax's D FA, FA
/// (once F, mostly the same glass in a new barrel), DA, A, M, K,
/// Limited, and Takumar, a star a line of its own ("FA*"). A word of
/// two tokens is a phrase, the two in a row: the D of a D FA, never a
/// Samsung "D-XENON"'s.
///
/// The last says whether a name's lines are read as a set (see
/// [`contradicts`]): Canon's and Pentax's names carry every line they
/// are of, so an EF-S is not an EF, nor a D FA* an FA. Another maker's
/// name may carry a word of a line by chance (a Viltrox's "AF" says it
/// focuses itself), and only a line each carries that the other does
/// not tells two of theirs apart.
const LINES: &[(&str, &[&str], Lines, bool)] = &[
    (
        "leica",
        &["leica"],
        &[&["m"], &["tl", "t"], &["sl"], &["r"], &["s"]],
        false,
    ),
    (
        "canon",
        &["canon"],
        &[
            &["rf"],
            &["ef"],
            &["fd", "fdn"],
            &["s"],
            &["m"],
            &["ts"],
            &["mp"],
        ],
        true,
    ),
    (
        "nikon",
        &["nikon", "nikkor"],
        &[&["z"], &["af", "ai", "ais"]],
        false,
    ),
    ("sony", &["sony"], &[&["fe"], &["e"], &["dt"]], false),
    (
        "pentax",
        &["pentax"],
        &[
            &["d fa", "d fa*"],
            &["f", "fa"],
            &["f*", "fa*"],
            &["da"],
            &["da*"],
            &["a"],
            &["a*"],
            &["m"],
            &["k"],
            &["limited"],
            &["takumar"],
        ],
        true,
    ),
];

/// Whether a name, as tokens, carries a word of a line: a token, or
/// for a phrase ("d fa") its tokens in a row.
fn has(name: &[String], word: &str) -> bool {
    let words: Vec<&str> = word.split(' ').collect();
    name.windows(words.len())
        .any(|w| w.iter().zip(&words).all(|(t, x)| t == x))
}

/// Whether a name, as tokens, carries any word of `line`.
fn on(name: &[String], line: &[&str]) -> bool {
    line.iter().any(|w| has(name, w))
}

/// The lines of `maker`'s, when it is one of [`LINES`], and whether
/// its names' lines are read as a set.
fn lines_of(maker: &str) -> Option<(&'static str, Lines, bool)> {
    let first = tokens(maker).into_iter().next()?;
    LINES
        .iter()
        .find(|(m, ..)| *m == first)
        .map(|(m, _, lines, whole)| (*m, *lines, *whole))
}

/// Whether a name of `maker`'s, `db` as tokens, strays from a file
/// whose name, `named` as tokens, is of a line of another maker's: the
/// file's lens make is that maker, or the name begins with its brand
/// ("NIKKOR Z"), and the candidate does not carry the line's word, nor
/// the brand when the name begins with it (a third party's "Z" says
/// its mount, not that it is a Nikkor). With its own maker's sibling
/// refused (see [`contradicts`]) or absent, a 50 mm f/1.8 of anyone's
/// would otherwise do.
fn strays(named: &[String], lens_make: Option<&str>, maker: &str, db: &[String]) -> bool {
    let brand = named.first().and_then(|first| {
        LINES
            .iter()
            .find(|(_, brands, ..)| brands.contains(&first.as_str()))
            .map(|(m, _, lines, _)| (*m, *lines, first.as_str()))
    });
    let own = lens_make
        .and_then(lines_of)
        .map(|(m, lines, _)| (m, lines))
        .or(brand.map(|(m, lines, _)| (m, lines)));
    let Some((own, lines)) = own else {
        return false;
    };
    if lines_of(maker).is_some_and(|(m, ..)| m == own) {
        return false;
    }
    // Of a maker whose lines are a set, a line of one letter (Canon's
    // S, Pentax's A) is the line only in a name that says it is the
    // maker's ("smc PENTAX-A"): a third party's "| A" or "(A16)" sold
    // for the mount is no Pentax line. Leica's M is its line alone.
    let Some((_, brands, _, whole)) = LINES.iter().find(|(m, ..)| *m == own) else {
        return false;
    };
    let branded = brands.iter().any(|b| has(named, b));
    let fired: Vec<&&[&str]> = lines
        .iter()
        .filter(|line| (!whole || branded || line.iter().any(|w| w.len() > 1)) && on(named, line))
        .collect();
    if fired.is_empty() {
        return false;
    }
    // A word of one letter in another maker's name is its own
    // business (Pentax's "Pentax-M"), not the line's.
    let carries = |line: &[&str]| line.iter().any(|w| w.len() > 1 && has(db, w));
    fired.iter().any(|line| !carries(line))
        || brand.is_some_and(|(m, _, b)| m == own && !on(db, &[b]))
}

/// Whether a database name of `maker`'s is for another line of lenses
/// than the file's name says: each carries one line's word and not the
/// other's ("Summilux-M" against "Summilux-TL", "FE" against "E"), or,
/// for a maker whose lines are read as a set (see [`LINES`]), both
/// carry lines and not the same ones ("EF-S" against "EF", "D FA*"
/// against "FA", "FA" against "D FA"); or the file's carries another
/// maker's line in a word of two letters or more, which no maker shares
/// ("FE" against Canon's "RF"). A name with no such word contradicts
/// nothing.
fn contradicts(file: &[String], db: &[String], maker: &str) -> bool {
    let Some((first, lines, whole)) = lines_of(maker) else {
        return false;
    };
    let carried = |name: &[String]| lines.iter().map(|l| on(name, l)).collect::<Vec<_>>();
    let (f, d) = (carried(file), carried(db));
    let only = |a: &[bool], b: &[bool]| a.iter().zip(b).any(|(x, y)| *x && !*y);
    let own = if whole {
        f.contains(&true) && d.contains(&true) && f != d
    } else {
        only(&f, &d) && only(&d, &f)
    };
    let foreign = || {
        LINES
            .iter()
            .filter(|(m, ..)| *m != first)
            .flat_map(|(_, _, ls, _)| ls.iter().flat_map(|l| l.iter()))
            .any(|w| {
                w.len() > 1
                    && on(file, &[w])
                    && !on(db, &[w])
                    && !lines.iter().any(|l| l.contains(w))
            })
            && lines.iter().any(|l| on(db, l))
    };
    own || foreign()
}

impl Database {
    /// The lenses a body takes, to be picked from by hand: the ones on
    /// its mount or a mount it takes that draw straight lines, one a
    /// name (the entry calibrated nearest the body's sensor size),
    /// sorted by name.
    pub fn lenses_for(&self, camera: &Camera) -> Vec<&Lens> {
        let mounts = self.mounts_taken(&camera.mount);
        self.one_a_name(camera.crop_factor, |l| {
            l.mounts.iter().any(|m| mounts.contains(&m.as_str()))
        })
    }

    /// The lenses on none of the body's mounts that draw straight
    /// lines, for a lens on an adapter: one a name, nearest the body's
    /// sensor size, sorted by name. The glass is the same on any
    /// mount; the database lists the mounts its calibrators had.
    pub fn lenses_off_mount(&self, camera: &Camera) -> Vec<&Lens> {
        let on_mount = self.names_on_mount(camera);
        self.one_a_name(camera.crop_factor, |l| !on_mount.contains(l.name()))
    }

    /// The names of the straight-line lenses the body's mounts take.
    fn names_on_mount(&self, camera: &Camera) -> std::collections::HashSet<&str> {
        let mounts = self.mounts_taken(&camera.mount);
        self.lenses
            .iter()
            .filter(|l| {
                l.kind == LensType::Rectilinear
                    && l.mounts.iter().any(|m| mounts.contains(&m.as_str()))
            })
            .map(Lens::name)
            .collect()
    }

    /// The straight-line lenses `keep` keeps, one a name (the entry
    /// calibrated nearest `crop`), sorted by name.
    fn one_a_name(&self, crop: f32, keep: impl Fn(&Lens) -> bool) -> Vec<&Lens> {
        let mut out: Vec<&Lens> = Vec::new();
        for l in self
            .lenses
            .iter()
            .filter(|l| l.kind == LensType::Rectilinear && keep(l))
        {
            match out.iter_mut().find(|o| o.name() == l.name()) {
                Some(o) => {
                    if nearer(l, o, crop) {
                        *o = l;
                    }
                }
                None => out.push(l),
            }
        }
        out.sort_by_key(|l| l.name().to_lowercase());
        out
    }

    /// The lens of this name for `camera`: as [`Database::lenses_for`]
    /// gives it when it is among them, else as
    /// [`Database::lenses_off_mount`] does, a lens on an adapter. For a
    /// body the database does not know, the first straight-line entry
    /// of the name.
    pub fn lens_named(&self, camera: Option<&Camera>, name: &str) -> Option<&Lens> {
        match camera {
            Some(c) => self
                .lenses_for(c)
                .into_iter()
                .find(|l| l.name() == name)
                .or_else(|| {
                    // Off the mount: the entry of the name nearest the
                    // body's sensor size, as `lenses_off_mount` has it,
                    // in one pass. A name on the mount was found above.
                    self.lenses
                        .iter()
                        .filter(|l| l.kind == LensType::Rectilinear && l.name() == name)
                        .reduce(|best, l| {
                            if nearer(l, best, c.crop_factor) {
                                l
                            } else {
                                best
                            }
                        })
                }),
            None => self
                .lenses
                .iter()
                .find(|l| l.kind == LensType::Rectilinear && l.name() == name),
        }
    }
}

/// Whether `a` was calibrated nearer the sensor size `crop` than `b`,
/// by ratio.
fn nearer(a: &Lens, b: &Lens, crop: f32) -> bool {
    let off = |l: &Lens| (l.crop_factor.max(0.01) / crop.max(0.01)).ln().abs();
    off(a) < off(b)
}

impl Database {
    /// The fixed lens of a body whose file names no lens: a lens on
    /// the body's own mount when that mount is a compact's (see
    /// [`Database::is_fixed_mount`]), drawing straight lines, and
    /// covering `focal` when it is known.
    ///
    /// lensfun calibrates a compact twice where it can: on the camera's
    /// own JPEGs, which the camera has already corrected, and on CHDK's
    /// DNGs, the sensor as it is. Such a body shoots raw only through
    /// CHDK, so for a `raw` the CHDK entry is taken when there is one,
    /// and for a picture that is not a raw it never is: it would
    /// correct a corrected picture twice.
    ///
    /// When several are still left, the one that is the plain body (no
    /// converter, no macro distance) is taken if there is exactly one;
    /// otherwise none, since a wrong profile is worse than no profile.
    pub fn fixed_lens(&self, camera: &Camera, focal: Option<f32>, raw: bool) -> Option<&Lens> {
        if !self.is_fixed_mount(&camera.mount) {
            return None;
        }
        let fits: Vec<&Lens> = self
            .lenses
            .iter()
            .filter(|l| l.kind == LensType::Rectilinear && l.mounts.contains(&camera.mount))
            .filter(|l| match (focal, l.focal_range()) {
                (Some(f), Some((lo, hi))) => f >= lo * 0.9 && f <= hi * 1.1,
                _ => true,
            })
            .collect();
        let take_chdk = raw && fits.iter().any(|l| is_chdk(l.name()));
        let fits: Vec<&Lens> = fits
            .into_iter()
            .filter(|l| is_chdk(l.name()) == take_chdk)
            .collect();
        match fits[..] {
            [] => None,
            [one] => Some(one),
            _ => {
                let mut plain = fits.into_iter().filter(|l| is_plain(l.name()));
                match (plain.next(), plain.next()) {
                    (Some(one), None) => Some(one),
                    _ => None,
                }
            }
        }
    }

    /// Whether a mount is a fixed lens's: lensfun gives a compact (or
    /// a phone, an action camera, a bridge camera) a mount of its own
    /// that it never defines, where every interchangeable mount has a
    /// `<mount>` entry with the mounts it takes. So a mount that has
    /// no entry, that no entry takes, and whose lenses sit on no
    /// defined mount besides.
    pub fn is_fixed_mount(&self, mount: &str) -> bool {
        let defined = |m: &str| self.mounts.iter().any(|d| d.name == m);
        !defined(mount)
            && !self
                .mounts
                .iter()
                .any(|d| d.compatible.iter().any(|c| c == mount))
            && !self
                .lenses
                .iter()
                .filter(|l| l.mounts.iter().any(|m| m == mount))
                .any(|l| l.mounts.iter().any(|m| defined(m)))
    }
}

/// Whether a compact's lens entry is calibrated on CHDK's DNGs.
fn is_chdk(name: &str) -> bool {
    name.to_lowercase().contains("chdk")
}

/// Whether a compact's lens entry is the body as it comes: "X &
/// compatibles" or "X & compatibles (Standard)", where its siblings
/// add a converter or a macro distance ("X & compatibles, with
/// WC-E63").
fn is_plain(name: &str) -> bool {
    let n = name.trim().to_lowercase();
    let n = n.strip_suffix("(standard)").unwrap_or(&n).trim_end();
    n.ends_with("& compatibles")
}

/// Whether two maker names are the same maker: the first token
/// agrees ("Canon" and "Canon Inc.", "NIKON CORPORATION" and "Nikon").
pub fn same_maker(a: &str, b: &str) -> bool {
    match (tokens(a).first(), tokens(b).first()) {
        (Some(x), Some(y)) => x == y,
        _ => false,
    }
}

#[cfg(test)]
mod tests;
