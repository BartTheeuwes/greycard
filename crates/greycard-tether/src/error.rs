//! What goes wrong between us and a camera.

use crate::codes;

pub type Result<T> = std::result::Result<T, Error>;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// The camera answered, and not with OK.
    #[error("operation {operation:#06x} was refused: {} ({code:#06x})", codes::response_name(*.code))]
    Refused { operation: u16, code: u16 },
    /// The camera sent something its own lengths or layout deny.
    #[error("the camera sent a malformed {0}")]
    Malformed(&'static str),
    /// The camera had more to send than we asked for.
    #[error("the camera sent more than the {0} bytes expected")]
    TooLarge(u64),
    /// An object ended before its size.
    #[error("the object stopped at {got} of {size} bytes")]
    Short { got: u64, size: u64 },
    /// Neither the event nor the object's information gave a size.
    #[error("the camera did not say how large the object is")]
    NoSize,
    /// A read or write took too long.
    #[error("the camera did not answer in time")]
    Timeout,
    /// The camera went away.
    #[error("the camera is disconnected")]
    Disconnected,
    /// Another program holds the camera.
    #[error("another program is using the camera")]
    Busy,
    /// The system does not let this user open the camera.
    #[error("no permission to open the camera")]
    Permission,
    /// An earlier transfer broke off and the line was not cleared.
    #[error("the connection lost its place and needs a reset")]
    LostPlace,
    /// The endpoint stalled.
    #[error("the camera stalled the transfer")]
    Stalled,
    /// The camera stopped answering, and the call could not be ended.
    #[error("the camera hangs; switch it off and on")]
    Hung,
    /// The camera does not have this operation, property, or value.
    #[error("the camera does not offer {0}")]
    Unsupported(String),
    /// The camera answered OK to a setting and kept the old one.
    #[error("the camera did not take the setting")]
    Ignored,
    /// The lens did not focus, so nothing was shot.
    #[error("the camera could not focus")]
    NoFocus,
    /// Where the frame is being written failed, not the camera.
    #[error("writing the received data: {0}")]
    Write(#[source] std::io::Error),
    /// Anything else the system's own camera driver says. The number
    /// alone: its text could name a path, and that a serial number.
    #[error("the system's camera driver failed ({0:#010x})")]
    System(u32),
    /// Anything else the USB layer says.
    #[error("USB: {0}")]
    Usb(String),
}

impl Error {
    /// The camera's response code, when it answered with one.
    pub fn response(&self) -> Option<u16> {
        match self {
            Error::Refused { code, .. } => Some(*code),
            _ => None,
        }
    }
}
