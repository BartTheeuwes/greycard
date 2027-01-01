//! The standard's datasets.

use crate::layout::{self, Count, Layout};
use crate::wire::Reader;
use crate::{Error, Result};

/// What a camera says of itself, and all it can do.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DeviceInfo {
    /// The standard's version, in hundredths.
    pub standard: u16,
    pub vendor_extension: u32,
    pub vendor_extension_version: u16,
    pub vendor_extension_desc: String,
    pub functional_mode: u16,
    pub operations: Vec<u16>,
    pub events: Vec<u16>,
    pub properties: Vec<u16>,
    pub capture_formats: Vec<u16>,
    pub image_formats: Vec<u16>,
    pub manufacturer: String,
    pub model: String,
    pub version: String,
    /// The body's own serial number: the owner's to share, so nothing
    /// here logs it.
    pub serial: String,
    /// How it was written, or none where it was read by the standard's
    /// layout and does not look like it: its texts may then be
    /// anything, the serial number too.
    pub layout: Option<Layout>,
}

impl DeviceInfo {
    /// Read the camera's own, or the one Windows may put in its place.
    pub fn read(data: &[u8]) -> Result<DeviceInfo> {
        let layout = Layout::of(data);
        let written = layout.unwrap_or(Layout::STANDARD);
        let mut r = Reader::new(data, "device info");
        let mut info = DeviceInfo {
            standard: r.u16()?,
            vendor_extension: r.u32()?,
            vendor_extension_version: r.u16()?,
            vendor_extension_desc: written.vendor.read(&mut r)?,
            functional_mode: match written.mode {
                1 => r.u8()?.into(),
                _ => r.u16()?,
            },
            operations: r.u16s()?,
            events: r.u16s()?,
            properties: r.u16s()?,
            capture_formats: r.u16s()?,
            image_formats: r.u16s()?,
            layout,
            ..DeviceInfo::default()
        };
        // Some cameras leave the last strings out.
        for field in [
            &mut info.manufacturer,
            &mut info.model,
            &mut info.version,
            &mut info.serial,
        ] {
            let Ok(text) = written.texts.read(&mut r) else {
                break;
            };
            *field = text;
        }
        Ok(info)
    }

    pub fn does(&self, operation: u16) -> bool {
        self.operations.contains(&operation)
    }
}

/// What a camera says of one object.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ObjectInfo {
    pub storage: u32,
    pub format: u16,
    pub protection: u16,
    /// In bytes; `u32::MAX` when it is past 4 GB.
    pub size: u32,
    pub width: u32,
    pub height: u32,
    pub parent: u32,
    /// The camera's own text: not a path until it is checked.
    pub name: String,
    /// `YYYYMMDDThhmmss`, as the camera wrote it.
    pub captured: String,
}

impl ObjectInfo {
    /// The size, where it is one: zero says nothing, and `u32::MAX`
    /// only that the object is past 4 GB.
    pub fn known_size(&self) -> Result<u64> {
        match self.size {
            0 | u32::MAX => Err(Error::NoSize),
            size => Ok(u64::from(size)),
        }
    }

    /// Read the camera's own, or the one Windows may put in its place.
    pub fn read(data: &[u8]) -> Result<ObjectInfo> {
        let texts = layout::of_object_info(data).unwrap_or(Count::STANDARD);
        let mut r = Reader::new(data, "object info");
        let storage = r.u32()?;
        let format = r.u16()?;
        let protection = r.u16()?;
        let size = r.u32()?;
        // The thumbnail: format, size, width, and height.
        r.bytes(14)?;
        let width = r.u32()?;
        let height = r.u32()?;
        let _depth = r.u32()?;
        let parent = r.u32()?;
        // The association's type and description, and the sequence number.
        r.bytes(10)?;
        Ok(ObjectInfo {
            storage,
            format,
            protection,
            size,
            width,
            height,
            parent,
            name: texts.read(&mut r).unwrap_or_default(),
            captured: texts.read(&mut r).unwrap_or_default(),
        })
    }
}

#[cfg(test)]
pub(crate) mod fixtures {
    use crate::wire::build;

    /// A device info, written field by field from the standard.
    pub fn device_info(vendor: u32, desc: &str, maker: &str, model: &str, ops: &[u16]) -> Vec<u8> {
        let mut out = 100u16.to_le_bytes().to_vec();
        out.extend(vendor.to_le_bytes());
        out.extend(100u16.to_le_bytes());
        out.extend(build::string(desc));
        out.extend(0u16.to_le_bytes());
        out.extend(build::u16s(ops));
        out.extend(build::u16s(&[0x4002, 0xC101]));
        out.extend(build::u16s(&[]));
        out.extend(build::u16s(&[]));
        out.extend(build::u16s(&[0x3801]));
        for s in [maker, model, "1.0", "0123"] {
            out.extend(build::string(s));
        }
        out
    }

    pub fn object_info(format: u16, size: u32, name: &str) -> Vec<u8> {
        let mut out = 0x0001_0001u32.to_le_bytes().to_vec();
        out.extend(format.to_le_bytes());
        out.extend(0u16.to_le_bytes());
        out.extend(size.to_le_bytes());
        out.extend([0; 14]);
        out.extend(build::words(&[6000, 4000, 24, 0x9000_0000]));
        out.extend([0; 10]);
        out.extend(build::string(name));
        out.extend(build::string("20261223T101500"));
        out.extend(build::string(""));
        out.extend(build::string(""));
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout::fixtures as windows;
    use crate::wire::noise::feed;

    #[test]
    fn a_device_info_is_read() {
        let bytes = fixtures::device_info(0xB, "", "Canon.Inc", "A Model", &[0x1001, 0x9114]);
        let info = DeviceInfo::read(&bytes).unwrap();
        assert_eq!(info.vendor_extension, 0xB);
        assert_eq!(info.manufacturer, "Canon.Inc");
        assert_eq!(info.model, "A Model");
        assert_eq!(info.serial, "0123");
        assert_eq!(info.image_formats, [0x3801]);
        assert!(info.does(0x9114) && !info.does(0x9116));
    }

    #[test]
    fn a_device_info_without_its_last_strings_is_still_read() {
        let bytes = fixtures::device_info(0xB, "", "Canon.Inc", "A Model", &[0x1001]);
        let info = DeviceInfo::read(&bytes[..bytes.len() - 12]).unwrap();
        assert_eq!(info.model, "A Model");
        assert_eq!(info.serial, "");
    }

    #[test]
    fn an_object_info_is_read() {
        let bytes = fixtures::object_info(0xB108, 30_000_000, "IMG_0001.CR3");
        let info = ObjectInfo::read(&bytes).unwrap();
        assert_eq!(info.format, 0xB108);
        assert_eq!(info.size, 30_000_000);
        assert_eq!((info.width, info.height), (6000, 4000));
        assert_eq!(info.parent, 0x9000_0000);
        assert_eq!(info.name, "IMG_0001.CR3");
        assert_eq!(info.captured, "20261223T101500");
        assert!(ObjectInfo::read(&bytes[..51]).is_err());
    }

    #[test]
    fn a_device_info_of_the_systems_own_layout_is_read() {
        let ops = [0x1001, 0x1002, 0x9115];
        for layout in windows::others() {
            let desc = "microsoft.com: 1.0; example.com: 2.0;";
            let texts = ["Maker", "A Model", "1.0", "0123"];
            let bytes = windows::device_info(layout, desc, &ops, texts);
            let info = DeviceInfo::read(&bytes).unwrap();
            assert_eq!(info.layout, Some(layout));
            assert_eq!(info.vendor_extension, 6);
            assert_eq!(info.vendor_extension_desc, desc);
            assert_eq!(info.operations, ops);
            assert_eq!(info.properties, [0x5001]);
            assert_eq!(info.image_formats, [0x3801]);
            assert_eq!(info.model, "A Model");
            assert_eq!(info.serial, "0123");
        }
    }

    #[test]
    fn an_object_info_with_texts_counted_another_way_is_read() {
        for count in windows::other_counts() {
            let mut bytes = fixtures::object_info(0xB108, 9, "");
            bytes.truncate(layout::OBJECT_NUMBERS);
            for text in ["A_0001.CR3", "20261223T101500", "", ""] {
                bytes.extend(windows::text(count, text));
            }
            let info = ObjectInfo::read(&bytes).unwrap();
            assert_eq!(info.name, "A_0001.CR3", "{count:?}");
            assert_eq!(info.captured, "20261223T101500", "{count:?}");
            assert_eq!((info.size, info.width), (9, 6000));
        }
    }

    #[test]
    fn a_cut_dataset_of_any_layout_is_no_panic() {
        for layout in windows::others() {
            let texts = ["M", "N", "1", "2"];
            let good = windows::device_info(layout, "a: 1;", &[0x1001, 0x9001], texts);
            for end in 0..good.len() {
                let _ = DeviceInfo::read(&good[..end]);
            }
        }
        let layout = windows::others().next().unwrap();
        let good = windows::device_info(layout, "a: 1;", &[0x1001], ["M", "N", "1", "2"]);
        feed(&good, |bytes| {
            if let Ok(info) = DeviceInfo::read(bytes) {
                assert!(info.operations.len() * 2 <= bytes.len());
            }
        });
        let mut good = fixtures::object_info(0xB108, 9, "");
        good.truncate(layout::OBJECT_NUMBERS);
        for text in ["A.CR3", "20261223T101500", "", ""] {
            good.extend(windows::text(layout.vendor, text));
        }
        feed(&good, |bytes| {
            let _ = ObjectInfo::read(bytes);
        });
    }

    #[test]
    fn spoiled_datasets_are_errors_and_not_panics() {
        let good = fixtures::device_info(6, "fujifilm.co.jp: 1.0;", "M", "N", &[1, 2, 3]);
        feed(&good, |bytes| {
            if let Ok(info) = DeviceInfo::read(bytes) {
                // No list outgrows the bytes it came in.
                let units = info.operations.len() + info.events.len() + info.properties.len();
                assert!(units * 2 <= bytes.len());
            }
        });
        feed(&fixtures::object_info(0xB108, 9, "A.CR3"), |bytes| {
            if let Ok(info) = ObjectInfo::read(bytes) {
                assert!(info.name.chars().count() * 2 <= bytes.len());
            }
        });
    }
}
