//! Which of two writers made a dataset: the camera, by the standard, or
//! Windows, which can hand on a device info or an object info of its
//! own making.
//!
//! One report has it that Windows' camera driver writes the functional
//! mode in one byte, not two, counts the vendor text in another way,
//! and rebuilds the object info too. It does not say how the text is
//! counted. So we do not trust one guess: we try the ways a text can be
//! counted, and take one only where all of the dataset agrees with it
//! to its last byte. The standard's layout is tried first, and what
//! fits none is read by the standard's, as it always was.

use std::iter;
use std::ops::Range;

use crate::codes::op;
use crate::wire::Reader;
use crate::{Error, Result};

/// The width of a text's count, and what it counts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Count {
    pub bytes: u8,
    pub of: Of,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Of {
    /// UTF-16 units, the ending zero among them.
    Units,
    /// The same, with the ending zero there and not counted.
    UnitsBeforeZero,
    Bytes,
}

impl Count {
    pub const STANDARD: Count = Count {
        bytes: 1,
        of: Of::Units,
    };

    fn all() -> impl Iterator<Item = Count> {
        [1, 2, 4].into_iter().flat_map(|bytes| {
            [Of::Units, Of::UnitsBeforeZero, Of::Bytes].map(|of| Count { bytes, of })
        })
    }

    pub(crate) fn read(self, r: &mut Reader<'_>) -> Result<String> {
        let bytes = self.length(r)?;
        r.utf16(bytes)
    }

    /// The same, where the text ends at its count and not before: with
    /// one zero, the last.
    fn read_whole(self, r: &mut Reader<'_>) -> Result<String> {
        let length = self.length(r)?;
        let units = r.clone().bytes(length)?.as_chunks::<2>().0;
        let zero = units.iter().position(|unit| *unit == [0, 0]);
        if zero.map(|at| at + 1).unwrap_or(0) != units.len() {
            return Err(r.malformed());
        }
        r.utf16(length)
    }

    /// The count, in bytes.
    fn length(self, r: &mut Reader<'_>) -> Result<usize> {
        let count = match self.bytes {
            1 => usize::from(r.u8()?),
            2 => usize::from(r.u16()?),
            _ => r.u32()? as usize,
        };
        let bytes = match self.of {
            Of::Bytes if !count.is_multiple_of(2) => None,
            Of::Bytes => Some(count),
            Of::Units => count.checked_mul(2),
            Of::UnitsBeforeZero if count == 0 => Some(0),
            Of::UnitsBeforeZero => count.checked_add(1).and_then(|n| n.checked_mul(2)),
        };
        bytes.ok_or(r.malformed())
    }
}

/// How a device info is written.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Layout {
    /// The functional mode's bytes.
    pub mode: u8,
    /// The vendor extension's text.
    pub vendor: Count,
    /// The texts at the end.
    pub texts: Count,
}

impl Layout {
    pub const STANDARD: Layout = Layout {
        mode: 2,
        vendor: Count::STANDARD,
        texts: Count::STANDARD,
    };

    fn all() -> impl Iterator<Item = Layout> {
        [1, 2].into_iter().flat_map(|mode| {
            Count::all().flat_map(move |vendor| {
                [Count::STANDARD, vendor].map(|texts| Layout {
                    mode,
                    vendor,
                    texts,
                })
            })
        })
    }

    /// The layout this device info is in, or none where we cannot tell.
    pub fn of(data: &[u8]) -> Option<Layout> {
        // To the last byte first, the standard's before the others. With
        // no vendor text, one of two bytes of count and one of mode
        // begins as the standard's does, and only the texts at the end,
        // the serial number among them, tell the two apart.
        let whole = |layout: &Layout| layout.fits(data).is_ok();
        let mut every = iter::once(Layout::STANDARD).chain(Layout::all());
        every.find(whole).or_else(|| {
            // A camera may leave texts out, or end them in its own way.
            let standard = Layout::STANDARD.head_and_operations(data);
            standard
                .is_ok_and(|(vendor, codes)| {
                    is_vendor(&vendor) && !codes.is_empty() && codes.iter().all(is_operation)
                })
                .then_some(Layout::STANDARD)
        })
    }

    fn head_and_operations(self, data: &[u8]) -> Result<(String, Vec<u16>)> {
        let mut r = Reader::new(data, "device info");
        Ok((self.head(&mut r, Count::read)?, r.u16s()?))
    }

    /// Past the numbers and the text before the first list.
    fn head(
        self,
        r: &mut Reader<'_>,
        read: fn(Count, &mut Reader<'_>) -> Result<String>,
    ) -> Result<String> {
        r.bytes(8)?;
        let text = read(self.vendor, r)?;
        r.bytes(self.mode.into())?;
        Ok(text)
    }

    /// Whether every byte agrees with it.
    fn fits(self, data: &[u8]) -> Result<()> {
        let mut r = Reader::new(data, "device info");
        let wrong = || Error::Malformed("device info");
        let mut plain = is_vendor(&self.head(&mut r, Count::read_whole)?);
        let operations = r.u16s()?;
        // The one that every camera has, and that was just answered.
        plain &= operations.contains(&op::GET_DEVICE_INFO) && operations.iter().all(is_operation);
        for _ in 0..4 {
            r.u16s()?;
        }
        for _ in 0..4 {
            if r.left() == 0 {
                break;
            }
            plain &= is_plain(&self.texts.read_whole(&mut r)?);
        }
        plain &= r.bytes(r.left())?.iter().all(|&b| b == 0);
        plain.then_some(()).ok_or_else(wrong)
    }
}

/// Where in a device info nothing is the owner's: all before the serial
/// number, which is the last text. Of one in no layout we know, only the
/// first numbers, and the list of operations where it can be found, so
/// that its layout can be worked out from a tester's record.
pub(crate) fn before_serial(data: &[u8]) -> Vec<Range<usize>> {
    let Some(layout) = Layout::of(data) else {
        let head = 0..data.len().min(12);
        return [head].into_iter().chain(operations_in(data)).collect();
    };
    let mut r = Reader::new(data, "device info");
    let mut end = 0;
    let mut read = || -> Result<()> {
        layout.head(&mut r, Count::read)?;
        for _ in 0..5 {
            r.u16s()?;
        }
        end = data.len() - r.left();
        for _ in 0..3 {
            layout.texts.read(&mut r)?;
            end = data.len() - r.left();
        }
        Ok(())
    };
    // Cut short, it is shown as far as it was understood.
    let _ = read();
    iter::once(0..end).collect()
}

/// The list of operations, by its look: its count, 0x1001, and what
/// follows that is an operation's number.
fn operations_in(data: &[u8]) -> Option<Range<usize>> {
    let first = op::GET_DEVICE_INFO.to_le_bytes();
    // Four bytes of count, after the twelve that are shown anyway.
    let at = (16..data.len()).find(|&at| data[at..].starts_with(&first))?;
    let run = data[at..]
        .as_chunks()
        .0
        .iter()
        .take_while(|&&code| is_operation(&u16::from_le_bytes(code)))
        .count();
    Some(at - 4..at + 2 * run)
}

/// How an object info's texts are counted, or none where we cannot
/// tell. The numbers before them are the standard's in either case: of
/// another way to write those we have no report.
pub(crate) fn of_object_info(data: &[u8]) -> Option<Count> {
    type Read = fn(Count, &mut Reader<'_>) -> Result<String>;
    let texts = |count: Count, read: Read| -> Result<(Vec<String>, usize)> {
        let mut r = Reader::new(data, "object info");
        r.bytes(OBJECT_NUMBERS)?;
        let mut texts = Vec::new();
        while texts.len() < 4 && r.left() != 0 {
            texts.push(read(count, &mut r)?);
        }
        Ok((texts, r.left()))
    };
    let good = |texts: &[String]| {
        texts.iter().all(|t| is_plain(t)) && texts.get(1).is_none_or(|date| is_date(date))
    };
    // To the last byte first, the standard's before the others. A camera
    // may add bytes of its own after the standard's.
    let whole = |&count: &Count| {
        texts(count, Count::read_whole)
            .is_ok_and(|(texts, left)| left == 0 && !texts.is_empty() && good(&texts))
    };
    Count::all().find(whole).or_else(|| {
        let standard = texts(Count::STANDARD, Count::read).is_ok_and(|(texts, _)| good(&texts));
        standard.then_some(Count::STANDARD)
    })
}

/// The numbers an object info begins with.
pub(crate) const OBJECT_NUMBERS: usize = 52;

/// The standard's operations, and the makers' and MTP's.
fn is_operation(code: &u16) -> bool {
    matches!(code >> 12, 1 | 9)
}

/// The vendor extension's text is names and versions, in ASCII. A count
/// of two bytes and a mode of one are as long as the standard's one and
/// two, and only the text, a byte out of step, tells them apart.
fn is_vendor(text: &str) -> bool {
    text.is_ascii() && is_plain(text)
}

fn is_plain(text: &str) -> bool {
    !text
        .chars()
        .any(|c| c.is_control() || c == char::REPLACEMENT_CHARACTER)
}

/// `YYYYMMDDThhmmss` and more, or nothing.
fn is_date(text: &str) -> bool {
    text.is_empty() || text.len() >= 8 && text.bytes().take(8).all(|b| b.is_ascii_digit())
}

#[cfg(test)]
pub(crate) mod fixtures {
    use super::*;
    use crate::wire::build;

    pub fn text(count: Count, s: &str) -> Vec<u8> {
        let units: Vec<u16> = match s {
            "" => vec![],
            s => s.encode_utf16().chain([0]).collect(),
        };
        let n = match count.of {
            Of::Units => units.len(),
            Of::UnitsBeforeZero => units.len().saturating_sub(1),
            Of::Bytes => units.len() * 2,
        };
        let mut out = (n as u32).to_le_bytes()[..count.bytes.into()].to_vec();
        out.extend(units.iter().flat_map(|u| u.to_le_bytes()));
        out
    }

    /// A device info as Windows might write it.
    pub fn device_info(layout: Layout, desc: &str, ops: &[u16], texts: [&str; 4]) -> Vec<u8> {
        let mut out = vec![100, 0, 6, 0, 0, 0, 100, 0];
        out.extend(text(layout.vendor, desc));
        out.extend(vec![0; layout.mode.into()]);
        for list in [ops, &[0x4002, 0xC101], &[0x5001], &[], &[0x3801]] {
            out.extend(build::u16s(list));
        }
        for s in texts {
            out.extend(text(layout.texts, s));
        }
        out
    }

    /// Every layout but the standard's.
    pub fn others() -> impl Iterator<Item = Layout> {
        Layout::all().filter(|&layout| layout != Layout::STANDARD)
    }

    /// Every way to count but the standard's.
    pub fn other_counts() -> impl Iterator<Item = Count> {
        Count::all().filter(|&count| count != Count::STANDARD)
    }
}

#[cfg(test)]
mod tests {
    use super::fixtures::*;
    use super::*;

    const OPS: [u16; 4] = [0x1001, 0x1004, 0x9115, 0x9801];
    const DESC: &str = "microsoft.com: 1.0; example.com: 2.0;";
    const TEXTS: [&str; 4] = ["Maker", "A Model", "1.0", "SECRET9"];

    #[test]
    fn a_layout_is_known_by_the_whole_of_a_dataset() {
        for layout in others().chain([Layout::STANDARD]) {
            for desc in [DESC, "x"] {
                let data = fixtures::device_info(layout, desc, &OPS, TEXTS);
                assert_eq!(Layout::of(&data), Some(layout), "{desc}");
            }
        }
    }

    #[test]
    fn with_no_vendor_text_the_texts_at_the_end_tell() {
        for layout in others().chain([Layout::STANDARD]) {
            let data = fixtures::device_info(layout, "", &OPS, TEXTS);
            let serial = data.len() - text(layout.texts, TEXTS[3]).len();
            assert_eq!(Layout::of(&data).unwrap().texts, layout.texts, "{layout:?}");
            let shown: Vec<_> = iter::once(0..serial).collect();
            assert_eq!(before_serial(&data), shown, "{layout:?}");
        }
    }

    #[test]
    fn the_serial_number_is_after_what_may_be_shown_in_every_layout() {
        for layout in others().chain([Layout::STANDARD]) {
            let data = fixtures::device_info(layout, DESC, &OPS, TEXTS);
            let serial = data.len() - text(layout.texts, TEXTS[3]).len();
            let shown: Vec<_> = iter::once(0..serial).collect();
            assert_eq!(before_serial(&data), shown, "{layout:?}");
            // Nor is any of it shown of one that is cut.
            for end in 0..data.len() {
                for shown in before_serial(&data[..end]) {
                    assert!(shown.end <= serial, "{layout:?} at {end}");
                }
            }
        }
    }

    #[test]
    fn of_an_unknown_layout_only_the_operations_are_shown() {
        // Five bytes for the mode, which nobody has told of.
        let layout = Layout {
            mode: 5,
            ..Layout::STANDARD
        };
        let data = fixtures::device_info(layout, DESC, &OPS, TEXTS);
        assert_eq!(Layout::of(&data), None);
        let at = 8 + text(Count::STANDARD, DESC).len() + 5;
        assert_eq!(before_serial(&data), [0..12, at..at + 4 + 2 * OPS.len()]);
    }
}
