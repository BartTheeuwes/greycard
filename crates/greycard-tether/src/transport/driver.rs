//! One PTP transaction through a system's camera driver that takes it in
//! steps, as Windows' does: begin, read or write in pieces, and end.
//!
//! Nothing here needs Windows, so all that can be decided without it is
//! decided and tested here: how much to ask for, when to stop, that a
//! transfer once begun is always ended, and what an error means. The
//! steps are those of Microsoft's "Supporting MTP extensions"
//! (<https://learn.microsoft.com/en-us/windows/win32/wpd_sdk/supporting-mtp-extensions>).

use crate::codes::response;
use crate::transport::Response;
use crate::wire::Params;
use crate::{Error, Result};

/// A data phase the driver has begun.
#[derive(Debug)]
pub struct Transfer<C> {
    /// The driver's name for it.
    pub context: C,
    /// In bytes, where the driver knows it.
    pub total: Option<u64>,
    /// The most to ask for or hand over at once.
    pub piece: usize,
}

#[derive(Debug)]
pub enum Begun<C> {
    Open(Transfer<C>),
    /// Begun, and failed at once. It has still to be ended.
    Failed {
        context: C,
        error: Error,
    },
    /// The camera answered in place of a data phase.
    Answered(Response),
}

/// The driver's steps.
pub trait Driver {
    type Context;

    /// An operation with no data.
    fn plain(&mut self, operation: u16, params: &Params) -> Result<Response>;
    fn begin_read(&mut self, operation: u16, params: &Params) -> Result<Begun<Self::Context>>;
    fn begin_write(
        &mut self,
        operation: u16,
        params: &Params,
        size: u64,
    ) -> Result<Begun<Self::Context>>;
    /// The next bytes, `want` at most.
    fn read(&mut self, context: &Self::Context, want: usize) -> Result<Vec<u8>>;
    /// Hand `data` over; how much of it was taken.
    fn write(&mut self, context: &Self::Context, data: &[u8]) -> Result<usize>;
    /// End a transfer. It brings the camera's answer.
    fn end(&mut self, context: &Self::Context) -> Result<Response>;
    /// The makers' operations it lists.
    fn listed(&mut self) -> Result<Vec<u16>>;
    /// Close the camera and open it again.
    fn reopen(&mut self) -> Result<()>;
}

/// What goes with a command.
#[derive(Debug)]
pub enum Load {
    None,
    Out(Vec<u8>),
    /// Data to come, of `limit` bytes at most.
    In {
        limit: u64,
    },
}

/// Whether the next piece is wanted.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Go {
    On,
    Stop,
}

/// How a transaction went.
#[derive(Debug)]
pub struct Outcome {
    pub answer: Result<Response>,
    /// A transfer could not be ended, so what the driver makes of the
    /// next command is not known.
    pub lost: bool,
}

type Moved = std::result::Result<(), Broke>;

/// Why a data phase stopped before its end.
enum Broke {
    /// By our own choice, whatever the camera says to it.
    Ours(Error),
    Theirs(Error),
}

/// One transaction. What comes is given to `pass` piece by piece.
pub fn run<D: Driver>(
    driver: &mut D,
    operation: u16,
    params: &Params,
    load: Load,
    mut pass: impl FnMut(Vec<u8>) -> Go,
) -> Outcome {
    let begun = match &load {
        Load::None => {
            return Outcome {
                answer: driver.plain(operation, params),
                lost: false,
            };
        }
        Load::Out(data) => driver.begin_write(operation, params, data.len() as u64),
        Load::In { .. } => driver.begin_read(operation, params),
    };
    let (context, moved) = match begun {
        Ok(Begun::Open(transfer)) => {
            let moved = match &load {
                Load::Out(data) => write(driver, &transfer, data),
                Load::In { limit } => read(driver, &transfer, *limit, &mut pass),
                Load::None => Ok(()),
            };
            (transfer.context, moved)
        }
        Ok(Begun::Failed { context, error }) => (context, Err(Broke::Theirs(error))),
        Ok(Begun::Answered(response)) => {
            return Outcome {
                // An OK with no data where data was asked for is no
                // answer to it.
                answer: if response.code == response::OK {
                    Err(Error::Malformed("data phase"))
                } else {
                    Ok(response)
                },
                lost: false,
            };
        }
        Err(e) => {
            return Outcome {
                answer: Err(e),
                lost: false,
            };
        }
    };
    // Whatever happened: one that is not ended blocks the next.
    let ended = driver.end(&context);
    let lost = ended.is_err();
    let answer = match (moved, ended) {
        (Ok(()), ended) => ended,
        (Err(Broke::Ours(e)), _) => Err(e),
        // The camera's own refusal says more than the driver's error.
        (Err(Broke::Theirs(_)), Ok(r)) if r.code != response::OK => Ok(r),
        (Err(Broke::Theirs(e)), _) => Err(e),
    };
    Outcome { answer, lost }
}

fn read<D: Driver>(
    driver: &mut D,
    transfer: &Transfer<D::Context>,
    limit: u64,
    pass: &mut impl FnMut(Vec<u8>) -> Go,
) -> Moved {
    let piece = transfer.piece.max(1);
    if transfer.total.is_some_and(|total| total > limit) {
        return Err(Broke::Ours(Error::TooLarge(limit)));
    }
    let mut got = 0u64;
    loop {
        let want = match transfer.total {
            Some(total) if got >= total => return Ok(()),
            Some(total) => usize::try_from(total - got).unwrap_or(piece).min(piece),
            None => piece,
        };
        let data = driver
            .read(&transfer.context, want)
            .map_err(Broke::Theirs)?;
        let came = data.len();
        if came > want {
            return Err(Broke::Ours(Error::Malformed("data phase")));
        }
        got += came as u64;
        if got > limit {
            return Err(Broke::Ours(Error::TooLarge(limit)));
        }
        if came != 0 && pass(data) == Go::Stop {
            return Err(Broke::Ours(Error::Timeout));
        }
        match transfer.total {
            // Of an unknown length it ends with a short piece.
            None if came < want => return Ok(()),
            Some(size) if came == 0 => return Err(Broke::Theirs(Error::Short { got, size })),
            _ => {}
        }
    }
}

fn write<D: Driver>(driver: &mut D, transfer: &Transfer<D::Context>, data: &[u8]) -> Moved {
    let mut left = data;
    while !left.is_empty() {
        let piece = &left[..left.len().min(transfer.piece.max(1))];
        let taken = driver
            .write(&transfer.context, piece)
            .map_err(Broke::Theirs)?;
        if taken == 0 || taken > piece.len() {
            return Err(Broke::Theirs(Error::Stalled));
        }
        left = &left[taken..];
    }
    Ok(())
}

/// A transfer's size as the driver tells it: 0xFFFFFFFF is "not known".
pub fn known_total(told: Option<u64>) -> Option<u64> {
    told.filter(|&total| total != u64::from(u32::MAX) && total != u64::MAX)
}

/// How much to ask for at once, by what the driver would like.
pub fn piece(told: Option<u64>) -> usize {
    const LEAST: u64 = 16 << 10;
    const MOST: u64 = 4 << 20;
    told.map_or(256 << 10, |n| n.clamp(LEAST, MOST) as usize)
}

/// What a failed call of Windows' means to us. The numbers are from
/// `winerror.h` and `portabledevice.h`.
pub fn from_hresult(code: u32) -> Error {
    match code {
        // E_ACCESSDENIED.
        0x8007_0005 => Error::Permission,
        // ERROR_SHARING_VIOLATION, ERROR_BUSY, ERROR_DEVICE_IN_USE.
        0x8007_0020 | 0x8007_00AA | 0x8007_0964 => Error::Busy,
        // ERROR_FILE_NOT_FOUND, ERROR_DEV_NOT_EXIST,
        // ERROR_DEVICE_NOT_CONNECTED, E_WPD_DEVICE_NOT_OPEN.
        0x8007_0002 | 0x8007_0037 | 0x8007_048F | 0x802A_0002 => Error::Disconnected,
        // ERROR_SEM_TIMEOUT, ERROR_TIMEOUT, and then what a call that we
        // canceled gives: ERROR_OPERATION_ABORTED, ERROR_CANCELLED.
        0x8007_0079 | 0x8007_05B4 | 0x8007_03E3 | 0x8007_04C7 => Error::Timeout,
        // E_WPD_DEVICE_IS_HUNG.
        0x802A_0006 => Error::Hung,
        // E_NOTIMPL, ERROR_NOT_SUPPORTED: not Microsoft's MTP driver.
        0x8000_4001 | 0x8007_0032 => {
            Error::Unsupported("camera commands through this system driver".into())
        }
        code => Error::System(code),
    }
}

/// The vendor and the product in a device's path, which for a USB device
/// has `vid_04a9&pid_32f7` in it. The rest may hold the serial number
/// and is for nobody to see.
pub fn usb_ids(path: &str) -> Option<(u16, u16)> {
    let path = path.to_ascii_lowercase();
    let after = |mark: &str| {
        let at = path.find(mark)? + mark.len();
        let digits = path.get(at..at + 4)?;
        // from_str_radix takes a sign too.
        let hex = digits.bytes().all(|b| b.is_ascii_hexdigit());
        hex.then(|| u16::from_str_radix(digits, 16).ok()).flatten()
    };
    Some((after("vid_")?, after("pid_")?))
}

#[cfg(test)]
pub(crate) mod script {
    //! A driver that does as it is told and notes what it was asked.

    use std::collections::VecDeque;
    use std::sync::{Arc, Mutex};

    use super::*;

    pub type Log = Arc<Mutex<Vec<String>>>;

    #[derive(Default)]
    pub struct Script {
        pub log: Log,
        /// Refuses at once with this code.
        pub refuses: Option<u16>,
        /// Begins a transfer, and fails with this in the same breath.
        pub fails: Option<Error>,
        pub total: Option<u64>,
        pub piece: usize,
        /// What each read gives.
        pub reads: VecDeque<Result<Vec<u8>>>,
        /// How much each write takes, all where it is not said.
        pub takes: VecDeque<usize>,
        pub ends: Option<Result<u16>>,
        pub listed: Vec<u16>,
    }

    impl Script {
        pub fn did(&self, what: impl Into<String>) {
            self.log.lock().unwrap().push(what.into());
        }

        fn begin(&mut self) -> Begun<&'static str> {
            if let Some(error) = self.fails.take() {
                return Begun::Failed {
                    context: "one",
                    error,
                };
            }
            match self.refuses {
                Some(code) => Begun::Answered(answer(code)),
                None => Begun::Open(Transfer {
                    context: "one",
                    total: self.total,
                    piece: self.piece,
                }),
            }
        }
    }

    pub fn answer(code: u16) -> Response {
        Response {
            code,
            params: Params::default(),
        }
    }

    impl Driver for Script {
        type Context = &'static str;

        fn plain(&mut self, operation: u16, params: &Params) -> Result<Response> {
            self.did(format!("{operation:04x} {:?}", params.as_slice()));
            Ok(answer(self.refuses.unwrap_or(response::OK)))
        }
        fn begin_read(&mut self, operation: u16, _: &Params) -> Result<Begun<&'static str>> {
            self.did(format!("read {operation:04x}"));
            Ok(self.begin())
        }
        fn begin_write(
            &mut self,
            operation: u16,
            _: &Params,
            size: u64,
        ) -> Result<Begun<&'static str>> {
            self.did(format!("write {operation:04x} {size}"));
            Ok(self.begin())
        }
        fn read(&mut self, context: &&'static str, want: usize) -> Result<Vec<u8>> {
            assert_eq!(*context, "one");
            self.did(format!("want {want}"));
            self.reads.pop_front().unwrap_or(Ok(vec![]))
        }
        fn write(&mut self, _: &&'static str, data: &[u8]) -> Result<usize> {
            self.did(format!("give {data:?}"));
            Ok(self.takes.pop_front().unwrap_or(data.len()))
        }
        fn end(&mut self, context: &&'static str) -> Result<Response> {
            assert_eq!(*context, "one");
            self.did("end");
            self.ends.take().unwrap_or(Ok(response::OK)).map(answer)
        }
        fn listed(&mut self) -> Result<Vec<u16>> {
            Ok(self.listed.clone())
        }
        fn reopen(&mut self) -> Result<()> {
            self.did("reopen");
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::script::{Script, answer};
    use super::*;

    fn reading(mut script: Script, limit: u64) -> (Outcome, Vec<u8>, Vec<String>) {
        let mut got = Vec::new();
        let load = Load::In { limit };
        let done = run(&mut script, 0x1001, &Params::default(), load, |data| {
            got.extend(data);
            Go::On
        });
        let log = script.log.lock().unwrap().clone();
        (done, got, log)
    }

    #[test]
    fn data_of_a_known_size_is_asked_for_to_the_byte() {
        let script = Script {
            total: Some(10),
            piece: 4,
            // The second piece comes short, and is no end.
            reads: [
                Ok(vec![1; 4]),
                Ok(vec![2; 3]),
                Ok(vec![3; 3]),
                Ok(vec![9; 9]),
            ]
            .into(),
            ..Script::default()
        };
        let (done, got, log) = reading(script, 10);
        assert_eq!(done.answer.unwrap(), answer(response::OK));
        assert_eq!(got, [1, 1, 1, 1, 2, 2, 2, 3, 3, 3]);
        assert_eq!(log, ["read 1001", "want 4", "want 4", "want 3", "end"]);
        assert!(!done.lost);
    }

    #[test]
    fn data_of_an_unknown_size_ends_with_a_short_piece() {
        for last in [vec![], vec![2; 3]] {
            let script = Script {
                piece: 4,
                reads: [Ok(vec![1; 4]), Ok(last.clone())].into(),
                ..Script::default()
            };
            let (done, got, log) = reading(script, 100);
            assert!(done.answer.is_ok());
            assert_eq!(got.len(), 4 + last.len());
            assert_eq!(log, ["read 1001", "want 4", "want 4", "end"]);
        }
    }

    #[test]
    fn data_past_the_limit_is_not_kept_and_the_transfer_is_ended() {
        // Told beforehand: nothing is read.
        let script = Script {
            total: Some(11),
            piece: 4,
            ends: Some(Ok(0x2007)),
            ..Script::default()
        };
        let (done, got, log) = reading(script, 10);
        assert!(matches!(done.answer, Err(Error::TooLarge(10))));
        assert!(got.is_empty());
        assert_eq!(log, ["read 1001", "end"]);
        // Not told.
        let script = Script {
            piece: 4,
            reads: [Ok(vec![1; 4]), Ok(vec![1; 4])].into(),
            ..Script::default()
        };
        let (done, got, log) = reading(script, 7);
        assert!(matches!(done.answer, Err(Error::TooLarge(7))));
        assert_eq!((got.len(), log.last().unwrap().as_str()), (4, "end"));
    }

    #[test]
    fn a_transfer_that_breaks_is_ended_and_the_cameras_word_comes_first() {
        let broken = |ends| Script {
            total: Some(8),
            piece: 4,
            reads: [Ok(vec![1; 4]), Err(Error::System(1))].into(),
            ends: Some(ends),
            ..Script::default()
        };
        let (done, _, log) = reading(broken(Ok(0x2009)), 8);
        assert_eq!(done.answer.unwrap(), answer(0x2009));
        assert_eq!(log.last().unwrap(), "end");
        let (done, ..) = reading(broken(Ok(response::OK)), 8);
        assert!(matches!(done.answer, Err(Error::System(1))) && !done.lost);
        // One that cannot be ended leaves us without our place.
        let (done, ..) = reading(broken(Err(Error::System(2))), 8);
        assert!(matches!(done.answer, Err(Error::System(1))) && done.lost);
    }

    #[test]
    fn a_transfer_that_fails_as_it_begins_is_ended_too() {
        let failing = |ends| Script {
            fails: Some(Error::System(1)),
            ends: Some(ends),
            ..Script::default()
        };
        let (done, _, log) = reading(failing(Ok(0x2009)), 8);
        assert_eq!(done.answer.unwrap(), answer(0x2009));
        assert_eq!(log, ["read 1001", "end"]);
        let (done, ..) = reading(failing(Ok(response::OK)), 8);
        assert!(matches!(done.answer, Err(Error::System(1))) && !done.lost);
        let (done, ..) = reading(failing(Err(Error::System(2))), 8);
        assert!(matches!(done.answer, Err(Error::System(1))) && done.lost);
    }

    #[test]
    fn data_that_stops_early_is_an_error_though_the_end_was_good() {
        let script = Script {
            total: Some(8),
            piece: 8,
            reads: [Ok(vec![1; 5])].into(),
            ..Script::default()
        };
        let (done, ..) = reading(script, 8);
        assert!(matches!(done.answer, Err(Error::Short { got: 5, size: 8 })));
    }

    #[test]
    fn more_than_was_asked_for_is_refused() {
        let script = Script {
            total: Some(8),
            piece: 4,
            reads: [Ok(vec![1; 5])].into(),
            ..Script::default()
        };
        let (done, got, log) = reading(script, 8);
        assert!(matches!(done.answer, Err(Error::Malformed(_))));
        assert!(got.is_empty() && log.last().unwrap() == "end");
    }

    #[test]
    fn an_answer_in_place_of_data_is_the_answer() {
        let refusing = |code| Script {
            refuses: Some(code),
            ..Script::default()
        };
        let (done, _, log) = reading(refusing(0x2005), 8);
        assert_eq!(done.answer.unwrap(), answer(0x2005));
        // Nothing was begun, so there is nothing to end.
        assert_eq!(log, ["read 1001"]);
        let (done, ..) = reading(refusing(response::OK), 8);
        assert!(matches!(done.answer, Err(Error::Malformed(_))));
    }

    fn writing(mut script: Script, data: &[u8]) -> (Outcome, Vec<String>) {
        let load = Load::Out(data.to_vec());
        let params = Params::from([5]);
        let done = run(&mut script, 0x1016, &params, load, |_| Go::On);
        let log = script.log.lock().unwrap().clone();
        (done, log)
    }

    #[test]
    fn data_goes_out_in_pieces_and_what_was_not_taken_again() {
        let script = Script {
            piece: 2,
            takes: [1].into(),
            ..Script::default()
        };
        let (done, log) = writing(script, &[1, 2, 3]);
        assert!(done.answer.is_ok());
        assert_eq!(log, ["write 1016 3", "give [1, 2]", "give [2, 3]", "end"]);
        // A driver that takes nothing does not hold us for good, nor
        // one that claims more than it was given.
        for takes in [0, 3] {
            let script = Script {
                piece: 2,
                takes: [takes].into(),
                ..Script::default()
            };
            let (done, log) = writing(script, &[1, 2, 3]);
            assert!(matches!(done.answer, Err(Error::Stalled)));
            assert_eq!(log.last().unwrap(), "end");
        }
        // No bytes at all is still a data phase.
        let (done, log) = writing(Script::default(), &[]);
        assert!(done.answer.is_ok());
        assert_eq!(log, ["write 1016 0", "end"]);
    }

    #[test]
    fn sizes_from_the_driver_are_kept_within_reason() {
        assert_eq!(known_total(Some(0xFFFF_FFFF)), None);
        assert_eq!(known_total(Some(u64::MAX)), None);
        assert_eq!(known_total(Some(5 << 30)), Some(5 << 30));
        assert_eq!(known_total(None), None);
        assert_eq!(piece(Some(0)), 16 << 10);
        assert_eq!(piece(Some(u64::MAX)), 4 << 20);
        assert_eq!(piece(Some(256 << 10)), 256 << 10);
        assert_eq!(piece(None), 256 << 10);
    }

    #[test]
    fn the_ids_are_read_from_a_path_and_nothing_else_is() {
        let path = r"\\?\usb#VID_04a9&Pid_32F7#0123#{6ac27878-a6fa-4155-ba85-f98f491d4f33}";
        assert_eq!(usb_ids(path), Some((0x04A9, 0x32F7)));
        let one_of_two = r"\\?\usb#vid_054c&pid_0d10&mi_00#7&0&0000#{0}";
        assert_eq!(usb_ids(one_of_two), Some((0x054C, 0x0D10)));
        for bad in [
            "",
            r"\\?\swd#wpdbusenum#{0}",
            "vid_04a9",
            "vid_04a",
            "pid_1234&vid_+123",
            "vid_04é9&pid_0000",
        ] {
            assert_eq!(usb_ids(bad), None, "{bad}");
        }
        for end in 0..path.len() {
            let _ = usb_ids(&path[..end]);
        }
    }

    #[test]
    fn an_error_of_windows_is_said_without_its_text() {
        assert!(matches!(from_hresult(0x8007_0005), Error::Permission));
        assert!(matches!(from_hresult(0x8007_00AA), Error::Busy));
        assert!(matches!(from_hresult(0x8007_048F), Error::Disconnected));
        assert!(matches!(from_hresult(0x8007_03E3), Error::Timeout));
        assert!(matches!(from_hresult(0x802A_0006), Error::Hung));
        let other = from_hresult(0x8007_000D);
        assert!(other.to_string().contains("0x8007000d"), "{other}");
    }
}
