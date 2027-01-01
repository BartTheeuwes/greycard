//! The gains a Canon body keeps for its own white balance presets, from
//! the ColorData table (0x4001) of its maker note: a CR3's in the CTMD
//! record 8, a CR2's in the EXIF's maker note. rawler reads the shot's
//! own gains from the same table and drops the rest, so the rest is
//! read here.
//!
//! The table is 16-bit words, laid out anew every few bodies. Each
//! white in it is a row of five: red, the two greens, and blue on a
//! scale where green is 1024, then its color temperature. We do not
//! keep a list of offsets: the presets are the four rows in a run whose
//! temperatures are Canon's, 5200 K (Daylight), 7000 K (Shade), 6000 K
//! (Cloudy), and 3200 K (Tungsten), with Fluorescent the row after. A
//! table without that run gives nothing, so a layout we have not seen
//! is refused, never misread. Only Flash needs the layout: it is the
//! row after Fluorescent or the one past the Kelvin row, by the
//! version, and is given for the versions we know that of.
//!
//! The row's shape, the presets' order, and their names follow
//! ExifTool's ColorData tables
//! (`lib/Image/ExifTool/Canon.pm`, copyright Phil Harvey, under the
//! same terms as Perl), and the versions that share a layout and where
//! the table is kept follow rawler (`decoders/cr2/colordata.rs` and
//! `decoders/cr3.rs`, LGPL-2.1, copyright Pedro Côrte-Real and Daniel
//! Vogelbacher). The rows were checked on the bytes of real files; the
//! reading code is ours. The directories are read with the style
//! module's IFD reader, which holds every count and offset to the data
//! before it reads.

use std::io::Cursor;

use ::rawler::bits::Endian;
use ::rawler::formats::bmff::FileBox;

use super::style::{
    Field, TAG_DNG_VERSION, TAG_MAKE, Tiff, find, maker_note, tiff_ifd0, u16_of, u32_of,
};
use crate::raw::CameraWhites;

const COLOR_DATA: u16 = 0x4001;
/// The CTMD record the ColorData is in, and the block of it that is the
/// maker note's TIFF.
const CTMD_COLOR_RECORD: u16 = 8;
const CTMD_MAKER_NOTE: u16 = 0x927c;

/// The words of one white: four gains and a temperature.
const ROW: usize = 5;
/// The run that names the table's presets: Daylight, Shade, Cloudy, and
/// Tungsten, in Canon's order.
const RUN: [u16; 4] = [5200, 7000, 6000, 3200];

/// The presets' gains a CR3 or a CR2 carries, empty for any other file
/// and for one whose table is missing or not known.
pub(super) fn canon_whites(file: &[u8]) -> CameraWhites {
    let found = if file.get(4..12) == Some(b"ftypcrx ") {
        cr3_ctmd(file).map(canon_whites_of_ctmd)
    } else {
        canon_whites_of_cr2(file)
    };
    found.unwrap_or_default()
}

/// The CTMD sample of a CR3's first image, where its table says.
fn cr3_ctmd(file: &[u8]) -> Option<&[u8]> {
    let filebox = FileBox::parse(&mut Cursor::new(file)).ok()?;
    let table = filebox
        .moov
        .traks
        .iter()
        .find(|trak| trak.mdia.minf.stbl.stsd.ctmd.is_some())?;
    let (at, n) = table.mdia.minf.stbl.get_sample_offset(1)?;
    file.get(at..at.checked_add(n)?)
}

/// The presets' gains in a CTMD sample: records of a length, a type,
/// and six more bytes, the ones with a maker note split into blocks of
/// a length, a tag, and two more. Public for the fuzz target, which
/// gives it any bytes.
pub fn canon_whites_of_ctmd(ctmd: &[u8]) -> CameraWhites {
    let read = || {
        let record = part(ctmd, 12, CTMD_COLOR_RECORD)?;
        let note = part(record, 8, CTMD_MAKER_NOTE)?;
        let mut tiff = Tiff::new(Cursor::new(note)).ok()?;
        let (ifd, _) = tiff_ifd0(&mut tiff).ok()?;
        table_of(&mut tiff, &ifd)
    };
    read().unwrap_or_default()
}

/// The contents of the first part of `bytes` tagged `tag`: each begins
/// with its length, the `head` bytes counted, and its tag. A length
/// under the head or past the end stops the walk, as rawler's does.
fn part(mut bytes: &[u8], head: usize, tag: u16) -> Option<&[u8]> {
    loop {
        let start = bytes.get(..head)?;
        let len = usize::try_from(u32_of(Endian::Little, start)).ok()?;
        let contents = bytes.get(head..len)?;
        if u16_of(Endian::Little, &start[4..]) == tag {
            return Some(contents);
        }
        bytes = &bytes[len..];
    }
}

/// The presets' gains in a CR2's maker note, a bare IFD whose offsets
/// count from the file's start. `None` for any other TIFF, a DNG among
/// them. Public for the fuzz target.
pub fn canon_whites_of_cr2(file: &[u8]) -> Option<CameraWhites> {
    let mut tiff = Tiff::new(Cursor::new(file)).ok()?;
    let (ifd0, endian) = tiff_ifd0(&mut tiff).ok()?;
    let make = tiff.ascii(&find(&ifd0, TAG_MAKE)?)?;
    if make != "Canon" || find(&ifd0, TAG_DNG_VERSION).is_some() {
        return None;
    }
    let note = maker_note(&mut tiff, &ifd0, endian).ok()??;
    let ifd = tiff.ifd(note.at, 0, endian).ok()?;
    table_of(&mut tiff, &ifd)
}

/// The presets in the ColorData of a maker note's IFD.
fn table_of(tiff: &mut Tiff<Cursor<&[u8]>>, ifd: &[Field]) -> Option<CameraWhites> {
    // SHORT, or UNDEFINED on a few bodies.
    let table = find(ifd, COLOR_DATA).filter(|f| matches!(f.typ, 3 | 7))?;
    let words: Vec<u16> = tiff
        .bytes(&table)?
        .as_chunks::<2>()
        .0
        .iter()
        .map(|w| u16_of(table.endian, w))
        .collect();
    whites_in(&words)
}

/// The presets in a ColorData table's words.
fn whites_in(words: &[u16]) -> Option<CameraWhites> {
    let row = |at: usize| -> Option<(Gains, u16)> {
        let r = words.get(at..at.checked_add(ROW)?)?;
        Some((gains(&r[..4])?, r[4]))
    };
    let first = (0..words.len()).find(|&at| {
        (0..RUN.len()).all(|i| row(at + i * ROW).is_some_and(|(_, kelvin)| kelvin == RUN[i]))
    })?;
    // Past the run: `i` rows after Tungsten, if its temperature is one
    // such a light has.
    let after = |i: usize, kelvin: std::ops::RangeInclusive<u16>| {
        row(first + (RUN.len() + i) * ROW)
            .filter(|(_, k)| kelvin.contains(k))
            .map(|(gains, _)| gains)
    };
    let run = |i: usize| row(first + i * ROW).map(|(gains, _)| gains);
    Some(CameraWhites {
        daylight: run(0),
        shade: run(1),
        cloudy: run(2),
        tungsten: run(3),
        fluorescent: after(0, 3000..=5000),
        flash: flash_row(words[0]).and_then(|i| after(i, 5300..=8000)),
    })
}

/// How many rows after Tungsten Flash is, by the table's version. The
/// Kelvin row beside it holds whatever temperature the owner last set,
/// so the two cannot be told apart by their numbers. Seen on 33 (EOS R5
/// and R6), 48 (R6 Mark II and R7), and 64 (R5 Mark II); the others are
/// those rawler gives the same layout.
fn flash_row(version: u16) -> Option<usize> {
    match version {
        32..=34 | 48 => Some(2),
        64..=67 => Some(1),
        _ => None,
    }
}

type Gains = [f64; 3];

/// A row's gains over its first green, as rawler makes the shot's own;
/// `None` for four words that are no white: a zero, greens apart, or a
/// gain past what any light asks of a sensor.
fn gains(rggb: &[u16]) -> Option<Gains> {
    let [r, g, g2, b] = <[u16; 4]>::try_from(rggb).ok()?.map(f64::from);
    if g <= 0.0 || (g - g2).abs() > g / 50.0 {
        return None;
    }
    let gains = [r / g, 1.0, b / g];
    gains
        .iter()
        .all(|v| (0.1..=10.0).contains(v))
        .then_some(gains)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A table of `len` words of `version`, its presets' run at `at`
    /// and then `rest`, each row a red, a blue, and a temperature.
    fn table(version: u16, len: usize, at: usize, rest: &[[u16; 3]]) -> Vec<u16> {
        let mut words = vec![0; len];
        words[0] = version;
        // Other whites before the presets, as the cameras keep them.
        for i in 0..(at - 1) / ROW {
            let start = at - (i + 1) * ROW;
            words[start..start + ROW].copy_from_slice(&[1800, 1024, 1024, 1700, 4600]);
        }
        let run = [
            [2048, 1536, 5200],
            [2304, 1280, 7000],
            [2176, 1408, 6000],
            [1280, 2560, 3200],
        ];
        for (i, [r, b, kelvin]) in run.iter().chain(rest).enumerate() {
            let start = at + i * ROW;
            words[start..start + ROW].copy_from_slice(&[*r, 1024, 1024, *b, *kelvin]);
        }
        words
    }

    const FLUORESCENT: [u16; 3] = [1664, 2432, 3700];
    const FLASH: [u16; 3] = [2240, 1344, 6200];
    /// The Kelvin row at a temperature Flash could have too.
    const KELVIN: [u16; 3] = [2112, 1472, 5600];

    fn g(r: u16, b: u16) -> Option<Gains> {
        Some([f64::from(r) / 1024.0, 1.0, f64::from(b) / 1024.0])
    }

    fn all(flash: Option<Gains>) -> CameraWhites {
        CameraWhites {
            daylight: g(2048, 1536),
            cloudy: g(2176, 1408),
            shade: g(2304, 1280),
            tungsten: g(1280, 2560),
            fluorescent: g(1664, 2432),
            flash,
        }
    }

    fn bytes(words: &[u16]) -> Vec<u8> {
        words.iter().flat_map(|w| w.to_le_bytes()).collect()
    }

    /// An IFD at `at` of entries whose values follow it.
    fn ifd(at: usize, entries: &[(u16, u16, u32, Vec<u8>)]) -> Vec<u8> {
        let mut out = (entries.len() as u16).to_le_bytes().to_vec();
        let mut data: Vec<u8> = Vec::new();
        for (tag, typ, count, value) in entries {
            out.extend(tag.to_le_bytes());
            out.extend(typ.to_le_bytes());
            out.extend(count.to_le_bytes());
            if value.len() <= 4 {
                let mut inline = value.clone();
                inline.resize(4, 0);
                out.extend(inline);
            } else {
                let to = at + 2 + 12 * entries.len() + 4 + data.len();
                out.extend((to as u32).to_le_bytes());
                data.extend(value);
            }
        }
        out.extend([0; 4]);
        out.extend(data);
        out
    }

    fn tiff(entries: &[(u16, u16, u32, Vec<u8>)]) -> Vec<u8> {
        [b"II*\0\x08\0\0\0".to_vec(), ifd(8, entries)].concat()
    }

    /// A CTMD sample: a record of another kind, then record 8 with an
    /// EXIF block and the maker note that holds `words`.
    fn ctmd(words: &[u16]) -> Vec<u8> {
        let part = |head: usize, tag: u16, contents: &[u8]| {
            let mut out = ((head + contents.len()) as u32).to_le_bytes().to_vec();
            out.extend(tag.to_le_bytes());
            out.resize(head, 0);
            out.extend(contents);
            out
        };
        let note = tiff(&[(COLOR_DATA, 3, words.len() as u32, bytes(words))]);
        let blocks = [part(8, 0x8769, &[1; 20]), part(8, CTMD_MAKER_NOTE, &note)].concat();
        [part(12, 5, &[9; 8]), part(12, CTMD_COLOR_RECORD, &blocks)].concat()
    }

    /// A CR2's directories alone, `make` its maker, with the maker note
    /// that holds `words`, and a DNG's version tag when `dng`.
    fn cr2(words: &[u16], make: &str, dng: bool) -> Vec<u8> {
        let text = format!("{make}\0").into_bytes();
        let entries = |exif: u32| {
            let mut e = vec![
                (TAG_MAKE, 2, text.len() as u32, text.clone()),
                (0x8769, 4, 1, exif.to_le_bytes().to_vec()),
            ];
            if dng {
                e.push((TAG_DNG_VERSION, 1, 4, vec![1, 4, 0, 0]));
            }
            e
        };
        let exif_at = tiff(&entries(0)).len();
        // The EXIF IFD holds the note alone, right after it.
        let note_at = exif_at + 2 + 12 + 4;
        let note = ifd(
            note_at,
            &[(COLOR_DATA, 3, words.len() as u32, bytes(words))],
        );
        let exif = ifd(exif_at, &[(0x927c, 7, note.len() as u32, note)]);
        [tiff(&entries(exif_at as u32)), exif].concat()
    }

    /// The six are found by their temperatures wherever the table keeps
    /// them, and Flash on the side of the Kelvin row its version has it.
    #[test]
    fn the_presets_are_found_by_their_temperatures() {
        for (version, len, at, rest) in [
            (33, 3656, 0x96, [FLUORESCENT, KELVIN, FLASH]),
            (48, 3778, 0xcd, [FLUORESCENT, KELVIN, FLASH]),
            (64, 4528, 0x6e, [FLUORESCENT, FLASH, KELVIN]),
        ] {
            let words = table(version, len, at, &rest);
            assert_eq!(whites_in(&words), Some(all(g(2240, 1344))), "{version}");
        }
    }

    /// A version whose order we do not know gives the five its
    /// temperatures name, and no Flash.
    #[test]
    fn a_version_not_seen_gives_no_flash() {
        for version in [1, 13, 17, 90, 0xfffc] {
            let words = table(version, 1820, 0x88, &[FLUORESCENT, KELVIN, FLASH]);
            assert_eq!(whites_in(&words), Some(all(None)), "{version}");
        }
    }

    /// A row that is no such light is left out, and the others stand; a
    /// run with one row wrong is no run.
    #[test]
    fn a_row_that_is_no_light_is_not_a_preset() {
        let words = table(
            33,
            3656,
            0x96,
            &[[1664, 2432, 9000], KELVIN, [0, 1344, 6200]],
        );
        let expected = CameraWhites {
            fluorescent: None,
            ..all(None)
        };
        assert_eq!(whites_in(&words), Some(expected));
        let run = table(33, 3656, 0x96, &[FLUORESCENT, KELVIN, FLASH]);
        for (at, word) in [
            (0x96 + 4, 5300),  // Daylight's temperature.
            (0x96 + 5, 0),     // Shade's red.
            (0x96 + 12, 2048), // Cloudy's second green.
            (0x96 + 18, 0),    // Tungsten's blue.
            (0x96 + 18, 0xffff),
        ] {
            let mut words = run.clone();
            words[at] = word;
            assert_eq!(whites_in(&words), None, "{at:#x} at {word}");
        }
        // Cut inside the run.
        assert_eq!(whites_in(&run[..0x96 + 19]), None);
        assert_eq!(whites_in(&[]), None);
    }

    #[test]
    fn a_ctmd_record_and_a_cr2s_note_give_the_table() {
        let words = table(48, 3778, 0xcd, &[FLUORESCENT, KELVIN, FLASH]);
        let six = all(g(2240, 1344));
        assert_eq!(canon_whites_of_ctmd(&ctmd(&words)), six);
        assert_eq!(canon_whites(&cr2(&words, "Canon", false)), six);
        // Another maker's note, a DNG's, and no file at all.
        for file in [
            cr2(&words, "NIKON CORPORATION", false),
            cr2(&words, "Canon", true),
            b"\0\0\0\x18ftypcrx ".to_vec(),
            Vec::new(),
        ] {
            assert_eq!(canon_whites(&file), CameraWhites::default());
        }
    }

    /// Lengths, counts, and offsets that lie: a record or a block under
    /// its own head or past the end stops the walk, and a table past
    /// the end, over the reader's cap, or of another type is none.
    #[test]
    fn a_length_that_lies_gives_nothing() {
        let words = table(48, 3778, 0xcd, &[FLUORESCENT, KELVIN, FLASH]);
        let good = ctmd(&words);
        let none = CameraWhites::default();
        // Record 5 is 20 bytes; record 8 follows, its blocks of 28 and
        // the note's after it.
        for at in [0, 20, 32, 60] {
            for len in [0u32, 1, 7, 0x7fff_ffff, u32::MAX] {
                let mut b = good.clone();
                b[at..at + 4].copy_from_slice(&len.to_le_bytes());
                assert_eq!(canon_whites_of_ctmd(&b), none, "{len} at {at}");
            }
        }
        // The note's TIFF: a count of one entry, then the entry's type,
        // count, and offset.
        let note = 68;
        let patched = |at: usize, value: &[u8]| {
            let mut b = good.clone();
            b[note + at..note + at + value.len()].copy_from_slice(value);
            canon_whites_of_ctmd(&b)
        };
        assert_eq!(patched(8, &1u16.to_le_bytes()), canon_whites_of_ctmd(&good));
        assert_ne!(canon_whites_of_ctmd(&good), none);
        for ifd in [u32::MAX, u32::MAX - 1, 0x7fff_ffff] {
            assert_eq!(patched(4, &ifd.to_le_bytes()), none);
        }
        assert_eq!(patched(8, &u16::MAX.to_le_bytes()), none);
        assert_eq!(patched(12, &2u16.to_le_bytes()), none);
        for count in [0, 0x8001, 0x7fff_ffff, u32::MAX] {
            assert_eq!(patched(14, &count.to_le_bytes()), none, "{count}");
        }
        for offset in [u32::MAX, u32::MAX - 1, 0x7fff_ffff] {
            assert_eq!(patched(18, &offset.to_le_bytes()), none);
        }
        // Ten thousand empty records, walked once each and to the end.
        let empty = [12u32.to_le_bytes().to_vec(), vec![0; 8]].concat();
        assert_eq!(canon_whites_of_ctmd(&empty.repeat(10_000)), none);
    }

    /// Writes the fuzz target's seeds, a CTMD sample and a CR2's
    /// directories, into the folder `GREYCARD_MODES_SEEDS` names.
    #[test]
    #[ignore]
    fn write_white_seeds() {
        let Some(dir) = std::env::var_os("GREYCARD_MODES_SEEDS") else {
            return;
        };
        let dir = std::path::PathBuf::from(dir);
        let words = table(64, 0x96, 0x6e, &[FLUORESCENT, FLASH, KELVIN]);
        std::fs::write(dir.join("seed-whites-ctmd"), ctmd(&words)).unwrap();
        std::fs::write(dir.join("seed-whites-cr2"), cr2(&words, "Canon", false)).unwrap();
    }

    /// Cut anywhere, or with any bytes changed, the note is read or it
    /// is not: never a panic, and whatever is read is a gain.
    #[test]
    fn a_damaged_table_never_panics() {
        let sane = |w: CameraWhites| {
            for gains in w.each().into_iter().flatten() {
                assert!(gains.iter().all(|v| (0.1..=10.0).contains(v)), "{gains:?}");
            }
        };
        let words = table(64, 600, 0x6e, &[FLUORESCENT, FLASH, KELVIN]);
        let mut seed = 0x9e37_79b9_7f4a_7c15u64;
        let mut next = move || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed as usize
        };
        for whole in [ctmd(&words), cr2(&words, "Canon", false)] {
            let read = |b: &[u8]| {
                sane(canon_whites_of_ctmd(b));
                sane(canon_whites(b));
            };
            for n in 0..whole.len() {
                read(&whole[..n]);
            }
            // The directories are at the front: most changes go there.
            for i in 0..20_000 {
                let mut b = whole.clone();
                let reach = if i % 4 == 0 { b.len() } else { 120 };
                for _ in 0..1 + next() % 4 {
                    let at = next() % reach;
                    b[at] = [0, 1, 0x7f, 0xff, next() as u8][next() % 5];
                }
                read(&b);
            }
            let noise: Vec<u8> = (0..4096).map(|_| next() as u8).collect();
            read(&noise);
        }
    }
}
