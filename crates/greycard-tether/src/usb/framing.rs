//! The still-image class's framing: which bytes on which endpoint make
//! one transaction.
//!
//! Each phase is a container on a bulk endpoint, ended by a short
//! packet, or by an empty one when it fills its last packet. Cameras
//! differ in the rest: some send the data's header alone and the data
//! after it, some leave the empty packet out and some do not, and an
//! error may come as a response where data was due. All of that is
//! taken here.
//!
//! The class requests and the care for those cameras follow libgphoto2's
//! `usb.c`
//! (<https://github.com/gphoto/libgphoto2/tree/master/camlibs/ptp2>),
//! LGPL version 2 or later, copyright 2001-2004 Mariusz Woloszyn,
//! 2003-2017 Marcus Meissner, and 2006-2007 Linus Walleij. The code is
//! ours.

use std::thread::sleep;
use std::time::{Duration, Instant};

use crate::codes::{event, response};
use crate::transport::{Command, Data, Event, Response, Transport};
use crate::wire::{HEADER, Header, MAX_PARAMS, Params, Reader, kind, params_container};
use crate::{Error, Result};

/// How long a camera may take to answer. A slow lens focuses for eight
/// seconds under a half press, and libgphoto2 has seen fifteen.
pub(crate) const ANSWER: Duration = Duration::from_secs(20);

/// The wait that shows nothing more is coming.
const QUIET: Duration = Duration::from_millis(200);

/// One read: a multiple of every bulk packet size.
const READ: usize = 512 << 10;

/// The slowest a data phase may come, in bytes a second, once it has
/// had [`ANSWER`] twice over.
const SLOWEST: u64 = 64 << 10;

/// Whether a bulk endpoint's packet size is one we can read by.
pub(super) fn packet_fits(size: usize) -> bool {
    size != 0 && READ.is_multiple_of(size)
}

/// Whether a data phase that brought `got` bytes in `elapsed` is held
/// open and not merely slow.
pub(crate) fn overdue(elapsed: Duration, got: u64) -> bool {
    elapsed > 2 * ANSWER + Duration::from_secs(got / SLOWEST)
}

/// How much of a broken transfer is thrown away before we give up.
const DISCARD: usize = 64;

/// The class's requests.
const CANCEL: u8 = 0x64;
const RESET: u8 = 0x66;
const STATUS: u8 = 0x67;

/// The plain reads and writes the class is made of.
pub trait Pipe {
    /// The bulk endpoints' packet size.
    fn max_packet(&self) -> usize;
    /// One bulk read, `len` bytes at most, ended early by a short
    /// packet. `len` is a multiple of [`Pipe::max_packet`].
    fn read(&mut self, len: usize, timeout: Duration) -> Result<Vec<u8>>;
    /// One bulk write. Empty is a packet with nothing in it.
    fn write(&mut self, data: Vec<u8>, timeout: Duration) -> Result<()>;
    /// One packet from the interrupt endpoint, if one comes.
    fn interrupt(&mut self, wait: Duration) -> Result<Option<Vec<u8>>>;
    fn class_out(&mut self, request: u8, data: &[u8]) -> Result<()>;
    fn class_in(&mut self, request: u8, length: u16) -> Result<Vec<u8>>;
    fn clear_halt(&mut self) -> Result<()>;
}

/// The still-image class over a pipe.
pub struct Framed<P> {
    pipe: P,
    /// Bytes read past the end of a data phase: the response, from a
    /// camera that sends no empty packet between them.
    spare: Vec<u8>,
    /// An event begun and not finished.
    event: Vec<u8>,
    /// A transfer broke off and could not be canceled.
    lost: bool,
}

/// What a data phase turned out to be.
enum Phase {
    Data,
    /// The camera skipped it and answered.
    Answer(Response),
}

impl<P: Pipe> Framed<P> {
    pub fn new(pipe: P) -> Framed<P> {
        Framed {
            pipe,
            spare: Vec::new(),
            event: Vec::new(),
            lost: false,
        }
    }

    /// Read what a broken session left unread.
    pub fn discard_stale(&mut self) -> Result<()> {
        self.spare.clear();
        for _ in 0..DISCARD {
            match self.pipe.read(READ, QUIET) {
                Ok(data) => log::debug!("discarded {} bytes left unread", data.len()),
                Err(Error::Timeout) => return Ok(()),
                Err(Error::Stalled) => self.pipe.clear_halt()?,
                Err(e) => return Err(e),
            }
        }
        Err(Error::LostPlace)
    }

    fn run(&mut self, command: &Command, data: Data<'_>) -> Result<Response> {
        self.spare.clear();
        let packed = params_container(
            kind::COMMAND,
            command.operation,
            command.transaction,
            &command.params,
        );
        self.pipe.write(packed, ANSWER)?;
        match data {
            Data::None => {}
            Data::Out(data) => self.send(command, data)?,
            Data::In { sink, limit } => {
                if let Phase::Answer(response) = self.receive(command, sink, limit)? {
                    return Ok(response);
                }
            }
        }
        let bytes = self.container()?;
        answer(&bytes, command)
    }

    fn send(&mut self, command: &Command, data: &[u8]) -> Result<()> {
        let length = u32::try_from(HEADER + data.len())
            .map_err(|_| Error::Unsupported("sending more than 4 GB".into()))?;
        let header = Header {
            length,
            kind: kind::DATA,
            code: command.operation,
            transaction: command.transaction,
        };
        let mut packed = header.write().to_vec();
        packed.extend_from_slice(data);
        let full = packed.len().is_multiple_of(self.pipe.max_packet());
        self.pipe.write(packed, ANSWER)?;
        if full {
            self.pipe.write(Vec::new(), ANSWER)?;
        }
        Ok(())
    }

    /// The start of the next container: what an earlier read ran into,
    /// or a new read.
    fn container(&mut self) -> Result<Vec<u8>> {
        if !self.spare.is_empty() {
            return Ok(std::mem::take(&mut self.spare));
        }
        let bytes = match self.pipe.read(READ, ANSWER) {
            Err(Error::Stalled) => {
                self.pipe.clear_halt()?;
                self.pipe.read(READ, ANSWER)?
            }
            other => other?,
        };
        // The empty packet that ended the phase before.
        if bytes.is_empty() {
            return self.pipe.read(READ, ANSWER);
        }
        Ok(bytes)
    }

    fn receive(
        &mut self,
        command: &Command,
        sink: &mut dyn std::io::Write,
        limit: u64,
    ) -> Result<Phase> {
        let mut bytes = self.container()?;
        let header = Header::read(&bytes)?;
        if header.kind == kind::RESPONSE {
            return answer(&bytes, command).map(Phase::Answer);
        }
        if (header.kind, header.code, header.transaction)
            != (kind::DATA, command.operation, command.transaction)
        {
            return Err(Error::Malformed("data container"));
        }
        let began = Instant::now();
        // Once a write fails we read on and throw the rest away: the
        // camera ends its phase, and the next transaction can be asked.
        let mut failed = None;
        let mut put = |data: &[u8]| {
            if failed.is_none()
                && let Err(e) = sink.write_all(data)
            {
                failed = Some(Error::Write(e));
            }
        };

        if header.length == u32::MAX {
            // The length was not known: a short packet ends it.
            let mut from = HEADER;
            let mut count = 0u64;
            loop {
                let data = &bytes[from..];
                count += data.len() as u64;
                if count > limit {
                    return Err(Error::TooLarge(limit));
                }
                put(data);
                if bytes.len() < READ {
                    break;
                }
                if overdue(began.elapsed(), count) {
                    return Err(Error::Timeout);
                }
                bytes = self.pipe.read(READ, ANSWER)?;
                from = 0;
            }
        } else {
            let size = u64::from(header.length) - HEADER as u64;
            let mut left = size;
            if left > limit {
                return Err(Error::TooLarge(limit));
            }
            let mut from = HEADER;
            let mut empty = 0;
            loop {
                let data = &bytes[from..];
                let ours = data.len().min(usize::try_from(left).unwrap_or(usize::MAX));
                put(&data[..ours]);
                left -= ours as u64;
                if left == 0 {
                    self.spare = data[ours..].to_vec();
                    break;
                }
                if overdue(began.elapsed(), size - left) {
                    return Err(Error::Timeout);
                }
                // Never ask past the phase's end: a camera that sends
                // no empty packet would leave the read waiting.
                let want = left
                    .next_multiple_of(self.pipe.max_packet() as u64)
                    .min(READ as u64);
                bytes = self.pipe.read(want as usize, ANSWER)?;
                from = 0;
                empty = if bytes.is_empty() { empty + 1 } else { 0 };
                if empty > 1 {
                    return Err(Error::Malformed("data phase"));
                }
            }
        }
        match failed {
            None => Ok(Phase::Data),
            Some(e) => {
                let bytes = self.container()?;
                answer(&bytes, command)?;
                Err(e)
            }
        }
    }

    /// Cancel a transaction that broke off, and see the camera ready
    /// for another.
    fn abandon(&mut self, transaction: u32) -> Result<()> {
        let mut request = event::CANCEL_TRANSACTION.to_le_bytes().to_vec();
        request.extend(transaction.to_le_bytes());
        self.pipe.class_out(CANCEL, &request)?;
        self.discard_stale()?;
        for _ in 0..20 {
            // A length, a code, and the endpoints that stalled.
            let status = self.pipe.class_in(STATUS, 20)?;
            let mut r = Reader::new(&status, "device status");
            let _length = r.u16()?;
            match r.u16()? {
                response::OK => return Ok(()),
                response::DEVICE_BUSY => sleep(Duration::from_millis(100)),
                _ => self.pipe.clear_halt()?,
            }
        }
        Err(Error::Timeout)
    }
}

/// A response container, checked against its command.
fn answer(bytes: &[u8], command: &Command) -> Result<Response> {
    let header = Header::read(bytes)?;
    let body = bytes
        .get(HEADER..header.length as usize)
        .filter(|_| header.kind == kind::RESPONSE && header.transaction == command.transaction)
        .ok_or(Error::Malformed("response"))?;
    Ok(Response {
        code: header.code,
        params: Params::read(body),
    })
}

impl<P: Pipe> Transport for Framed<P> {
    fn transact(&mut self, command: &Command, data: Data<'_>) -> Result<Response> {
        if self.lost {
            return Err(Error::LostPlace);
        }
        if !packet_fits(self.pipe.max_packet()) {
            return Err(Error::Malformed("packet size"));
        }
        let done = self.run(command, data);
        match &done {
            Ok(_) | Err(Error::Write(_)) => {}
            Err(Error::Disconnected) => self.lost = true,
            Err(e) => {
                log::warn!("operation {:#06x} broke off: {e}", command.operation);
                if let Err(e) = self.abandon(command.transaction) {
                    log::warn!("and could not be canceled: {e}");
                    self.lost = true;
                }
            }
        }
        done
    }

    fn next_event(&mut self, wait: Duration) -> Result<Option<Event>> {
        const LONGEST: usize = HEADER + MAX_PARAMS * 4;
        loop {
            if self.event.len() >= HEADER {
                let header = Header::read(&self.event).ok();
                let Some(header) =
                    header.filter(|h| h.kind == kind::EVENT && h.length as usize <= LONGEST)
                else {
                    log::debug!("not an event on the event endpoint");
                    self.event.clear();
                    return Ok(None);
                };
                let length = header.length as usize;
                if self.event.len() >= length {
                    let params = Params::read(&self.event[HEADER..length]);
                    self.event.drain(..length);
                    return Ok(Some(Event {
                        code: header.code,
                        transaction: header.transaction,
                        params,
                    }));
                }
            }
            // The rest of an event begun follows at once.
            let wait = if self.event.is_empty() { wait } else { QUIET };
            match self.pipe.interrupt(wait)? {
                Some(bytes) if !bytes.is_empty() => self.event.extend(bytes),
                _ => {
                    self.event.clear();
                    return Ok(None);
                }
            }
        }
    }

    fn reset(&mut self) -> Result<()> {
        self.pipe.class_out(RESET, &[])?;
        self.event.clear();
        self.discard_stale()?;
        self.lost = false;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use std::collections::VecDeque;
    use std::io;

    use super::*;

    /// A device that has its reads ready, each one transfer.
    #[derive(Default)]
    struct Wire {
        reads: VecDeque<Vec<u8>>,
        events: VecDeque<Vec<u8>>,
        written: Vec<Vec<u8>>,
        requests: Vec<u8>,
        /// What the device status says.
        status: Vec<u8>,
        /// The packet size it claims, where that is not [`PACKET`].
        packet: Option<usize>,
    }

    const PACKET: usize = 512;

    impl Pipe for Wire {
        fn max_packet(&self) -> usize {
            self.packet.unwrap_or(PACKET)
        }

        fn read(&mut self, len: usize, _timeout: Duration) -> Result<Vec<u8>> {
            assert!(len.is_multiple_of(PACKET) && len <= READ);
            let mut next = self.reads.pop_front().ok_or(Error::Timeout)?;
            if next.len() > len {
                self.reads.push_front(next.split_off(len));
            }
            Ok(next)
        }

        fn write(&mut self, data: Vec<u8>, _timeout: Duration) -> Result<()> {
            self.written.push(data);
            Ok(())
        }

        fn interrupt(&mut self, _wait: Duration) -> Result<Option<Vec<u8>>> {
            Ok(self.events.pop_front())
        }

        fn class_out(&mut self, request: u8, _data: &[u8]) -> Result<()> {
            self.requests.push(request);
            // Canceled: the camera drops what it had.
            self.reads.clear();
            Ok(())
        }

        fn class_in(&mut self, request: u8, _length: u16) -> Result<Vec<u8>> {
            self.requests.push(request);
            Ok(self.status.clone())
        }

        fn clear_halt(&mut self) -> Result<()> {
            Ok(())
        }
    }

    const OP: u16 = 0x1009;

    fn data(payload: &[u8]) -> Vec<u8> {
        let header = Header {
            length: (HEADER + payload.len()) as u32,
            kind: kind::DATA,
            code: OP,
            transaction: 3,
        };
        let mut out = header.write().to_vec();
        out.extend_from_slice(payload);
        out
    }

    fn ok() -> Vec<u8> {
        params_container(kind::RESPONSE, response::OK, 3, &Params::from([42]))
    }

    fn framed(reads: impl IntoIterator<Item = Vec<u8>>) -> Framed<Wire> {
        Framed::new(Wire {
            reads: reads.into_iter().collect(),
            status: [4u16.to_le_bytes(), response::OK.to_le_bytes()].concat(),
            ..Wire::default()
        })
    }

    fn command() -> Command {
        Command {
            operation: OP,
            transaction: 3,
            params: Params::from([7]),
        }
    }

    fn fetch(framed: &mut Framed<Wire>, limit: u64) -> Result<(Response, Vec<u8>)> {
        let mut got = Vec::new();
        let sink = &mut got;
        let response = framed.transact(&command(), Data::In { sink, limit })?;
        Ok((response, got))
    }

    fn payload(len: usize) -> Vec<u8> {
        (0..len).map(|i| (i % 253) as u8).collect()
    }

    #[test]
    fn a_data_phase_comes_whole_however_it_is_cut() {
        for len in [
            0,
            1,
            PACKET - HEADER,
            PACKET,
            READ - HEADER,
            READ,
            READ + 1,
            3 * READ + 77,
        ] {
            let sent = payload(len);
            let whole = data(&sent);
            let header_alone = vec![data(&sent)[..HEADER].to_vec(), sent.clone(), ok()];
            let together = vec![[whole.clone(), ok()].concat()];
            let empty_packet = vec![whole.clone(), vec![], ok()];
            for reads in [vec![whole, ok()], header_alone, together, empty_packet] {
                let mut framed = framed(reads.into_iter().filter(|r| len > 0 || !r.is_empty()));
                let (response, got) = fetch(&mut framed, len as u64).unwrap();
                assert!(got == sent, "{len} bytes");
                assert_eq!(response.params.as_slice(), [42]);
                assert!(framed.pipe.requests.is_empty());
            }
        }
    }

    #[test]
    fn a_packet_size_reads_cannot_go_by_is_refused() {
        for size in [0, 3, 500, READ * 2] {
            assert!(!packet_fits(size));
            let mut framed = framed([data(&[1]), ok()]);
            framed.pipe.packet = Some(size);
            let e = fetch(&mut framed, 10);
            assert!(matches!(e, Err(Error::Malformed("packet size"))));
            assert!(framed.pipe.written.is_empty());
        }
        for size in [8, 16, 32, 64, 512, 1024] {
            assert!(packet_fits(size));
        }
    }

    #[test]
    fn a_data_phase_may_be_slow_and_not_endless() {
        let seconds = Duration::from_secs;
        // A lens that focuses, then nothing much.
        assert!(!overdue(seconds(40), 0));
        assert!(overdue(seconds(41), 10));
        // 50 MB at 1 MB/s.
        assert!(!overdue(seconds(50), 50 << 20));
    }

    #[test]
    fn a_phase_of_unknown_length_ends_at_a_short_packet() {
        let sent = payload(READ + 100);
        let mut whole = data(&sent);
        whole[..4].copy_from_slice(&u32::MAX.to_le_bytes());
        let (_, got) = fetch(&mut framed([whole.clone(), ok()]), 1 << 20).unwrap();
        assert!(got == sent);
        let e = fetch(&mut framed([whole, ok()]), 1000);
        assert!(matches!(e, Err(Error::TooLarge(1000))));
    }

    #[test]
    fn a_response_in_place_of_data_is_the_answer() {
        let refused = params_container(kind::RESPONSE, 0x2009, 3, &Params::default());
        let (response, got) = fetch(&mut framed([refused]), 10).unwrap();
        assert_eq!(response.code, 0x2009);
        assert!(got.is_empty());
    }

    #[test]
    fn data_goes_out_with_its_header_and_an_empty_packet_when_full() {
        for (len, writes) in [(4, 2), (PACKET - HEADER, 3)] {
            let mut framed = framed([ok()]);
            let sent = payload(len);
            framed.transact(&command(), Data::Out(&sent)).unwrap();
            let written = &framed.pipe.written;
            assert_eq!(written.len(), writes);
            assert_eq!(
                written[0],
                params_container(kind::COMMAND, OP, 3, &Params::from([7]))
            );
            assert_eq!(written[1], data(&sent));
        }
    }

    #[test]
    fn more_than_the_limit_is_canceled_and_the_line_kept() {
        let mut framed = framed([data(&payload(100)), ok()]);
        assert!(matches!(fetch(&mut framed, 99), Err(Error::TooLarge(99))));
        assert_eq!(framed.pipe.requests, [CANCEL, STATUS]);
        framed.pipe.reads.push_back(ok());
        framed.transact(&command(), Data::None).unwrap();
    }

    #[test]
    fn a_line_that_cannot_be_cleared_waits_for_a_reset() {
        let mut framed = framed([]);
        framed.pipe.status = vec![0; 1];
        assert!(matches!(
            framed.transact(&command(), Data::None),
            Err(Error::Timeout)
        ));
        assert!(matches!(
            framed.transact(&command(), Data::None),
            Err(Error::LostPlace)
        ));
        framed.reset().unwrap();
        framed.pipe.reads.push_back(ok());
        framed.transact(&command(), Data::None).unwrap();
    }

    #[test]
    fn a_full_disk_leaves_the_line_in_place() {
        struct Full;
        impl io::Write for Full {
            fn write(&mut self, _: &[u8]) -> io::Result<usize> {
                Err(io::ErrorKind::StorageFull.into())
            }
            fn flush(&mut self) -> io::Result<()> {
                Ok(())
            }
        }
        let mut framed = framed([data(&payload(READ * 2)), ok(), ok()]);
        let sink = &mut Full;
        let limit = u64::MAX;
        let e = framed.transact(&command(), Data::In { sink, limit });
        assert!(matches!(e, Err(Error::Write(_))));
        assert!(framed.pipe.requests.is_empty());
        framed.transact(&command(), Data::None).unwrap();
    }

    #[test]
    fn a_response_to_another_transaction_is_refused() {
        let other = params_container(kind::RESPONSE, response::OK, 2, &Params::default());
        let e = framed([other]).transact(&command(), Data::None);
        assert!(matches!(e, Err(Error::Malformed(_))));
    }

    #[test]
    fn an_event_is_read_in_one_packet_or_in_pieces() {
        let whole = params_container(kind::EVENT, 0x4002, 9, &Params::from([5]));
        for cut in [16, 8, 13] {
            let mut framed = framed([]);
            framed.pipe.events = whole.chunks(cut).map(<[u8]>::to_vec).collect();
            let event = framed.next_event(QUIET).unwrap().unwrap();
            assert_eq!((event.code, event.transaction), (0x4002, 9));
            assert_eq!(event.params.as_slice(), [5]);
            assert_eq!(framed.next_event(QUIET).unwrap(), None);
        }
    }

    #[test]
    fn noise_on_any_endpoint_is_an_error_and_not_a_panic() {
        let mut noise = crate::wire::noise::Noise::new(1);
        for _ in 0..3000 {
            let mut framed = framed([]);
            for _ in 0..noise.below(5) {
                let mut bytes = noise.bytes(80);
                // Half of them get a plausible header.
                if bytes.len() >= HEADER && noise.below(2) == 0 {
                    let header = Header {
                        length: noise.below(100) as u32,
                        kind: noise.below(5) as u16,
                        code: OP,
                        transaction: 3,
                    };
                    bytes[..HEADER].copy_from_slice(&header.write());
                }
                framed.pipe.reads.push_back(bytes.clone());
                framed.pipe.events.push_back(bytes);
            }
            if let Ok((_, got)) = fetch(&mut framed, 64) {
                assert!(got.len() <= 64);
            }
            while let Ok(Some(_)) = framed.next_event(QUIET) {}
        }
    }
}
