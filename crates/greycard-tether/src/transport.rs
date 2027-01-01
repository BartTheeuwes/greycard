//! What a transport does for the layers above it.
//!
//! One call is one PTP transaction: the command, at most one data phase
//! either way, and the response. A transport is told which way the data
//! goes before it starts, because WPD wants to know (it has a command
//! for each) and because ImageCaptureCore takes the outgoing data with
//! the command.
//!
//! [`crate::usb`] is the one over USB itself. [`wpd`] is the one through
//! Windows' own camera driver; what of it needs no Windows is in
//! [`driver`] and [`relay`].

pub mod driver;
pub mod relay;
#[cfg(windows)]
pub mod wpd;

use std::io::Write;
use std::time::Duration;

use crate::Result;
use crate::wire::Params;

/// An operation asked of the camera.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Command {
    pub operation: u16,
    /// The session's count. A transport that numbers its own
    /// transactions ignores it.
    pub transaction: u32,
    pub params: Params,
}

/// The data phase of a transaction.
pub enum Data<'a> {
    None,
    Out(&'a [u8]),
    /// The camera's data, written to `sink` as it arrives. Past `limit`
    /// bytes the transfer is given up.
    In {
        sink: &'a mut dyn Write,
        limit: u64,
    },
}

/// The camera's answer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Response {
    pub code: u16,
    pub params: Params,
}

/// Something the camera said unasked.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Event {
    pub code: u16,
    pub transaction: u32,
    pub params: Params,
}

pub trait Transport {
    /// One transaction. A response other than OK is a response, not an
    /// error: the session judges it.
    fn transact(&mut self, command: &Command, data: Data<'_>) -> Result<Response>;

    /// The next event, waiting at most `wait` for one.
    fn next_event(&mut self, wait: Duration) -> Result<Option<Event>>;

    /// Bring the camera back to where a session can be opened, after a
    /// transfer broke off.
    fn reset(&mut self) -> Result<()>;

    /// Whether the system opens and closes the session itself, as
    /// ImageCaptureCore and WPD do.
    fn manages_session(&self) -> bool {
        false
    }

    /// The makers' operations that the system lists for this camera,
    /// which the device info it hands on may leave out. None where we
    /// ask the camera ourselves.
    fn listed_operations(&mut self) -> Vec<u16> {
        Vec::new()
    }
}
