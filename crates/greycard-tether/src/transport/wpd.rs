//! PTP through Windows' own camera driver, so that nobody has to swap
//! it: Windows Portable Devices takes an operation's number and its
//! parameters, and one data phase, and hands them to the camera. **It
//! has met no camera, and has been compiled but never run.**
//!
//! Only the calls themselves are here. What to ask and when to stop is
//! [`driver`](super::driver), and the thread is
//! [`relay`](super::relay)'s.
//!
//! From Microsoft's documentation alone:
//! <https://learn.microsoft.com/en-us/windows/win32/wpd_sdk/supporting-mtp-extensions>
//! and the pages of the commands it names.
//!
//! # Threads
//!
//! Every thread that speaks to WPD here is one we started and put in the
//! multithreaded apartment (MTA), so whatever apartment the caller's
//! thread is in is left alone. The relay's thread makes the device,
//! makes all calls to it, and lets it go. [`IPortableDevice::Cancel`]
//! alone comes from another, which is what it is for. The device is made
//! as `PortableDeviceFTM`, the class whose objects may be called from
//! any thread. An apartment outlives every interface made in it.
//!
//! # The session
//!
//! It is Windows' own. No OpenSession and no CloseSession is sent, and
//! the numbers of the transactions are the driver's.

use std::marker::PhantomData;
use std::ptr;
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;

use windows::Win32::Devices::PortableDevices::*;
use windows::Win32::Foundation::PROPERTYKEY;
use windows::Win32::System::Com::StructuredStorage::PROPVARIANT;
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree,
    CoUninitialize,
};
use windows::Win32::System::Variant::{VT_I4, VT_INT, VT_UI1, VT_UI2, VT_UI4, VT_UI8, VT_UINT};
use windows::core::{GUID, HSTRING, Interface, PWSTR, w};

use super::driver::{Begun, Driver, Transfer, from_hresult, known_total, piece, usb_ids};
use super::relay::{Cancel, Relay};
use crate::codes::response;
use crate::maker::Maker;
use crate::transport::Response;
use crate::wire::{MAX_PARAMS, Params};
use crate::{Error, Result};

/// `SECURITY_IMPERSONATION`, which Microsoft's sample opens a device
/// with: the driver acts as the user, and not as itself.
const IMPERSONATION: u32 = 2 << 16;

/// The most of anything that is listed: devices, or operations.
const LISTED: u32 = 4096;

fn failed(e: windows::core::Error) -> Error {
    from_hresult(e.code().0 as u32)
}

/// This thread's place in the MTA, given up when dropped.
struct Apartment(PhantomData<*const ()>);

impl Apartment {
    fn enter() -> Result<Apartment> {
        // SAFETY: no pointer is passed, and each success is undone once,
        // on this thread: the type cannot leave it.
        unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }
            .ok()
            .map_err(failed)?;
        Ok(Apartment(PhantomData))
    }
}

impl Drop for Apartment {
    fn drop(&mut self) {
        // SAFETY: undoes the one success of `enter`, on its thread.
        unsafe { CoUninitialize() }
    }
}

fn create<T: Interface>(class: &GUID) -> Result<T> {
    // SAFETY: called only by threads in the MTA.
    unsafe { CoCreateInstance(class, None, CLSCTX_INPROC_SERVER) }.map_err(failed)
}

/// A device Windows' driver holds, not yet opened.
pub struct Device {
    /// What Windows calls it. **It can hold the serial number**, so it
    /// is not to be shown, and this type has no `Debug`.
    path: HSTRING,
    vendor: u16,
    product: u16,
    name: String,
    maker: String,
}

/// Every USB device that Windows offers through WPD: cameras, and phones
/// and players too. None is opened.
pub fn devices() -> Result<Vec<Device>> {
    let work = || -> Result<Vec<Device>> {
        let _apartment = Apartment::enter()?;
        list()
    };
    // A thread of our own, for the caller's may be in another apartment.
    thread::scope(|s| s.spawn(work).join()).unwrap_or(Err(Error::Disconnected))
}

fn list() -> Result<Vec<Device>> {
    let manager: IPortableDeviceManager = create(&PortableDeviceManager)?;
    let mut count = 0;
    // SAFETY: a null list asks for the count alone.
    unsafe {
        manager.RefreshDeviceList().map_err(failed)?;
        manager
            .GetDevices(ptr::null_mut(), &mut count)
            .map_err(failed)?;
    }
    let mut paths = vec![PWSTR::null(); count.min(LISTED) as usize];
    count = paths.len() as u32;
    if paths.is_empty() {
        return Ok(Vec::new());
    }
    // SAFETY: the list has room for `count`, and the call sets how many
    // it wrote. Each is ours to free, which `take_text` does.
    let paths: Vec<HSTRING> = unsafe {
        manager
            .GetDevices(paths.as_mut_ptr(), &mut count)
            .map_err(failed)?;
        paths
            .into_iter()
            .take(count as usize)
            .map(|path| take_text(path))
            .collect()
    };
    Ok(paths
        .into_iter()
        .filter_map(|path| {
            let (vendor, product) = usb_ids(&path.to_string_lossy())?;
            // A phone's name can be its owner's, so only a camera's is
            // asked for, and never the "friendly" one, which can be set.
            let known = Maker::of_usb(vendor).is_some();
            let about = |ask: &dyn Fn(PWSTR, *mut u32) -> windows::core::Result<()>| {
                if known { text_of(ask) } else { String::new() }
            };
            // SAFETY: `text_of` passes a buffer and its true length.
            let name = about(&|to, n| unsafe { manager.GetDeviceDescription(&path, to, n) });
            let maker = about(&|to, n| unsafe { manager.GetDeviceManufacturer(&path, to, n) });
            Some(Device {
                path,
                vendor,
                product,
                name,
                maker,
            })
        })
        .collect())
}

/// A text of the manager's, which is asked for its length and then for
/// itself. Empty where there is none.
fn text_of(ask: &dyn Fn(PWSTR, *mut u32) -> windows::core::Result<()>) -> String {
    let mut length = 0;
    // The length may come with an error that says the buffer is short.
    let _ = ask(PWSTR::null(), &mut length);
    let mut text = vec![0u16; length.min(LISTED) as usize];
    length = text.len() as u32;
    if text.is_empty() || ask(PWSTR(text.as_mut_ptr()), &mut length).is_err() {
        return String::new();
    }
    let end = text.iter().position(|&u| u == 0).unwrap_or(text.len());
    String::from_utf16_lossy(&text[..end])
}

/// Copy a text COM made for us, and free it.
///
/// # Safety
///
/// `text` is null, or a text that ends in a zero, from COM's allocator,
/// and is not used again.
unsafe fn take_text(text: PWSTR) -> HSTRING {
    if text.is_null() {
        return HSTRING::new();
    }
    // SAFETY: as the caller promises.
    unsafe {
        let copy = HSTRING::from_wide(text.as_wide());
        CoTaskMemFree(Some(text.0.cast()));
        copy
    }
}

impl Device {
    pub fn vendor_id(&self) -> u16 {
        self.vendor
    }

    pub fn product_id(&self) -> u16 {
        self.product
    }

    /// What Windows calls a device of this kind.
    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn maker(&self) -> &str {
        &self.maker
    }

    /// Open the device, to read and to write, and shared: Explorer may
    /// have it open too.
    pub fn open(&self) -> Result<Relay> {
        let path = self.path.clone();
        Relay::start(move || Camera::open(path))
    }
}

/// The open device, where another thread can reach it to cancel. Empty
/// when there is none.
#[derive(Clone, Default)]
struct Shared(Arc<Mutex<Option<Free>>>);

/// A device that may be used from any thread.
struct Free(IPortableDevice);

// SAFETY: it is made as `PortableDeviceFTM`, whose objects Microsoft
// documents as callable from any thread, and every thread we call it on
// is in the MTA.
unsafe impl Send for Free {}

impl Shared {
    fn set(&self, device: Option<IPortableDevice>) {
        let mut held = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        *held = device.map(Free);
    }

    /// Cancel what is under way. On a thread of its own, for it may
    /// block, and the caller's may be in another apartment.
    fn cancel(&self) {
        let shared = self.clone();
        let work = move || {
            let Ok(_apartment) = Apartment::enter() else {
                return;
            };
            // Held through the call, so that the device is not let go
            // under it.
            let held = shared.0.lock().unwrap_or_else(PoisonError::into_inner);
            if let Some(Free(device)) = held.as_ref()
                // SAFETY: the device is alive for as long as it is held.
                && let Err(e) = unsafe { device.Cancel() }
            {
                log::warn!("not canceled: {:#010x}", e.code().0);
            }
        };
        if let Err(e) = thread::Builder::new().spawn(work) {
            log::warn!("not canceled: {:?}", e.kind());
        }
    }
}

/// An open camera, on the relay's thread.
struct Camera {
    device: IPortableDevice,
    shared: Shared,
    path: HSTRING,
    /// The last field, and so the last to go.
    _apartment: Apartment,
}

impl Camera {
    fn open(path: HSTRING) -> Result<(Camera, Cancel)> {
        let apartment = Apartment::enter()?;
        let device = open(&path)?;
        let shared = Shared::default();
        shared.set(Some(device.clone()));
        let cancel = shared.clone();
        let camera = Camera {
            device,
            shared,
            path,
            _apartment: apartment,
        };
        Ok((camera, Box::new(move || cancel.cancel())))
    }

    fn close(&self) {
        self.shared.set(None);
        // SAFETY: a plain call on a live interface.
        if let Err(e) = unsafe { self.device.Close() } {
            log::info!("the camera was not closed: {:#010x}", e.code().0);
        }
    }

    fn send(&self, request: &IPortableDeviceValues) -> Result<IPortableDeviceValues> {
        // SAFETY: both are live interfaces, and no flag is defined.
        unsafe { self.device.SendCommand(0, request) }.map_err(failed)
    }

    /// Send a command that begins an operation.
    fn begin(
        &self,
        command: &PROPERTYKEY,
        operation: u16,
        params: &Params,
        size: Option<u64>,
    ) -> Result<IPortableDeviceValues> {
        let request = request(command)?;
        let list: IPortableDevicePropVariantCollection =
            create(&PortableDevicePropVariantCollection)?;
        // SAFETY: live interfaces, and values that outlive each call,
        // which copies them.
        unsafe {
            for &param in params.as_slice() {
                // As VT_UI4, in Microsoft's sample.
                list.Add(&PROPVARIANT::from(param)).map_err(failed)?;
            }
            request
                .SetUnsignedIntegerValue(&WPD_PROPERTY_MTP_EXT_OPERATION_CODE, operation.into())
                .map_err(failed)?;
            request
                .SetIPortableDevicePropVariantCollectionValue(
                    &WPD_PROPERTY_MTP_EXT_OPERATION_PARAMS,
                    &list,
                )
                .map_err(failed)?;
            if let Some(size) = size {
                request
                    .SetUnsignedLargeIntegerValue(
                        &WPD_PROPERTY_MTP_EXT_TRANSFER_TOTAL_DATA_SIZE,
                        size,
                    )
                    .map_err(failed)?;
            }
        }
        self.send(&request)
    }

    fn begun(&self, results: &IPortableDeviceValues) -> Result<Begun<HSTRING>> {
        // SAFETY: a live interface, and the text is ours to free.
        let context = unsafe {
            results
                .GetStringValue(&WPD_PROPERTY_MTP_EXT_TRANSFER_CONTEXT)
                .map(|text| take_text(text))
        };
        let context = context.ok().filter(|context| !context.is_empty());
        match (status(results), context) {
            (Ok(()), Some(context)) => Ok(Begun::Open(Transfer {
                context,
                total: known_total(number(
                    results,
                    &WPD_PROPERTY_MTP_EXT_TRANSFER_TOTAL_DATA_SIZE,
                )),
                piece: piece(number(
                    results,
                    &WPD_PROPERTY_MTP_EXT_OPTIMAL_TRANSFER_BUFFER_SIZE,
                )),
            })),
            (_, None) => answer(results).map(Begun::Answered),
            (Err(error), Some(context)) => Ok(Begun::Failed { context, error }),
        }
    }

    /// A request about a transfer that was begun.
    fn within(&self, command: &PROPERTYKEY, context: &HSTRING) -> Result<IPortableDeviceValues> {
        let request = request(command)?;
        // SAFETY: a live interface, and a text that outlives the call.
        unsafe { request.SetStringValue(&WPD_PROPERTY_MTP_EXT_TRANSFER_CONTEXT, context) }
            .map_err(failed)?;
        Ok(request)
    }
}

impl Drop for Camera {
    fn drop(&mut self) {
        self.close();
    }
}

fn open(path: &HSTRING) -> Result<IPortableDevice> {
    let client: IPortableDeviceValues = create(&PortableDeviceValues)?;
    let device: IPortableDevice = create(&PortableDeviceFTM)?;
    // SAFETY: live interfaces, and texts that outlive each call. What
    // access we want is left unsaid, which is to read and to write.
    unsafe {
        client
            .SetStringValue(&WPD_CLIENT_NAME, w!("greycard"))
            .map_err(failed)?;
        for (key, value) in [
            (&WPD_CLIENT_MAJOR_VERSION, 1),
            (&WPD_CLIENT_MINOR_VERSION, 0),
            (&WPD_CLIENT_REVISION, 0),
            (&WPD_CLIENT_SECURITY_QUALITY_OF_SERVICE, IMPERSONATION),
        ] {
            client.SetUnsignedIntegerValue(key, value).map_err(failed)?;
        }
        device.Open(path, &client).map_err(failed)?;
    }
    Ok(device)
}

/// A request with a command's name on it.
fn request(command: &PROPERTYKEY) -> Result<IPortableDeviceValues> {
    let request: IPortableDeviceValues = create(&PortableDeviceValues)?;
    // SAFETY: a live interface, and keys that outlive the calls.
    unsafe {
        request
            .SetGuidValue(&WPD_PROPERTY_COMMON_COMMAND_CATEGORY, &command.fmtid)
            .map_err(failed)?;
        request
            .SetUnsignedIntegerValue(&WPD_PROPERTY_COMMON_COMMAND_ID, command.pid)
            .map_err(failed)?;
    }
    Ok(request)
}

/// Whether the driver did as it was asked.
fn status(results: &IPortableDeviceValues) -> Result<()> {
    // SAFETY: a live interface.
    unsafe { results.GetErrorValue(&WPD_PROPERTY_COMMON_HRESULT) }
        .map_err(failed)?
        .ok()
        .map_err(failed)
}

/// The camera's answer. One that refuses can come with a failure of the
/// driver's, and then it is the answer that counts.
fn answer(results: &IPortableDeviceValues) -> Result<Response> {
    let code = number(results, &WPD_PROPERTY_MTP_EXT_RESPONSE_CODE)
        .and_then(|code| u16::try_from(code).ok())
        .filter(|&code| code != 0);
    let status = status(results);
    match code {
        Some(code) if code != response::OK || status.is_ok() => Ok(Response {
            code,
            params: Params::first_of(&numbers(
                results,
                &WPD_PROPERTY_MTP_EXT_RESPONSE_PARAMS,
                MAX_PARAMS as u32,
            )),
        }),
        _ => Err(status.err().unwrap_or(Error::Malformed("response"))),
    }
}

/// A number, however wide the driver made it.
fn number(values: &IPortableDeviceValues, key: &PROPERTYKEY) -> Option<u64> {
    // SAFETY: a live interface. The value is ours and frees itself.
    unsafe { values.GetValue(key) }
        .ok()
        .and_then(|value| as_number(&value))
}

fn as_number(value: &PROPVARIANT) -> Option<u64> {
    // SAFETY: every PROPVARIANT begins with its type, and only the
    // member that the type names is read.
    unsafe {
        let value = &value.Anonymous.Anonymous;
        let number = &value.Anonymous;
        Some(match value.vt {
            VT_UI1 => number.bVal.into(),
            VT_UI2 => number.uiVal.into(),
            VT_UI4 | VT_UINT => number.ulVal.into(),
            VT_I4 | VT_INT => (number.lVal as u32).into(),
            VT_UI8 => number.uhVal,
            _ => return None,
        })
    }
}

/// A list of numbers, `most` of them. None where there is no list.
fn numbers(values: &IPortableDeviceValues, key: &PROPERTYKEY, most: u32) -> Vec<u32> {
    let read = || -> windows::core::Result<Vec<u32>> {
        let mut count = 0u32;
        let mut out = Vec::new();
        // SAFETY: live interfaces. Both calls write through the pointer
        // they are given, though the crate has it as `*const`, so each is
        // made from a `&mut`.
        unsafe {
            let list = values.GetIPortableDevicePropVariantCollectionValue(key)?;
            list.GetCount(&raw mut count)?;
            for at in 0..count.min(most) {
                let mut value = PROPVARIANT::default();
                list.GetAt(at, &raw mut value)?;
                // One that is no number keeps its place.
                out.push(as_number(&value).unwrap_or(0) as u32);
            }
        }
        Ok(out)
    };
    read().unwrap_or_default()
}

impl Driver for Camera {
    type Context = HSTRING;

    fn plain(&mut self, operation: u16, params: &Params) -> Result<Response> {
        let command = &WPD_COMMAND_MTP_EXT_EXECUTE_COMMAND_WITHOUT_DATA_PHASE;
        answer(&self.begin(command, operation, params, None)?)
    }

    fn begin_read(&mut self, operation: u16, params: &Params) -> Result<Begun<HSTRING>> {
        let command = &WPD_COMMAND_MTP_EXT_EXECUTE_COMMAND_WITH_DATA_TO_READ;
        let results = self.begin(command, operation, params, None)?;
        self.begun(&results)
    }

    fn begin_write(
        &mut self,
        operation: u16,
        params: &Params,
        size: u64,
    ) -> Result<Begun<HSTRING>> {
        let command = &WPD_COMMAND_MTP_EXT_EXECUTE_COMMAND_WITH_DATA_TO_WRITE;
        let results = self.begin(command, operation, params, Some(size))?;
        self.begun(&results)
    }

    fn read(&mut self, context: &HSTRING, want: usize) -> Result<Vec<u8>> {
        let request = self.within(&WPD_COMMAND_MTP_EXT_READ_DATA, context)?;
        // SAFETY: a live interface, and a buffer that outlives the call,
        // which copies it. The driver wants one of the size it is to
        // fill.
        unsafe {
            request
                .SetUnsignedIntegerValue(
                    &WPD_PROPERTY_MTP_EXT_TRANSFER_NUM_BYTES_TO_READ,
                    want as u32,
                )
                .map_err(failed)?;
            request
                .SetBufferValue(&WPD_PROPERTY_MTP_EXT_TRANSFER_DATA, &vec![0; want])
                .map_err(failed)?;
        }
        let results = self.send(&request)?;
        status(&results)?;
        let read = number(&results, &WPD_PROPERTY_MTP_EXT_TRANSFER_NUM_BYTES_READ);
        // With nothing read there may be no buffer at all.
        if read == Some(0) {
            return Ok(Vec::new());
        }
        let mut data = take_buffer(&results)?;
        // The buffer may come back whole, with less in it.
        if let Some(read) = read {
            data.truncate(usize::try_from(read).unwrap_or(usize::MAX));
        }
        Ok(data)
    }

    fn write(&mut self, context: &HSTRING, data: &[u8]) -> Result<usize> {
        let request = self.within(&WPD_COMMAND_MTP_EXT_WRITE_DATA, context)?;
        // SAFETY: as in `read`.
        unsafe {
            request
                .SetUnsignedIntegerValue(
                    &WPD_PROPERTY_MTP_EXT_TRANSFER_NUM_BYTES_TO_WRITE,
                    data.len() as u32,
                )
                .map_err(failed)?;
            request
                .SetBufferValue(&WPD_PROPERTY_MTP_EXT_TRANSFER_DATA, data)
                .map_err(failed)?;
        }
        let results = self.send(&request)?;
        status(&results)?;
        let taken = number(&results, &WPD_PROPERTY_MTP_EXT_TRANSFER_NUM_BYTES_WRITTEN);
        // Where it does not say, it took what it was given.
        Ok(taken.map_or(data.len(), |n| usize::try_from(n).unwrap_or(usize::MAX)))
    }

    fn end(&mut self, context: &HSTRING) -> Result<Response> {
        let request = self.within(&WPD_COMMAND_MTP_EXT_END_DATA_TRANSFER, context)?;
        answer(&self.send(&request)?)
    }

    fn listed(&mut self) -> Result<Vec<u16>> {
        let results = self.send(&request(&WPD_COMMAND_MTP_EXT_GET_SUPPORTED_VENDOR_OPCODES)?)?;
        status(&results)?;
        let key = &WPD_PROPERTY_MTP_EXT_VENDOR_OPERATION_CODES;
        Ok(numbers(&results, key, LISTED)
            .into_iter()
            .filter_map(|code| u16::try_from(code).ok())
            .filter(|&code| code != 0)
            .collect())
    }

    fn reopen(&mut self) -> Result<()> {
        self.close();
        self.device = open(&self.path)?;
        self.shared.set(Some(self.device.clone()));
        Ok(())
    }
}

/// The bytes a read brought.
fn take_buffer(results: &IPortableDeviceValues) -> Result<Vec<u8>> {
    let (mut at, mut length) = (ptr::null_mut::<u8>(), 0);
    // SAFETY: the call sets both or fails. The buffer is `length` bytes
    // from COM's allocator and ours to free, once.
    unsafe {
        results
            .GetBufferValue(&WPD_PROPERTY_MTP_EXT_TRANSFER_DATA, &mut at, &mut length)
            .map_err(failed)?;
        if at.is_null() {
            return Ok(Vec::new());
        }
        let data = std::slice::from_raw_parts(at, length as usize).to_vec();
        CoTaskMemFree(Some(at.cast()));
        Ok(data)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_number_is_read_at_the_width_it_has() {
        assert_eq!(as_number(&PROPVARIANT::from(0x2001u16)), Some(0x2001));
        assert_eq!(as_number(&PROPVARIANT::from(u32::MAX)), Some(0xFFFF_FFFF));
        assert_eq!(as_number(&PROPVARIANT::from(5u64 << 32)), Some(5 << 32));
        assert_eq!(as_number(&PROPVARIANT::from(-1i32)), Some(0xFFFF_FFFF));
        assert_eq!(as_number(&PROPVARIANT::from("9")), None);
        assert_eq!(as_number(&PROPVARIANT::default()), None);
    }
}
