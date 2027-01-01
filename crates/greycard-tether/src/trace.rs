//! A record of every exchange with a camera, to be passed on.
//!
//! A tester sends it to us, so what is the owner's is taken out: the
//! serial number, the names of the owner, the artist, and the copyright
//! holder, comments, network names, and file names. A mark and a length
//! stand in their place.
//!
//! We do not look for what is private; there would always be one more
//! place for it. We show what we know to be numbers and codes, and
//! anything else is only counted. That goes for numbers too: a serial
//! number or a place on the map can be one, so a property we do not know
//! shows its code and its type and not its value. A photo's own bytes are
//! never recorded, with this or without it.

use std::collections::HashSet;
use std::fmt::Write as _;
use std::io::{self, Write};
use std::iter;
use std::ops::Range;
use std::time::{Duration, Instant};

use crate::canon::{self, events as eos};
use crate::codes::{op, response_name};
use crate::maker::Maker;
use crate::props::Property;
use crate::sony::{self, Protocol};
use crate::transport::{Command, Data, Event, Response, Transport};
use crate::{Result, fuji, layout, nikon};

/// Whether what is the owner's is taken out.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Redact {
    Yes,
    No,
}

/// A record stops here, in bytes. A camera decides how much it says,
/// and not how much of the disk it fills.
const FULL: u64 = 64 << 20;
/// The most of one answer that is kept to be recorded: the session's own
/// limit for one.
const KEPT: usize = 16 << 20;

/// Text of the owner's, for anything printed: its length alone.
pub fn masked(text: &str) -> String {
    if text.is_empty() {
        "[none]".into()
    } else {
        format!("[removed, {} characters]", text.chars().count())
    }
}

/// A transport that writes down what passes through it.
pub struct Traced<T> {
    inner: T,
    maker: Option<Maker>,
    redact: Redact,
    out: Recorder,
    /// The lines of Sony's last answer with every property. It comes
    /// several times a second and is long, so only what is new in it is
    /// written.
    before: HashSet<String>,
}

impl<T: Transport> Traced<T> {
    pub fn new(
        inner: T,
        maker: Option<Maker>,
        redact: Redact,
        out: impl Write + 'static,
    ) -> Traced<T> {
        let mut out = Recorder::new(Box::new(out));
        out.line(match redact {
            Redact::Yes => "What is the owner's was taken out of this record.",
            Redact::No => "NOTHING WAS TAKEN OUT: names and the serial number are in here.",
        });
        Traced {
            inner,
            maker,
            redact,
            out,
            before: HashSet::new(),
        }
    }

    /// The data of a transaction, a line for each part of it.
    fn describe(&mut self, command: &Command, way: Way, data: &[u8]) -> Vec<String> {
        let shown = match self.redact {
            Redact::No => vec![Part::whole(data)],
            Redact::Yes => shown(self.maker, command, way, data),
        };
        let lines = shown.iter().map(|part| part.line(data));
        if self.maker != Some(Maker::Sony) || command.operation != sony::op::GET_ALL_PROPERTIES {
            return lines.collect();
        }
        let all: Vec<String> = lines.collect();
        let new: Vec<String> = all
            .iter()
            .filter(|line| !self.before.contains(*line))
            .cloned()
            .collect();
        let same = all.len() - new.len();
        self.before = all.into_iter().collect();
        let count = (same != 0).then(|| format!("{same} as before"));
        new.into_iter().chain(count).collect()
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Way {
    /// To the camera.
    Sent,
    Came,
}

/// A stretch of a dataset on one line, and what of it may be shown.
struct Part {
    at: Range<usize>,
    /// In order, and inside.
    show: Vec<Range<usize>>,
}

impl Part {
    fn whole(data: &[u8]) -> Part {
        Part::first(0..data.len(), data.len())
    }

    /// Only the first `n` bytes shown.
    fn first(at: Range<usize>, n: usize) -> Part {
        let end = at.start.saturating_add(n).min(at.end);
        Part {
            show: iter::once(at.start..end).collect(),
            at,
        }
    }

    /// All shown but `hidden`, which is in order.
    fn but(at: Range<usize>, hidden: &[Range<usize>]) -> Part {
        let mut show = Vec::new();
        let mut from = at.start;
        for h in hidden {
            show.push(from..h.start.max(from));
            from = from.max(h.end);
        }
        show.push(from..at.end.max(from));
        Part { at, show }
    }

    fn line(&self, data: &[u8]) -> String {
        let mut out = String::new();
        let mut at = self.at.start;
        for show in self.show.iter().filter(|s| !s.is_empty()) {
            removed(&mut out, show.start.saturating_sub(at));
            for byte in data.get(show.clone()).unwrap_or_default() {
                let _ = write!(out, "{byte:02x} ");
            }
            at = show.end;
        }
        removed(&mut out, self.at.end.saturating_sub(at));
        out.truncate(out.trim_end().len());
        out
    }
}

fn removed(out: &mut String, bytes: usize) {
    if bytes != 0 {
        let _ = write!(out, "[removed, {bytes} bytes] ");
    }
}

/// Whether an operation brings a photo or a part of one.
fn is_object(maker: Option<Maker>, operation: u16) -> bool {
    match operation {
        // The thumbnail too.
        op::GET_OBJECT | op::GET_PARTIAL_OBJECT | 0x100A => true,
        canon::op::GET_PARTIAL_OBJECT => maker == Some(Maker::Canon),
        nikon::op::GET_PARTIAL_OBJECT => maker == Some(Maker::Nikon),
        _ => false,
    }
}

/// What of a dataset may be shown. What is not known here is not.
fn shown(maker: Option<Maker>, command: &Command, way: Way, data: &[u8]) -> Vec<Part> {
    let all = 0..data.len();
    let first = |n| vec![Part::first(all.clone(), n)];
    let number = if matches!(data.len(), 1 | 2 | 4) {
        data.len()
    } else {
        0
    };
    match (maker, command.operation) {
        (_, op::GET_DEVICE_INFO) => vec![Part {
            show: layout::before_serial(data),
            at: all,
        }],
        (_, op::GET_STORAGE_IDS | op::GET_OBJECT_HANDLES) => first(data.len()),
        // The names and the dates are after the numbers. In a layout we
        // do not know they may come sooner, but not before the size.
        (_, op::GET_OBJECT_INFO) => first(match layout::of_object_info(data) {
            Some(_) => layout::OBJECT_NUMBERS,
            None => 12,
        }),
        (_, op::GET_DEVICE_PROP_DESC) => match Property::read_with_hidden(data) {
            Ok((p, hidden)) if is_known(maker, p.code.into()) => vec![Part::but(all, &hidden)],
            _ => first(5),
        },
        (Some(Maker::Fujifilm), op::GET_DEVICE_PROP_VALUE)
            if command.params.get(0) == fuji::property::CHANGES =>
        {
            fuji_changes(data)
        }
        // A text is of an odd length, its count one byte. A number of
        // eight bytes could be anything.
        (_, op::GET_DEVICE_PROP_VALUE | op::SET_DEVICE_PROP_VALUE) => {
            let known = is_known(maker, command.params.get(0));
            first(if known { number } else { 0 })
        }
        (Some(Maker::Canon), canon::op::GET_EVENT) => canon_records(data),
        (Some(Maker::Canon), canon::op::SET_PROPERTY) => {
            let known = word(data, 4).is_some_and(is_canon_number);
            first(if known { data.len() } else { 8 })
        }
        (
            Some(Maker::Nikon),
            nikon::op::GET_EVENT
            | nikon::op::GET_EVENT_EXTENDED
            | nikon::op::GET_VENDOR_PROPERTIES
            | nikon::op::GET_VENDOR_CODES
            | nikon::op::GET_OBJECT_SIZE,
        ) => first(data.len()),
        (Some(Maker::Sony), sony::op::CONNECT | sony::op::GET_EXTENDED_INFO) => first(data.len()),
        (Some(Maker::Sony), sony::op::GET_ALL_PROPERTIES) => sony_properties(data),
        (Some(Maker::Sony), sony::op::SET_PROPERTY | sony::op::CONTROL) if way == Way::Sent => {
            first(number)
        }
        _ => first(0),
    }
}

fn word(data: &[u8], at: usize) -> Option<u32> {
    let bytes = data.get(at..)?.first_chunk()?;
    Some(u32::from_le_bytes(*bytes))
}

/// Whether a property's number is one we know the meaning of, and it is
/// about the camera and the shot and not about who holds it. The makers'
/// are those named in libgphoto2's `ptp.h`, but for dates, folders,
/// network settings, and whatever has no clear name.
pub fn is_known(maker: Option<Maker>, property: u32) -> bool {
    // The standard's: no date, no address, no name.
    if matches!(property, 0x5001..=0x5010 | 0x5012..=0x501C) {
        return true;
    }
    match maker {
        Some(Maker::Canon) => is_canon_number(property),
        Some(Maker::Fujifilm) => matches!(
            property,
            fuji::property::PRIORITY | fuji::property::RELEASE | fuji::property::FOCUS
        ),
        Some(Maker::Nikon) => matches!(
            property,
            // The ISO.
            0xD054 | 0xD0B4 | 0xD0B5 | 0xD16A | 0xD183
            // The shutter speed, warnings, shots left, locks, the meter,
            // and where frames go.
            | 0xD100..=0xD10B
            // The second card's use, the raw's bits, and the first card.
            | 0xD148 | 0xD149 | 0xD156
            // The focus mode, and live view.
            | 0xD161 | 0xD1A0..=0xD1A6
            | 0xD1F0
        ),
        Some(Maker::Sony) => matches!(
            property,
            0xD200 | 0xD201 | 0xD203
            // From the shutter speed to the live view's status.
            | 0xD20D..=0xD211 | 0xD213..=0xD219 | 0xD21B..=0xD21F | 0xD221
            | 0xD222 | 0xD224 | 0xD226 | 0xD229 | 0xD22C
            // The cards' state, and what is recorded and sent.
            | 0xD248..=0xD24A | 0xD24E..=0xD253 | 0xD256..=0xD258
            | 0xD25A | 0xD264 | 0xD268 | 0xD269
            // The buttons.
            | 0xD2C1..=0xD2C5 | 0xD2C7
        ),
        None => false,
    }
}

/// Fujifilm's list of changes, one a line: a code of two bytes and a
/// value of four.
fn fuji_changes(data: &[u8]) -> Vec<Part> {
    let mut parts = vec![Part::first(0..data.len().min(2), 2)];
    let mut at = 2;
    while at < data.len() {
        let end = (at + 6).min(data.len());
        let code = data
            .get(at..at + 2)
            .map_or(0, |b| u32::from(b[0]) | u32::from(b[1]) << 8);
        let known = is_known(Some(Maker::Fujifilm), code);
        parts.push(Part::first(at..end, if known { 6 } else { 2 }));
        at = end;
    }
    parts
}

/// Canon's properties that are numbers we know.
fn is_canon_number(property: u32) -> bool {
    use canon::property::*;
    matches!(
        property,
        APERTURE
            | SHUTTER_SPEED
            | ISO
            | EXPOSURE_MODE
            | AVAILABLE_SHOTS
            | DESTINATION
            | IMAGE_FORMAT
            | IMAGE_FORMAT_CARD_1
            | IMAGE_FORMAT_CARD_2
            | IMAGE_FORMAT_HOST
            | VIEWFINDER_OUTPUT
    )
}

/// Canon's records, one a line: the length and the code, and of the
/// body what is not a name.
fn canon_records(data: &[u8]) -> Vec<Part> {
    use eos::code::*;
    let mut parts = Vec::new();
    let mut at = 0;
    while let (Some(length), Some(code)) = (word(data, at), word(data, at + 4)) {
        let length = length as usize;
        if length < 8 || length > data.len() - at {
            break;
        }
        let known = word(data, at + 8).is_some_and(is_canon_number);
        let body = match code {
            PROPERTY | OPTIONS if known => length,
            PROPERTY | OPTIONS => 4,
            OBJECT_ADDED | OBJECT_CHANGED => 32,
            OBJECT_ADDED_64 | OBJECT_ADDED_64_LONG => 36,
            TRANSFER => 20,
            TRANSFER_64 | TRANSFER_64_LONG => 24,
            OBJECT_REMOVED | CAMERA_STATUS | WILL_SHUT_DOWN => length,
            _ => 0,
        };
        parts.push(Part::first(at..at + length, 8 + body));
        at += length;
    }
    if at < data.len() {
        parts.push(Part::first(at..data.len(), 0));
    }
    parts
}

/// Sony's descriptions, one a line, without texts, lists of bytes, and
/// the numbers we do not know.
fn sony_properties(data: &[u8]) -> Vec<Part> {
    let mut parts = vec![Part::first(0..data.len().min(8), 8)];
    // Which protocol it is changes nothing in the layout.
    let read = sony::properties::each(data, Protocol::Third, |d| {
        parts.push(if is_known(Some(Maker::Sony), d.property.code.into()) {
            Part::but(d.at, &d.hidden)
        } else {
            // The code, the type, and the flags.
            Part::first(d.at, 6)
        });
    });
    if let Err((at, _)) = read {
        // The code, the type, and the flags of the one not understood.
        parts.push(Part::first(at.max(8).min(data.len())..data.len(), 6));
    } else if let Some(last) = parts.last()
        && last.at.end < data.len()
    {
        parts.push(Part::first(last.at.end..data.len(), 0));
    }
    parts
}

/// Passes data on, and keeps a copy or only the count.
struct Tee<'a> {
    sink: &'a mut dyn Write,
    kept: Option<Vec<u8>>,
    count: u64,
}

impl Write for Tee<'_> {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        let n = self.sink.write(data)?;
        self.count += n as u64;
        if let Some(kept) = &mut self.kept {
            let room = KEPT.saturating_sub(kept.len()).min(n);
            kept.extend_from_slice(&data[..room]);
        }
        Ok(n)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.sink.flush()
    }
}

impl<T: Transport> Transport for Traced<T> {
    fn transact(&mut self, command: &Command, data: Data<'_>) -> Result<Response> {
        let mut lines = vec![format!(
            "{:04x} {:x?}",
            command.operation,
            command.params.as_slice()
        )];
        let object = is_object(self.maker, command.operation);
        let answer = match data {
            Data::None => self.inner.transact(command, Data::None),
            Data::Out(sent) => {
                let sent_lines = self.describe(command, Way::Sent, sent);
                lines.extend(sent_lines.iter().map(|line| format!("  > {line}")));
                self.inner.transact(command, Data::Out(sent))
            }
            Data::In { sink, limit } => {
                let mut tee = Tee {
                    sink,
                    kept: (!object).then(Vec::new),
                    count: 0,
                };
                let answer = self.inner.transact(
                    command,
                    Data::In {
                        sink: &mut tee,
                        limit,
                    },
                );
                let (kept, count) = (tee.kept, tee.count);
                match kept {
                    Some(kept) if !kept.is_empty() => {
                        let came = self.describe(command, Way::Came, &kept);
                        lines.extend(came.iter().map(|line| format!("  < {line}")));
                    }
                    Some(_) => {}
                    None => lines.push(format!("  < {count} bytes of a photo")),
                }
                answer
            }
        };
        lines.push(match &answer {
            Ok(r) => format!(
                "  = {:04x} {} {:x?}",
                r.code,
                response_name(r.code),
                r.params.as_slice()
            ),
            // Only that it failed and how: an error of the system's could
            // name a path.
            Err(e) => format!("  = broke off: {}", kind_of(e)),
        });
        self.out.exchange(lines);
        answer
    }

    fn next_event(&mut self, wait: Duration) -> Result<Option<Event>> {
        let event = self.inner.next_event(wait);
        match &event {
            Ok(Some(e)) => self.out.exchange(vec![format!(
                "event {:04x} {:x?}",
                e.code,
                e.params.as_slice()
            )]),
            Ok(None) => {}
            Err(e) => self
                .out
                .exchange(vec![format!("events broke off: {}", kind_of(e))]),
        }
        event
    }

    fn reset(&mut self) -> Result<()> {
        let done = self.inner.reset();
        self.out.exchange(vec![format!("reset: {}", done.is_ok())]);
        done
    }

    fn manages_session(&self) -> bool {
        self.inner.manages_session()
    }

    fn listed_operations(&mut self) -> Vec<u16> {
        let listed = self.inner.listed_operations();
        if !listed.is_empty() {
            self.out
                .exchange(vec![format!("the system lists {listed:04x?}")]);
        }
        listed
    }
}

fn kind_of(e: &crate::Error) -> String {
    match e {
        crate::Error::Write(e) => format!("not written, {:?}", e.kind()),
        e => e.to_string(),
    }
}

/// Writes lines with their times, and an exchange that repeats once.
struct Recorder {
    out: Option<Box<dyn Write>>,
    began: Instant,
    written: u64,
    last: Vec<String>,
    repeats: u64,
}

impl Recorder {
    fn new(out: Box<dyn Write>) -> Recorder {
        Recorder {
            out: Some(out),
            began: Instant::now(),
            written: 0,
            last: Vec::new(),
            repeats: 0,
        }
    }

    fn exchange(&mut self, lines: Vec<String>) {
        if lines == self.last {
            self.repeats += 1;
            return;
        }
        self.repeated();
        self.line(&format!("{:8.3} s", self.began.elapsed().as_secs_f64()));
        for line in &lines {
            self.line(line);
        }
        self.last = lines;
        self.flush();
    }

    fn repeated(&mut self) {
        let times = std::mem::take(&mut self.repeats);
        if times != 0 {
            self.line(&format!("the same {times} more times"));
        }
    }

    /// A failure to write ends the record and nothing else.
    fn line(&mut self, line: &str) {
        let Some(out) = &mut self.out else { return };
        self.written += line.len() as u64 + 1;
        let full = self.written > FULL;
        let line = if full { "The record is full." } else { line };
        let done = writeln!(out, "{line}");
        if let Err(e) = &done {
            log::warn!("the trace stopped: {}", e.kind());
        }
        if full || done.is_err() {
            self.flush();
            self.out = None;
        }
    }

    fn flush(&mut self) {
        if let Some(out) = &mut self.out
            && let Err(e) = out.flush()
        {
            log::warn!("the trace stopped: {}", e.kind());
            self.out = None;
        }
    }
}

impl Drop for Recorder {
    fn drop(&mut self) {
        self.repeated();
        self.flush();
    }
}

#[cfg(test)]
mod tests;
