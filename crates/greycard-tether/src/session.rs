//! A PTP session and the standard's operations.

use std::io::{self, Write};
use std::time::Duration;

use crate::codes::{ALL, op, response};
use crate::data::{DeviceInfo, ObjectInfo};
use crate::props::{self, Property};
use crate::transport::{Command, Data, Event, Response, Transport};
use crate::wire::{Params, Reader};
use crate::{Error, Result};

/// The most a dataset may be. An object goes to its own writer and has
/// its own limit.
pub const DATASET_LIMIT: u64 = 16 << 20;

/// The most objects a camera may list: more than a full card holds.
pub const HANDLES: u64 = 1 << 18;

/// How much of an object one partial read asks for. libgphoto2 found
/// that an EOS R takes 1 MB and not 5.
pub const PART: u32 = 1 << 20;

/// An open session.
pub struct Session<T> {
    transport: T,
    next: u32,
    info: DeviceInfo,
    /// The operations the system knew of and the device info did not.
    added: Vec<u16>,
}

impl<T: Transport> Session<T> {
    /// Open a session and read what the camera can do.
    ///
    /// A session some program left open is closed and opened again, so
    /// that both sides count transactions from the start.
    pub fn open(transport: T) -> Result<Session<T>> {
        let mut session = Session {
            transport,
            next: 0,
            info: DeviceInfo::default(),
            added: Vec::new(),
        };
        if !session.transport.manages_session() {
            match session.begin() {
                Err(e) if e.response() == Some(response::SESSION_ALREADY_OPEN) => {
                    log::info!("the camera had a session open; opening it again");
                    session.command(op::CLOSE_SESSION, [])?;
                    session.begin()?;
                }
                other => other?,
            }
        }
        let info = session.dataset(op::GET_DEVICE_INFO, []);
        match info.and_then(|data| DeviceInfo::read(&data)) {
            Ok(info) => {
                session.info = info;
                session.add_listed();
                Ok(session)
            }
            Err(e) => {
                session.abandon();
                Err(e)
            }
        }
    }

    fn add_listed(&mut self) {
        for operation in self.transport.listed_operations() {
            if !self.info.does(operation) {
                self.info.operations.push(operation);
                self.added.push(operation);
            }
        }
    }

    fn begin(&mut self) -> Result<()> {
        // OpenSession is transaction 0, outside any session.
        self.next = 0;
        self.command(op::OPEN_SESSION, [1])?;
        Ok(())
    }

    pub fn close(mut self) -> Result<T> {
        if !self.transport.manages_session() {
            self.command(op::CLOSE_SESSION, [])?;
        }
        Ok(self.transport)
    }

    /// Close it after an error, which is the one to tell of.
    pub fn abandon(self) {
        if let Err(e) = self.close() {
            log::info!("the session was not closed: {e}");
        }
    }

    pub fn info(&self) -> &DeviceInfo {
        &self.info
    }

    /// Which of the operations came from the system's own list alone.
    pub fn added(&self) -> &[u16] {
        &self.added
    }

    pub fn transport(&self) -> &T {
        &self.transport
    }

    pub fn transport_mut(&mut self) -> &mut T {
        &mut self.transport
    }

    pub fn next_event(&mut self, wait: Duration) -> Result<Option<Event>> {
        self.transport.next_event(wait)
    }

    fn transact(&mut self, operation: u16, params: Params, data: Data<'_>) -> Result<Response> {
        let command = Command {
            operation,
            transaction: self.next,
            params,
        };
        // 0 and 0xFFFFFFFF are not transactions of a session.
        self.next = match self.next {
            0xFFFF_FFFE.. => 1,
            n => n + 1,
        };
        let response = self.transport.transact(&command, data)?;
        log::trace!(
            "{operation:#06x} {:x?} -> {:#06x} {:x?}",
            params.as_slice(),
            response.code,
            response.params.as_slice()
        );
        if response.code == response::OK {
            Ok(response)
        } else {
            Err(Error::Refused {
                operation,
                code: response.code,
            })
        }
    }

    /// An operation with no data.
    pub fn command(&mut self, operation: u16, params: impl Into<Params>) -> Result<Response> {
        self.transact(operation, params.into(), Data::None)
    }

    /// An operation that sends data.
    pub fn send(
        &mut self,
        operation: u16,
        params: impl Into<Params>,
        data: &[u8],
    ) -> Result<Response> {
        self.transact(operation, params.into(), Data::Out(data))
    }

    /// An operation that answers with a dataset.
    pub fn dataset(&mut self, operation: u16, params: impl Into<Params>) -> Result<Vec<u8>> {
        self.dataset_within(operation, params, DATASET_LIMIT)
    }

    /// The same, of `limit` bytes at most.
    pub fn dataset_within(
        &mut self,
        operation: u16,
        params: impl Into<Params>,
        limit: u64,
    ) -> Result<Vec<u8>> {
        let mut data = Vec::new();
        self.receive(operation, params, &mut data, limit)?;
        Ok(data)
    }

    /// An operation whose data goes to `sink`, `limit` bytes at most.
    /// The response, and how many bytes came.
    pub fn receive(
        &mut self,
        operation: u16,
        params: impl Into<Params>,
        sink: &mut dyn Write,
        limit: u64,
    ) -> Result<(Response, u64)> {
        let mut counted = Counted { sink, count: 0 };
        let response = self.transact(
            operation,
            params.into(),
            Data::In {
                sink: &mut counted,
                limit,
            },
        )?;
        Ok((response, counted.count))
    }

    /// What the camera says of one property.
    pub fn property(&mut self, code: u16) -> Result<Property> {
        let data = self.dataset_within(
            op::GET_DEVICE_PROP_DESC,
            [u32::from(code)],
            props::DESCRIPTION,
        )?;
        let property = Property::read(&data)?;
        if property.code == code {
            Ok(property)
        } else {
            Err(Error::Malformed("property description"))
        }
    }

    pub fn storage_ids(&mut self) -> Result<Vec<u32>> {
        let data = self.dataset(op::GET_STORAGE_IDS, [])?;
        Reader::new(&data, "storage list").u32s()
    }

    /// Every object on every storage, [`HANDLES`] at most.
    pub fn object_handles(&mut self) -> Result<Vec<u32>> {
        let limit = 4 + 4 * HANDLES;
        let data = self.dataset_within(op::GET_OBJECT_HANDLES, [ALL, 0, 0], limit)?;
        Reader::new(&data, "object list").u32s()
    }

    pub fn object_info(&mut self, handle: u32) -> Result<ObjectInfo> {
        ObjectInfo::read(&self.dataset(op::GET_OBJECT_INFO, [handle])?)
    }

    /// Delete an object from the camera. Nothing in this crate calls it.
    pub fn delete_object(&mut self, handle: u32) -> Result<()> {
        self.command(op::DELETE_OBJECT, [handle, 0]).map(drop)
    }

    /// A whole object in one data phase, `size` bytes.
    pub fn object(&mut self, handle: u32, size: u64, sink: &mut dyn Write) -> Result<()> {
        let (_, got) = self.receive(op::GET_OBJECT, [handle], sink, size)?;
        if got == size {
            Ok(())
        } else {
            Err(Error::Short { got, size })
        }
    }

    /// A whole object that the camera may drop once it is read. There is
    /// no second try, so what came is kept, `limit` at most, though it
    /// is not the `size` it was said to be: the transfer ended well.
    pub fn object_once(
        &mut self,
        handle: u32,
        size: u64,
        limit: u64,
        sink: &mut dyn Write,
    ) -> Result<()> {
        let (_, got) = self.receive(op::GET_OBJECT, [handle], sink, limit)?;
        if got == 0 {
            return Err(Error::NoSize);
        }
        if got != size {
            log::warn!("object {handle:#010x} was said to be {size} bytes, and {got} came whole");
        }
        Ok(())
    }

    /// An object in parts of [`PART`] bytes, by an operation that takes
    /// a handle, an offset, and a length: the standard's, or a maker's
    /// own of the same shape.
    pub fn object_in_parts(
        &mut self,
        operation: u16,
        handle: u32,
        size: u64,
        sink: &mut dyn Write,
    ) -> Result<()> {
        self.in_parts(operation, size, sink, |from, want| {
            Params::from([handle, from, want])
        })
    }

    /// The same, for an operation whose parameters are another shape:
    /// `params` makes them from an offset and a length.
    pub fn in_parts(
        &mut self,
        operation: u16,
        size: u64,
        sink: &mut dyn Write,
        params: impl Fn(u32, u32) -> Params,
    ) -> Result<()> {
        // The offset is 32 bits.
        if size > u64::from(u32::MAX) {
            return Err(Error::Unsupported("parts of an object past 4 GB".into()));
        }
        let mut got = 0u64;
        while got < size {
            let want = (size - got).min(u64::from(PART));
            let params = params(got as u32, want as u32);
            let (_, came) = self.receive(operation, params, sink, want)?;
            if came == 0 {
                return Err(Error::Short { got, size });
            }
            got += came;
        }
        Ok(())
    }
}

/// Counts what reaches the sink.
struct Counted<'a> {
    sink: &'a mut dyn Write,
    count: u64,
}

impl Write for Counted<'_> {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        let n = self.sink.write(data)?;
        self.count += n as u64;
        Ok(n)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.sink.flush()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::data::fixtures;
    use crate::mock::{Mock, Step};
    use crate::wire::build;

    fn info() -> Vec<u8> {
        fixtures::device_info(0, "", "Maker", "Model", &[op::GET_OBJECT])
    }

    #[test]
    fn a_session_opens_counts_and_closes() {
        let mock = Mock::new([
            Step::ok(op::OPEN_SESSION, &[1]),
            Step::data(op::GET_DEVICE_INFO, &[], info()),
            Step::data(op::GET_STORAGE_IDS, &[], build::u32s(&[0x0001_0001])),
            Step::data(op::GET_OBJECT_HANDLES, &[ALL, 0, 0], build::u32s(&[7, 8])),
            Step::data(
                op::GET_OBJECT_INFO,
                &[7],
                fixtures::object_info(0x3801, 4, "A.JPG"),
            ),
            Step::data(op::GET_OBJECT, &[7], b"\xFF\xD8\xFF\xD9".to_vec()),
            Step::ok(op::DELETE_OBJECT, &[7, 0]),
            Step::ok(op::CLOSE_SESSION, &[]),
        ]);
        let mut session = Session::open(mock).unwrap();
        assert_eq!(session.info().model, "Model");
        assert_eq!(session.storage_ids().unwrap(), [0x0001_0001]);
        assert_eq!(session.object_handles().unwrap(), [7, 8]);
        assert_eq!(session.object_info(7).unwrap().name, "A.JPG");
        let mut file = Vec::new();
        session.object(7, 4, &mut file).unwrap();
        assert_eq!(file, b"\xFF\xD8\xFF\xD9");
        session.delete_object(7).unwrap();
        let mock = session.close().unwrap();
        assert_eq!(mock.transactions, [0, 1, 2, 3, 4, 5, 6, 7]);
        mock.finished();
    }

    #[test]
    fn a_session_left_open_is_opened_again() {
        let mock = Mock::new([
            Step::refused(op::OPEN_SESSION, &[1], response::SESSION_ALREADY_OPEN),
            Step::ok(op::CLOSE_SESSION, &[]),
            Step::ok(op::OPEN_SESSION, &[1]),
            Step::data(op::GET_DEVICE_INFO, &[], info()),
        ]);
        let session = Session::open(mock).unwrap();
        assert_eq!(session.transport.transactions, [0, 1, 0, 1]);
    }

    #[test]
    fn a_transport_with_its_own_session_is_not_asked_for_one() {
        let mut mock = Mock::new([Step::data(op::GET_DEVICE_INFO, &[], info())]);
        mock.own_session = true;
        Session::open(mock).unwrap().close().unwrap().finished();
    }

    #[test]
    fn operations_the_system_lists_are_added_once() {
        let mut mock = Mock::new([Step::data(op::GET_DEVICE_INFO, &[], info())]);
        mock.own_session = true;
        mock.listed = vec![0x9115, op::GET_OBJECT, 0x9115];
        let session = Session::open(mock).unwrap();
        assert_eq!(session.info().operations, [op::GET_OBJECT, 0x9115]);
        assert_eq!(session.added(), [0x9115]);
    }

    fn opened(steps: impl IntoIterator<Item = Step>) -> Session<Mock> {
        let mut all = vec![
            Step::ok(op::OPEN_SESSION, &[1]),
            Step::data(op::GET_DEVICE_INFO, &[], info()),
        ];
        all.extend(steps);
        Session::open(Mock::new(all)).unwrap()
    }

    #[test]
    fn an_object_comes_in_parts() {
        let size = PART as usize + 5;
        let object: Vec<u8> = (0..size).map(|i| (i % 251) as u8).collect();
        let part = op::GET_PARTIAL_OBJECT;
        let mut session = opened([
            Step::data(part, &[9, 0, PART], object[..PART as usize].to_vec()),
            // A camera may send less than was asked for.
            Step::data(part, &[9, PART, 5], object[PART as usize..][..2].to_vec()),
            Step::data(
                part,
                &[9, PART + 2, 3],
                object[PART as usize + 2..].to_vec(),
            ),
        ]);
        let mut got = Vec::new();
        session
            .object_in_parts(part, 9, size as u64, &mut got)
            .unwrap();
        assert!(got == object);
        session.transport.finished();
    }

    #[test]
    fn an_object_that_stops_early_or_runs_on_is_an_error() {
        let part = op::GET_PARTIAL_OBJECT;
        let mut session = opened([Step::data(part, &[9, 0, 8], vec![])]);
        let e = session.object_in_parts(part, 9, 8, &mut io::sink());
        assert!(matches!(e, Err(Error::Short { got: 0, size: 8 })));

        let mut session = opened([Step::data(op::GET_OBJECT, &[9], vec![1; 9])]);
        let e = session.object(9, 8, &mut io::sink());
        assert!(matches!(e, Err(Error::TooLarge(8))));

        let mut session = opened([Step::data(op::GET_OBJECT, &[9], vec![1; 7])]);
        let e = session.object(9, 8, &mut io::sink());
        assert!(matches!(e, Err(Error::Short { got: 7, size: 8 })));
    }

    #[test]
    fn a_camera_that_does_not_say_what_it_is_is_closed() {
        for told in [
            Step::data(op::GET_DEVICE_INFO, &[], vec![1]),
            Step::broken(op::GET_DEVICE_INFO, &[], vec![]),
        ] {
            let close = Step::ok(op::CLOSE_SESSION, &[]);
            let mock = Mock::new([Step::ok(op::OPEN_SESSION, &[1]), told, close]);
            let left = mock.left.clone();
            assert!(Session::open(mock).is_err());
            assert_eq!(left.get(), 0);
        }
    }
}
