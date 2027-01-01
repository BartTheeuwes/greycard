//! One name for one camera, and one for one lens, however the file
//! that names it spells it.
//!
//! A raw is named by the decoder's tables ("Sony ILCE-7M4", "RF 50mm
//! F1.2L USM") and a camera JPEG by its own EXIF ("SONY ILCE-7M4",
//! "RF50mm F1.2 L USM"). What we list and group by goes through here;
//! what a file says of itself, in an index row, a sidecar, or an
//! export's EXIF, stays as the file has it.
//!
//! Each kind has two functions. [`camera`] and [`lens`] give the name
//! to show: the decoder's for one its tables know, and the name given
//! for any other. [`camera_key`] and [`lens_key`] give what two names
//! are compared by: the same for two spellings of one body or lens,
//! known to the tables or not. The rules only undo spelling (case,
//! spaces, "f/2.8" or "F2.8", "4.0" or "4", the maker said or not) and
//! never guess: names that differ in any word or number are two.

use std::collections::HashMap;
use std::sync::OnceLock;

use crate::decode::rawler_backend;
use crate::raw::camera_name;

/// A name with the spaces around it gone and those within it single.
fn tidy(name: &str) -> String {
    name.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// A table of keys to what each stands for, a key two things claim
/// left out: it tells neither.
struct Unique<T>(HashMap<String, Option<T>>);

impl<T: Clone + PartialEq> Unique<T> {
    fn new() -> Self {
        Unique(HashMap::new())
    }

    fn put(&mut self, key: String, is: T) {
        if key.is_empty() {
            return;
        }
        self.0
            .entry(key)
            .and_modify(|held| {
                if held.as_ref() != Some(&is) {
                    *held = None;
                }
            })
            .or_insert(Some(is));
    }

    fn get(&self, key: &str) -> Option<&T> {
        self.0.get(key)?.as_ref()
    }
}

/// A camera's name as the decoder's table is asked for it: its letters
/// and digits, lowercase, and a plus, which tells a P25+ from a P25.
/// The word "Mark" goes: the decoder's own earlier tables wrote "EOS R5
/// II" for the "EOS R5 Mark II" of today's, and no two of its bodies
/// are apart by the word alone.
fn body_key(name: &str) -> String {
    name.split_whitespace()
        .filter(|w| !w.eq_ignore_ascii_case("mark"))
        .flat_map(str::chars)
        .filter(|c| c.is_alphanumeric() || *c == '+')
        .flat_map(char::to_lowercase)
        .collect()
}

/// The decoder's bodies, each by every way a file may spell it: the
/// make and the model as the EXIF has them or cleaned, joined as
/// [`camera_name`] joins them.
fn bodies() -> &'static Unique<String> {
    static BODIES: OnceLock<Unique<String>> = OnceLock::new();
    BODIES.get_or_init(|| {
        let mut out = Unique::new();
        for body in rawler_backend::bodies() {
            for (exif, clean) in &body.models {
                if clean.is_empty() {
                    continue;
                }
                let shown = camera_name(&body.clean_make, clean);
                for make in [&body.make, &body.clean_make] {
                    for model in [exif, clean] {
                        out.put(body_key(&camera_name(make, model)), shown.clone());
                    }
                }
            }
        }
        out
    })
}

/// The camera `name` (a make and a model joined by [`camera_name`]) as
/// we show it: as the decoder names the body, or as given for a body it
/// does not know.
pub fn camera(name: &str) -> String {
    bodies()
        .get(&body_key(name))
        .cloned()
        .unwrap_or_else(|| tidy(name))
}

/// What a camera's name is compared by: one for every spelling of a
/// body the decoder knows, and the name with its case folded for any
/// other.
pub fn camera_key(name: &str) -> String {
    camera(name).to_lowercase()
}

/// A lens's name as words: runs of letters and numbers, lowercase, in
/// their order, with what only spells it differently gone. An aperture
/// is one word however written ("F2.8", "f/2.8", a "1:2.8" after the
/// millimeters), each end of a range its own ("F2-2.8", "F2-F2.8"), and
/// a number has no trailing zeros. A star stays on its word (a "DA*" is
/// not a "DA") and a plus is a word (a teleconverter's). Brackets,
/// bars, hyphens, and points between words go; a sign we do not know
/// stays.
fn words(name: &str) -> Vec<String> {
    let chars: Vec<char> = name.chars().flat_map(char::to_lowercase).collect();
    let digit = |i: usize| chars.get(i).is_some_and(char::is_ascii_digit);
    // The number starting at `i`, and where it ends.
    let number = |i: usize| -> (String, usize) {
        let mut end = i;
        while digit(end) {
            end += 1;
        }
        let mut whole = true;
        if chars.get(end) == Some(&'.') && digit(end + 1) {
            whole = false;
            end += 1;
            while digit(end) {
                end += 1;
            }
        }
        let text: String = chars[i..end].iter().collect();
        let text = if whole {
            text
        } else {
            text.trim_end_matches('0').trim_end_matches('.').to_string()
        };
        (text, end)
    };
    // Where an aperture's number starts, for an "f" at `i`.
    let aperture = |i: usize| -> Option<usize> {
        (chars.get(i) == Some(&'f'))
            .then_some(i + 1 + usize::from(chars.get(i + 1) == Some(&'/')))
            .filter(|n| digit(*n))
    };
    let mut out: Vec<String> = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        let ratio = out.last().is_some_and(|w| w == "mm")
            && c == '1'
            && chars.get(i + 1) == Some(&':')
            && digit(i + 2);
        if let Some(at) = aperture(i).or(ratio.then_some(i + 2)) {
            let (n, mut end) = number(at);
            out.push(format!("f{n}"));
            // The other end of a range, its "f" said again or not.
            if chars.get(end) == Some(&'-') {
                let far = aperture(end + 1).unwrap_or(end + 1);
                if digit(far) {
                    let (n, e) = number(far);
                    out.push(format!("f{n}"));
                    end = e;
                }
            }
            i = end;
        } else if c.is_ascii_digit() {
            let (n, end) = number(i);
            out.push(n);
            i = end;
        } else if c.is_alphabetic() {
            let start = i;
            while i < chars.len() && chars[i].is_alphabetic() {
                // "mmF1.2": the aperture is a word of its own.
                if i > start && aperture(i).is_some() && chars[start..i] == ['m', 'm'] {
                    break;
                }
                i += 1;
            }
            let mut word: String = chars[start..i].iter().collect();
            if chars.get(i) == Some(&'*') {
                word.push('*');
                i += 1;
            }
            out.push(word);
        } else {
            if !(c.is_whitespace() || "()[]|/-_,.:;&'\"".contains(c)) {
                out.push(c.to_string());
            }
            i += 1;
        }
    }
    line_letter(&mut out);
    out
}

/// Sigma's line as one letter: the camera writes "| Art 019" (or
/// "A019"), the line and the year of the design, where the decoder's
/// table has "| A". Only in a name with one of Sigma's own format words
/// (DG, DC, DN), since another maker's "A014" is a model of its own.
fn line_letter(words: &mut Vec<String>) {
    if !words
        .iter()
        .any(|w| matches!(w.as_str(), "dg" | "dc" | "dn"))
    {
        return;
    }
    let year = |w: Option<&String>| {
        w.is_some_and(|w| {
            w.len() == 3 && w.starts_with('0') && w.bytes().all(|b| b.is_ascii_digit())
        })
    };
    for at in 0..words.len() {
        let coded = year(words.get(at + 1));
        let letter = match words[at].as_str() {
            "art" => "a",
            "contemporary" => "c",
            "sports" => "s",
            "a" if coded => "a",
            "c" if coded => "c",
            "s" if coded => "s",
            _ => continue,
        };
        words[at] = letter.to_string();
        if coded {
            words.remove(at + 1);
        }
        return;
    }
}

/// Words any maker's lens may carry: a name of these and numbers alone
/// ("AF 35mm F1.8") tells no one maker's lens.
const ANYONES: &[&str] = &[
    "ae",
    "af",
    "air",
    "apo",
    "as",
    "asph",
    "aspherical",
    "ed",
    "ef",
    "fe",
    "fisheye",
    "if",
    "ii",
    "iii",
    "iv",
    "lens",
    "macro",
    "mf",
    "mm",
    "pro",
    "rf",
    "super",
    "umc",
    "wide",
    "zoom",
];

/// Whether a lens's name without its maker still tells whose it is:
/// it starts with the mount of a camera maker's own line (Canon's EF and
/// RF, Sony's FE and E), or has a word not [`ANYONES`]. A single letter
/// elsewhere is no such word.
fn telling(words: &[String]) -> bool {
    let first = words.first().map(String::as_str);
    matches!(first, Some("ef" | "rf" | "fe" | "e"))
        || words.iter().any(|w| {
            let letters = w.chars().filter(|c| c.is_alphabetic()).count();
            letters > 1 && !ANYONES.contains(&w.as_str())
        })
}

/// A lens of the decoder's table.
#[derive(Debug, Clone, PartialEq)]
struct Known {
    key: String,
    shown: String,
}

/// The decoder's lenses, each by every way a file may spell it: its
/// model alone where that is [`telling`] and one maker's, with its
/// maker before it, by its full name, and by the EXIF name the table
/// knows it by.
fn lenses() -> &'static Unique<Known> {
    static LENSES: OnceLock<Unique<Known>> = OnceLock::new();
    LENSES.get_or_init(|| {
        struct Spelled {
            key: String,
            model: String,
            named: String,
            bare: Vec<String>,
            with_make: String,
            others: Vec<String>,
        }
        let mut all: Vec<Spelled> = Vec::new();
        let mut makers: Unique<String> = Unique::new();
        for l in rawler_backend::lens_names() {
            let make = words(&l.make);
            let mut bare = words(&l.model);
            let says_make = bare.starts_with(&make);
            if says_make {
                bare.drain(..make.len());
            }
            let key = format!("{}|{}", make.join(" "), bare.join(" "));
            makers.put(bare.join(" "), key.clone());
            all.push(Spelled {
                with_make: format!("{} {}", make.join(" "), bare.join(" ")),
                others: [&l.name, &l.exif]
                    .into_iter()
                    .map(|n| words(n).join(" "))
                    .collect(),
                model: tidy(&l.model),
                named: if says_make {
                    tidy(&l.model)
                } else {
                    tidy(&format!("{} {}", l.make, l.model))
                },
                key,
                bare,
            });
        }
        // A lens the table lists for two mounts is spelled two ways in
        // it ("f/2.8" on one, "F2.8" on the other): the first in the
        // alphabet stands for both.
        all.sort_by(|a, b| (&a.key, &a.model).cmp(&(&b.key, &b.model)));
        let mut out = Unique::new();
        let mut known: Option<Known> = None;
        for l in all {
            let bare = l.bare.join(" ");
            let alone = telling(&l.bare) && makers.get(&bare).is_some();
            let is = match known.take() {
                Some(k) if k.key == l.key => k,
                _ => Known {
                    key: l.key.clone(),
                    shown: if alone { l.model } else { l.named },
                },
            };
            if alone {
                out.put(bare, is.clone());
            }
            out.put(l.with_make, is.clone());
            for other in l.others {
                // The table's full name can be its model again.
                if other != l.bare.join(" ") {
                    out.put(other, is.clone());
                }
            }
            known = Some(is);
        }
        out
    })
}

/// The lens `name` as we show it: as the decoder names it, or as given
/// for a lens it does not know.
pub fn lens(name: &str) -> String {
    match lenses().get(&words(name).join(" ")) {
        Some(known) => known.shown.clone(),
        None => tidy(name),
    }
}

/// What a lens's name is compared by: one for every spelling of a lens
/// the decoder knows, and the name's words for any other. A name with
/// no letter or number (the "----" of a body that knows no lens) is
/// itself.
pub fn lens_key(name: &str) -> String {
    let words = words(name);
    if !words.iter().any(|w| w.chars().any(char::is_alphanumeric)) {
        return tidy(name);
    }
    let words = words.join(" ");
    match lenses().get(&words) {
        Some(known) => known.key.clone(),
        None => words,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Names a file's EXIF, an earlier decoder, or our own exports give
    /// one body, and the name we show it by. The makes and models are
    /// as the test raws' own tags and the decoder's table have them.
    #[test]
    fn a_bodys_spellings_are_one_name() {
        for (make, model, shown) in [
            ("SONY", "ILCE-7M4", "Sony ILCE-7M4"),
            ("Sony", "ILCE-7M4", "Sony ILCE-7M4"),
            ("Canon", "Canon EOS R6m2", "Canon EOS R6 Mark II"),
            ("Canon", "EOS R6 Mark II", "Canon EOS R6 Mark II"),
            ("Canon", "Canon EOS R5m2", "Canon EOS R5 Mark II"),
            // As an earlier decoder cleaned it, kept in DNGs of its making.
            ("Canon", "EOS R5 II", "Canon EOS R5 Mark II"),
            ("NIKON CORPORATION", "NIKON Z6_3", "Nikon Z 6 3"),
            ("Nikon", "Z 6 3", "Nikon Z 6 3"),
            ("Panasonic", "DC-S5M2", "Panasonic DC-S5M2"),
        ] {
            let name = camera_name(make, model);
            assert_eq!(camera(&name), shown, "{make} / {model}");
            assert_eq!(camera_key(&name), camera_key(shown), "{make} / {model}");
        }
    }

    #[test]
    fn two_bodies_are_two_names() {
        for (a, b) in [
            ("Canon EOS R6", "Canon EOS R6m2"),
            ("Canon EOS R5", "Canon EOS R5m2"),
            ("Canon EOS 5D Mark II", "Canon EOS 5D Mark III"),
            ("Canon EOS 5D", "Canon EOS 5D Mark II"),
            ("SONY ILCE-7M3", "SONY ILCE-7M4"),
            ("SONY ILCE-7RM5", "SONY ILCE-7M5"),
            ("SONY ILCE-7RM4", "SONY ILCE-7RM4A"),
            ("SONY DSC-RX100M7", "SONY DSC-RX100M7A"),
            ("NIKON D800", "NIKON D800E"),
            ("NIKON Z 6", "NIKON Z 6_2"),
            ("NIKON Z 6_2", "NIKON Z6_3"),
            ("NIKON Z f", "NIKON Z fc"),
            ("FUJIFILM GFX100S", "FUJIFILM GFX100S II"),
            ("FUJIFILM X-H2", "FUJIFILM X-H2S"),
            ("Panasonic DC-S5M2", "Panasonic DC-S5M2X"),
            ("Canon EOS-1D X", "Canon EOS-1D X Mark II"),
            ("Canon EOS-1D Mark II", "Canon EOS-1D Mark II N"),
            // One body sold under a name a region: each file is named as
            // its body names itself.
            ("Canon EOS 800D", "Canon EOS REBEL T7i"),
            ("Canon EOS REBEL T7i", "Canon EOS Kiss X9i"),
            ("Phase One P25", "Phase One P25+"),
            ("Acme One", "Acme One II"),
        ] {
            assert_ne!(camera_key(a), camera_key(b));
            assert_ne!(camera(a), camera(b));
        }
    }

    /// A phone, or a body the table lacks, keeps its own name, and is
    /// one however its case and spaces are.
    #[test]
    fn a_body_the_decoder_does_not_know_keeps_its_name() {
        assert_eq!(camera("Apple iPhone 17"), "Apple iPhone 17");
        assert_eq!(camera(" Acme  One "), "Acme One");
        assert_eq!(camera_key("ACME One"), camera_key("Acme  one"));
        assert_eq!(camera(""), "");
        assert_eq!(camera_key("  "), "");
    }

    /// Every body of the decoder's own is one name, itself: no two of
    /// its bodies share a key, and a name shown is shown as it is.
    #[test]
    fn the_decoders_bodies_are_each_their_own() {
        let mut shared = Vec::new();
        for body in rawler_backend::bodies() {
            for (exif, clean) in body.models.iter().filter(|(_, c)| !c.is_empty()) {
                let shown = camera_name(&body.clean_make, clean);
                for name in [&shown, &camera_name(&body.make, exif)] {
                    if camera(name) != shown {
                        shared.push((name.clone(), shown.clone()));
                    }
                }
            }
        }
        assert!(shared.is_empty(), "{shared:?}");
    }

    /// Spellings of one lens: a camera's EXIF, the decoder's table, and
    /// what other software writes. Each lens is one the table or a test
    /// raw's tag names.
    #[test]
    fn a_lenss_spellings_are_one_name() {
        for (shown, spellings) in [
            (
                "RF 50mm F1.2L USM",
                &[
                    "RF50mm F1.2 L USM",
                    "Canon RF 50mm F1.2L USM",
                    "rf50mm f/1.2L usm",
                ][..],
            ),
            (
                "RF 100-500mm F4.5-7.1L IS USM",
                &["RF100-500mm F4.5-7.1 L IS USM"],
            ),
            (
                "RF 100-500mm F4.5-7.1L IS USM + RF1.4x",
                &["RF100-500mm F4.5-7.1 L IS USM + EXTENDER RF1.4x"],
            ),
            (
                "EF 16-35mm f/2.8L III USM",
                &["EF16-35mm f/2.8L III USM", "Canon EF 16-35mm F2.8L III USM"],
            ),
            (
                "Nikkor Z 24-120mm f/4 S",
                &["NIKKOR Z 24-120mm f/4 S", "Nikon Nikkor Z 24-120mm F4.0 S"],
            ),
            (
                "FE 24-70mm F2.8 GM II",
                &["Sony FE 24-70mm F2.8 GM II", "FE 24-70mm f/2.8 GM II"],
            ),
            (
                "E 16-55mm F2.8 G",
                &["Sony E 16-55mm F2.8 G", "E 16-55mm f/2.8 G"],
            ),
            (
                "24-70mm F2.8 DG DN | A",
                &[
                    "24-70mm F2.8 DG DN | Art 019",
                    "Sigma 24-70mm f/2.8 DG DN | A",
                ],
            ),
            (
                "50mm F1.4 DG HSM | A",
                &["SIGMA 50mm F1.4 DG HSM A014", "50mm f/1.4 DG HSM | A"],
            ),
            (
                "35-150mm F/2-2.8 Di III VXD",
                &[
                    "35-150mm F2-F2.8 Di III VXD",
                    "Tamron 35-150mm F2-2.8 Di III VXD",
                ],
            ),
        ] {
            assert_eq!(lens(shown), shown);
            for s in spellings {
                assert_eq!(lens(s), shown, "{s}");
                assert_eq!(lens_key(s), lens_key(shown), "{s}");
            }
        }
    }

    /// A lens the table lacks is shown as its file names it, and its
    /// spellings are one by their words.
    #[test]
    fn a_lens_the_decoder_does_not_know_keeps_its_name() {
        for (a, b) in [
            ("XF56mmF1.2 R APD", "XF 56mm F1.2 R APD"),
            ("GF110mmF2 R LM WR", "gf110mm f/2.0 R LM WR"),
            ("OM 12-45mm F4.0", "OM 12-45mm f/4"),
            ("Acme 35-70mm 1:3.5-4.5", "Acme 35-70mm f/3.5-4.5"),
        ] {
            assert_eq!(lens(a), a);
            assert_eq!(lens(b), b);
            assert_eq!(lens_key(a), lens_key(b));
        }
        let leica = "Summilux-M 1:1.4/35 ASPH.";
        assert_eq!(lens(leica), leica);
        assert_eq!((lens(""), lens_key("")), (String::new(), String::new()));
        assert_eq!(
            (lens("----"), lens_key("----")),
            ("----".into(), "----".into())
        );
    }

    #[test]
    fn two_lenses_are_two_names() {
        for (a, b) in [
            ("RF24-70mm F2.8 L IS USM", "RF24-105mm F4 L IS USM"),
            ("EF 24-70mm f/2.8L II USM", "EF 24-70mm f/4L IS USM"),
            ("EF 24-70mm f/2.8L USM", "EF 24-70mm f/2.8L II USM"),
            ("EF 70-200mm f/4L USM", "EF 70-200mm f/4L IS USM"),
            ("EF 70-200mm f/4L USM", "EF 70-200mm f/4L USM + 1.4x"),
            // The mount's word tells them apart, on an adapter or off.
            ("RF35mm F1.8 MACRO IS STM", "EF35mm F1.8 MACRO IS STM"),
            ("EF-S 24mm f/2.8 STM", "EF 24mm f/2.8 STM"),
            ("RF70-200mm F2.8 L IS USM", "RF70-200mm F2.8 L IS USM Z"),
            ("FE 24-70mm F2.8 GM", "FE 24-70mm F2.8 GM II"),
            // A Tamron starts with Sony's "E" on its bodies, and says its code.
            ("E 20mm F2.8", "E 20mm F2.8 F050"),
            ("E 28-75mm F2.8 A036", "E 28-75mm F2.8 A063"),
            ("XF56mmF1.2 R", "XF56mmF1.2 R WR"),
            ("XF56mmF1.2 R", "XF56mmF1.2 R APD"),
            (
                "RF100-500mm F4.5-7.1 L IS USM + EXTENDER RF1.4x",
                "RF100-500mm F4.5-7.1 L IS USM + EXTENDER RF2x",
            ),
            ("35mm F1.4 DG HSM | A", "35mm F1.4 DG DN | A"),
            ("35mm F1.4 DG DN | Art 021", "35mm F1.4 DG II | Art 025"),
            (
                "150-600mm F5-6.3 DG OS HSM | C",
                "150-600mm F5-6.3 DG OS HSM | S",
            ),
            (
                "24-70mm F2.8 DG DN | Art 019",
                "24-70mm F2.8 DG DN II | Art 024",
            ),
            (
                "smc PENTAX-DA* 50-135mm F2.8",
                "smc PENTAX-DA 50-135mm F2.8",
            ),
            // Another maker's code is a model of its own.
            ("SP 70-200mm f/2.8 (A009)", "SP 70-200mm f/2.8 (A025)"),
            // Two makers' of one plain name, and the name with no maker,
            // which may be either's.
            ("Samyang AF 14mm f/2.8 EF", "Rokinon AF 14mm f/2.8 EF"),
            ("Samyang AF 14mm f/2.8 EF", "AF 14mm f/2.8 EF"),
            ("Samyang AF 35mm F1.8", "AF 35mm F1.8"),
        ] {
            assert_ne!(lens_key(a), lens_key(b), "{a} / {b}");
            assert_ne!(lens(a), lens(b), "{a} / {b}");
        }
    }

    /// Over the decoder's whole table: a name shown is shown as it is,
    /// and two of one maker's names share a key only where they are the
    /// same letters and digits (a trailing zero, an aperture's "f", and
    /// the maker aside) or are listed here, each read by hand.
    #[test]
    fn the_decoders_lenses_merge_by_spelling_alone() {
        let bare = |name: &str| -> String {
            name.to_lowercase()
                .replace(".0", "")
                .replace("f/", "")
                .chars()
                .filter(|c| c.is_alphanumeric() || "+*".contains(*c))
                .collect::<String>()
        };
        let apertures = |name: &str| bare(&name.replace("-F2.8", "-2.8").replace(" F", " "));
        let mut by_key: HashMap<String, (String, String)> = HashMap::new();
        let mut respelled: Vec<(String, String)> = Vec::new();
        for l in rawler_backend::lens_names() {
            for name in [&l.model, &l.name] {
                let shown = lens(name);
                assert_eq!(lens(&shown), shown, "{name}");
                assert_eq!(lens_key(&shown), lens_key(name), "{name}");
            }
            let key = lens_key(&l.name);
            let (make, model) = by_key
                .entry(key)
                .or_insert_with(|| (l.make.clone(), l.model.clone()));
            assert_eq!(*make, l.make, "{} / {model}", l.model);
            // Some models start with their maker.
            let plain = |m: &str| {
                let m = apertures(m);
                m.strip_prefix(&bare(&l.make)).unwrap_or(&m).to_string()
            };
            if plain(model) != plain(&l.model) {
                respelled.push((model.clone(), l.model.clone()));
            }
        }
        respelled.sort();
        respelled.dedup();
        // Sigma's line said in full or by its year, and a code in
        // brackets that reads as an aperture.
        let expected = [
            ("12-24mm f/4 DG HSM A016", "12-24mm F4 DG HSM | A"),
            (
                "120-300mm f/2.8 DG OS HSM S013",
                "120-300mm F2.8 DG OS HSM Sports",
            ),
            ("135mm f/1.8 DG HSM A017", "135mm F1.8 DG HSM | A"),
            ("16mm F1.4 DC DN | C", "16mm F1.4 DC DN | C (017)"),
            ("85mm F1.4 DG HSM | A", "85mm f/1.4 DG HSM A016"),
            (
                "SP 90mm F/2.8 Di VC USD Macro 1:1 F004",
                "SP 90mm f/2.8 Di VC USD Macro 1:1 (F004)",
            ),
        ];
        assert_eq!(respelled, expected.map(|(a, b)| (a.into(), b.into())));
    }
}
