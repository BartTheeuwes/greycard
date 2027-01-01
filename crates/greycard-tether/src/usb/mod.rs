//! PTP over USB: the still-image class (6/1/1).
//!
//! [`framing`] is the class itself, over a [`framing::Pipe`] of plain
//! reads and writes; the pipe here is `nusb`'s. Linux is where it is
//! meant to run. It compiles elsewhere, but Windows wants the camera's
//! driver swapped before `nusb` can open it, so there `transport::wpd`
//! is used, and macOS's own camera service takes the camera first.

pub mod framing;

use std::time::Duration;

use nusb::descriptors::TransferType;
use nusb::transfer::{
    Buffer, Bulk, ControlIn, ControlOut, ControlType, Direction, In, Interrupt, Out, Recipient,
    TransferError,
};
use nusb::{Endpoint, ErrorKind, Interface, MaybeFuture};

use crate::{Error, Result};
use framing::{Framed, Pipe, packet_fits};

/// The still-image class, its subclass, and PTP.
const STILL_IMAGE: (u8, u8, u8) = (6, 1, 1);

/// Class requests are answered at once or not at all.
const CONTROL_TIMEOUT: Duration = Duration::from_secs(2);

pub const CANON: u16 = 0x04A9;
pub const FUJIFILM: u16 = 0x04CB;
pub const NIKON: u16 = 0x04B0;
pub const SONY: u16 = 0x054C;

/// A still-image device on the bus, not yet opened.
pub struct Device {
    info: nusb::DeviceInfo,
    interface: u8,
}

/// Every still-image device on the bus. Nothing is opened.
pub fn devices() -> Result<Vec<Device>> {
    let found = nusb::list_devices().wait().map_err(from_nusb)?;
    Ok(found
        .filter_map(|info| {
            let interface = info
                .interfaces()
                .find(|i| (i.class(), i.subclass(), i.protocol()) == STILL_IMAGE)?
                .interface_number();
            Some(Device { info, interface })
        })
        .collect())
}

/// The cameras of the makers we know on the bus, by vendor and product,
/// and the driver that holds each. A maker's program can put its own
/// there, and then Windows' camera driver does not see the camera.
#[cfg(windows)]
pub fn drivers() -> Result<Vec<(u16, u16, String)>> {
    let found = nusb::list_devices().wait().map_err(from_nusb)?;
    Ok(found
        .map(|d| {
            let driver = d.driver().unwrap_or("none").to_owned();
            (d.vendor_id(), d.product_id(), driver)
        })
        .filter(|d| crate::maker::Maker::of_usb(d.0).is_some())
        .collect())
}

impl Device {
    pub fn vendor_id(&self) -> u16 {
        self.info.vendor_id()
    }

    pub fn product_id(&self) -> u16 {
        self.info.product_id()
    }

    /// The name the device gives itself.
    pub fn name(&self) -> &str {
        self.info.product_string().unwrap_or("")
    }

    pub fn maker(&self) -> &str {
        self.info.manufacturer_string().unwrap_or("")
    }

    /// Where on the bus it is, for telling two of a kind apart.
    pub fn place(&self) -> String {
        format!("{}:{}", self.info.bus_id(), self.info.device_address())
    }

    /// Open the device and claim its still-image interface. Nothing is
    /// taken from another program: one that holds it gives
    /// [`Error::Busy`].
    pub fn open(&self) -> Result<Framed<NusbPipe>> {
        let device = self.info.open().wait().map_err(from_nusb)?;
        let interface = device
            .claim_interface(self.interface)
            .wait()
            .map_err(from_nusb)?;
        let mut framed = Framed::new(NusbPipe::new(interface)?);
        // A Canon does not answer OpenSession while the end of a broken
        // session is still unread (libgphoto2, seen on an R50).
        if self.vendor_id() == CANON {
            framed.discard_stale()?;
        }
        Ok(framed)
    }
}

/// The class's three endpoints, over `nusb`.
pub struct NusbPipe {
    interface: Interface,
    bulk_in: Endpoint<Bulk, In>,
    bulk_out: Endpoint<Bulk, Out>,
    interrupt: Endpoint<Interrupt, In>,
}

impl NusbPipe {
    fn new(interface: Interface) -> Result<NusbPipe> {
        let find = |kind: TransferType, direction: Direction| {
            interface
                .descriptor()
                .and_then(|d| {
                    d.endpoints()
                        .find(|e| e.transfer_type() == kind && e.direction() == direction)
                        .map(|e| e.address())
                })
                .ok_or(Error::Malformed("still-image interface"))
        };
        let bulk_in = find(TransferType::Bulk, Direction::In)?;
        let bulk_out = find(TransferType::Bulk, Direction::Out)?;
        let interrupt = find(TransferType::Interrupt, Direction::In)?;
        let pipe = NusbPipe {
            bulk_in: interface.endpoint(bulk_in).map_err(from_nusb)?,
            bulk_out: interface.endpoint(bulk_out).map_err(from_nusb)?,
            interrupt: interface.endpoint(interrupt).map_err(from_nusb)?,
            interface,
        };
        // The sizes are the device's word, and lengths are counted in
        // them from here on.
        if packet_fits(pipe.bulk_in.max_packet_size())
            && packet_fits(pipe.bulk_out.max_packet_size())
            && pipe.interrupt.max_packet_size() != 0
        {
            Ok(pipe)
        } else {
            Err(Error::Malformed("packet size"))
        }
    }

    fn index(&self) -> u16 {
        u16::from(self.interface.interface_number())
    }
}

impl Pipe for NusbPipe {
    fn max_packet(&self) -> usize {
        self.bulk_in.max_packet_size()
    }

    fn read(&mut self, len: usize, timeout: Duration) -> Result<Vec<u8>> {
        let done = self.bulk_in.transfer_blocking(Buffer::new(len), timeout);
        let data = done.buffer.into_vec();
        match done.status {
            Ok(()) => Ok(data),
            // What came before the timeout is not lost.
            Err(TransferError::Cancelled) if !data.is_empty() => Ok(data),
            Err(e) => Err(from_transfer(e)),
        }
    }

    fn write(&mut self, data: Vec<u8>, timeout: Duration) -> Result<()> {
        let done = self.bulk_out.transfer_blocking(data.into(), timeout);
        done.status.map_err(from_transfer)
    }

    fn interrupt(&mut self, wait: Duration) -> Result<Option<Vec<u8>>> {
        // One read stays posted between calls, so an event that comes
        // while nobody waits is kept.
        if self.interrupt.pending() == 0 {
            let len = self.interrupt.max_packet_size();
            self.interrupt.submit(Buffer::new(len));
        }
        match self.interrupt.wait_next_complete(wait) {
            None => Ok(None),
            Some(done) => {
                done.status.map_err(from_transfer)?;
                Ok(Some(done.buffer.into_vec()))
            }
        }
    }

    fn class_out(&mut self, request: u8, data: &[u8]) -> Result<()> {
        let control = ControlOut {
            control_type: ControlType::Class,
            recipient: Recipient::Interface,
            request,
            value: 0,
            index: self.index(),
            data,
        };
        self.interface
            .control_out(control, CONTROL_TIMEOUT)
            .wait()
            .map_err(from_transfer)
    }

    fn class_in(&mut self, request: u8, length: u16) -> Result<Vec<u8>> {
        let control = ControlIn {
            control_type: ControlType::Class,
            recipient: Recipient::Interface,
            request,
            value: 0,
            index: self.index(),
            length,
        };
        self.interface
            .control_in(control, CONTROL_TIMEOUT)
            .wait()
            .map_err(from_transfer)
    }

    fn clear_halt(&mut self) -> Result<()> {
        self.bulk_in.clear_halt().wait().map_err(from_nusb)?;
        self.bulk_out.clear_halt().wait().map_err(from_nusb)
    }
}

fn from_nusb(e: nusb::Error) -> Error {
    match e.kind() {
        ErrorKind::Busy => Error::Busy,
        ErrorKind::PermissionDenied => Error::Permission,
        ErrorKind::Disconnected => Error::Disconnected,
        _ => Error::Usb(e.to_string()),
    }
}

fn from_transfer(e: TransferError) -> Error {
    match e {
        TransferError::Cancelled => Error::Timeout,
        TransferError::Stall => Error::Stalled,
        TransferError::Disconnected => Error::Disconnected,
        e => Error::Usb(e.to_string()),
    }
}
