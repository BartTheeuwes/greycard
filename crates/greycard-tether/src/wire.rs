//! PTP's bytes: little-endian numbers, strings, arrays, and the USB
//! container, each read with its length checked first.

use crate::{Error, Result};

/// A cursor over a dataset. Every read checks what is left.
#[derive(Clone, Debug)]
pub struct Reader<'a> {
    left: &'a [u8],
    what: &'static str,
}

impl<'a> Reader<'a> {
    /// `what` names the dataset in the error a short one gives.
    pub fn new(data: &'a [u8], what: &'static str) -> Self {
        Reader { left: data, what }
    }

    pub fn left(&self) -> usize {
        self.left.len()
    }

    pub fn malformed(&self) -> Error {
        Error::Malformed(self.what)
    }

    pub fn bytes(&mut self, n: usize) -> Result<&'a [u8]> {
        let (head, rest) = self
            .left
            .split_at_checked(n)
            .ok_or(Error::Malformed(self.what))?;
        self.left = rest;
        Ok(head)
    }

    fn array<const N: usize>(&mut self) -> Result<[u8; N]> {
        let what = self.what;
        self.bytes(N)?
            .try_into()
            .map_err(|_| Error::Malformed(what))
    }

    pub fn u8(&mut self) -> Result<u8> {
        Ok(self.array::<1>()?[0])
    }

    pub fn u16(&mut self) -> Result<u16> {
        self.array().map(u16::from_le_bytes)
    }

    pub fn u32(&mut self) -> Result<u32> {
        self.array().map(u32::from_le_bytes)
    }

    pub fn u64(&mut self) -> Result<u64> {
        self.array().map(u64::from_le_bytes)
    }

    /// A PTP string: a count of UTF-16 units, the ending zero among
    /// them, then the units. A count of zero is the empty string.
    pub fn string(&mut self) -> Result<String> {
        let count = usize::from(self.u8()?);
        self.utf16(count * 2)
    }

    /// `n` bytes of UTF-16, as far as the first zero.
    pub(crate) fn utf16(&mut self, n: usize) -> Result<String> {
        let units: Vec<u16> = self
            .bytes(n)?
            .as_chunks()
            .0
            .iter()
            .map(|&unit| u16::from_le_bytes(unit))
            .take_while(|&u| u != 0)
            .collect();
        Ok(String::from_utf16_lossy(&units))
    }

    /// A count, checked against the bytes left before anything is
    /// reserved for it.
    fn count(&mut self, size: usize) -> Result<usize> {
        let n = self.u32()? as usize;
        match n.checked_mul(size) {
            Some(bytes) if bytes <= self.left.len() => Ok(n),
            _ => Err(self.malformed()),
        }
    }

    pub fn u16s(&mut self) -> Result<Vec<u16>> {
        let n = self.count(2)?;
        (0..n).map(|_| self.u16()).collect()
    }

    pub fn u32s(&mut self) -> Result<Vec<u32>> {
        let n = self.count(4)?;
        (0..n).map(|_| self.u32()).collect()
    }
}

/// A container's kind on USB.
pub mod kind {
    pub const COMMAND: u16 = 1;
    pub const DATA: u16 = 2;
    pub const RESPONSE: u16 = 3;
    pub const EVENT: u16 = 4;
}

/// The bytes before a container's payload.
pub const HEADER: usize = 12;

/// The most parameters an operation or a response carries.
pub const MAX_PARAMS: usize = 5;

/// A container's header.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Header {
    /// The whole container's length, this header with it.
    /// `u32::MAX` is a data phase whose length was not known, or is
    /// past 4 GB: it ends with a short packet.
    pub length: u32,
    pub kind: u16,
    pub code: u16,
    pub transaction: u32,
}

impl Header {
    pub fn read(data: &[u8]) -> Result<Header> {
        let mut r = Reader::new(data, "container");
        let header = Header {
            length: r.u32()?,
            kind: r.u16()?,
            code: r.u16()?,
            transaction: r.u32()?,
        };
        if (header.length as usize) < HEADER {
            return Err(r.malformed());
        }
        Ok(header)
    }

    pub fn write(&self) -> [u8; HEADER] {
        let mut out = [0; HEADER];
        out[0..4].copy_from_slice(&self.length.to_le_bytes());
        out[4..6].copy_from_slice(&self.kind.to_le_bytes());
        out[6..8].copy_from_slice(&self.code.to_le_bytes());
        out[8..12].copy_from_slice(&self.transaction.to_le_bytes());
        out
    }
}

/// Up to five 32-bit parameters.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Params {
    values: [u32; MAX_PARAMS],
    len: u8,
}

impl Params {
    /// The parameters in `data`: whole words, five at most.
    pub fn read(data: &[u8]) -> Params {
        let mut params = Params::default();
        for (slot, word) in params.values.iter_mut().zip(data.as_chunks().0) {
            *slot = u32::from_le_bytes(*word);
            params.len += 1;
        }
        params
    }

    /// The first five of `given`.
    pub fn first_of(given: &[u32]) -> Params {
        let mut params = Params::default();
        for (slot, value) in params.values.iter_mut().zip(given) {
            *slot = *value;
            params.len += 1;
        }
        params
    }

    pub fn as_slice(&self) -> &[u32] {
        &self.values[..usize::from(self.len)]
    }

    /// The parameter at `at`, zero when it was not sent, which the
    /// standard says is the same.
    pub fn get(&self, at: usize) -> u32 {
        self.as_slice().get(at).copied().unwrap_or(0)
    }
}

impl<const N: usize> From<[u32; N]> for Params {
    fn from(given: [u32; N]) -> Params {
        const { assert!(N <= MAX_PARAMS) };
        let mut values = [0; MAX_PARAMS];
        values[..N].copy_from_slice(&given);
        Params {
            values,
            len: N as u8,
        }
    }
}

/// A container whose payload is parameters: a command, and in the tests
/// a response or an event.
pub fn params_container(kind: u16, code: u16, transaction: u32, params: &Params) -> Vec<u8> {
    let params = params.as_slice();
    let header = Header {
        length: (HEADER + params.len() * 4) as u32,
        kind,
        code,
        transaction,
    };
    let mut out = header.write().to_vec();
    for p in params {
        out.extend_from_slice(&p.to_le_bytes());
    }
    out
}

#[cfg(test)]
pub(crate) mod build {
    //! Datasets written by hand, for the tests.

    pub fn string(s: &str) -> Vec<u8> {
        if s.is_empty() {
            return vec![0];
        }
        let units: Vec<u16> = s.encode_utf16().chain([0]).collect();
        let mut out = vec![units.len() as u8];
        out.extend(units.iter().flat_map(|u| u.to_le_bytes()));
        out
    }

    pub fn u16s(values: &[u16]) -> Vec<u8> {
        let mut out = (values.len() as u32).to_le_bytes().to_vec();
        out.extend(values.iter().flat_map(|v| v.to_le_bytes()));
        out
    }

    pub fn u32s(values: &[u32]) -> Vec<u8> {
        let mut out = (values.len() as u32).to_le_bytes().to_vec();
        out.extend(values.iter().flat_map(|v| v.to_le_bytes()));
        out
    }

    /// Words end to end, no count.
    pub fn words(values: &[u32]) -> Vec<u8> {
        values.iter().flat_map(|v| v.to_le_bytes()).collect()
    }
}

#[cfg(test)]
pub(crate) mod noise {
    //! Bytes a hostile or broken camera might send, the same each run.

    pub struct Noise(u64);

    impl Noise {
        pub fn new(seed: u64) -> Noise {
            Noise(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1)
        }

        fn next(&mut self) -> u64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            self.0
        }

        pub fn below(&mut self, n: usize) -> usize {
            (self.next() % n as u64) as usize
        }

        pub fn bytes(&mut self, most: usize) -> Vec<u8> {
            let n = self.below(most + 1);
            (0..n).map(|_| self.next() as u8).collect()
        }

        /// `good` with a few bytes changed, some to the values that
        /// break a length, and at times cut short.
        pub fn spoil(&mut self, good: &[u8]) -> Vec<u8> {
            let mut out = good.to_vec();
            for _ in 0..=self.below(6) {
                let at = self.below(out.len());
                out[at] = match self.below(4) {
                    0 => 0xFF,
                    1 => 0,
                    2 => out[at].wrapping_add(1),
                    _ => self.next() as u8,
                };
            }
            if self.below(3) == 0 {
                out.truncate(self.below(good.len()));
            }
            out
        }
    }

    /// Feed `read` every cut of `good`, `good` spoiled, and noise.
    pub fn feed(good: &[u8], read: impl Fn(&[u8])) {
        for cut in 0..=good.len() {
            read(&good[..cut]);
        }
        let mut noise = Noise::new(good.len() as u64);
        for _ in 0..20_000 {
            read(&noise.spoil(good));
            read(&noise.bytes(120));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_command_is_packed_little_endian() {
        let packed = params_container(kind::COMMAND, 0x1002, 7, &Params::from([1]));
        assert_eq!(
            packed,
            [
                0x10, 0, 0, 0, 0x01, 0, 0x02, 0x10, 0x07, 0, 0, 0, 0x01, 0, 0, 0
            ]
        );
        let header = Header::read(&packed).unwrap();
        assert_eq!((header.length, header.code), (16, 0x1002));
        assert_eq!(Params::read(&packed[HEADER..]).as_slice(), [1]);
    }

    #[test]
    fn a_header_shorter_than_itself_is_refused() {
        assert!(Header::read(&[0; 11]).is_err());
        let mut short = params_container(kind::DATA, 0x1001, 1, &Params::default());
        short[0] = 11;
        assert!(Header::read(&short).is_err());
    }

    #[test]
    fn a_string_ends_at_its_zero() {
        let bytes = [3, b'R', 0, b'6', 0, 0, 0, 9];
        let mut r = Reader::new(&bytes, "test");
        assert_eq!(r.string().unwrap(), "R6");
        assert_eq!(r.left(), 1);
        assert_eq!(Reader::new(&[0], "test").string().unwrap(), "");
        assert!(Reader::new(&[4, b'R', 0], "test").string().is_err());
    }

    #[test]
    fn an_array_longer_than_its_bytes_is_refused() {
        let huge = [0xFF, 0xFF, 0xFF, 0xFF, 1, 0, 0, 0];
        assert!(Reader::new(&huge, "test").u16s().is_err());
        assert!(Reader::new(&huge, "test").u32s().is_err());
        assert_eq!(
            Reader::new(&build::u32s(&[5, 6]), "test").u32s().unwrap(),
            [5, 6]
        );
    }

    #[test]
    fn parameters_past_the_fifth_are_left_out() {
        assert_eq!(Params::read(&[1; 40]).as_slice().len(), MAX_PARAMS);
        assert_eq!(Params::read(&[1, 0, 0]).as_slice(), [0u32; 0]);
        assert_eq!(Params::from([4, 5]).get(4), 0);
        assert_eq!(Params::first_of(&[7, 8]), Params::from([7, 8]));
        assert_eq!(Params::first_of(&[7; 9]), Params::from([7; MAX_PARAMS]));
    }
}
