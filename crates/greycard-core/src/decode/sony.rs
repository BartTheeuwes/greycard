//! The white balance a Sony camera put on the samples of its reduced
//! size raws (the M and S sizes of the ILCE-7M4 generation and later):
//! YCbCr in the file, which rawler converts to RGB and hands out as a
//! linear raw of three samples a pixel, with its as-shot gains set to
//! one because the camera balanced the samples before it encoded them.
//! The gains it read are dropped with that, and without them the
//! develop cannot tell the scene's white: the frame's own (one, one,
//! one) reads through the camera's matrices as a white far below the
//! Planckian locus (near 2300 K on an ILCE-7CM2), the matrices are
//! mixed for that white, and every saturated color is adapted from it.
//!
//! The gains are in the SR2 private directory every ARW carries, as
//! `WB_GRBGLevels` (0x7303) or `WB_RGGBLevels` (0x7313), enciphered
//! with Sony's stream cipher. [`sony_decrypt`] is ported from rawler
//! (`rawler/src/decoders/arw.rs`, `ArwDecoder::sony_decrypt`), LGPL-2.1,
//! copyright Pedro Côrte-Real and Daniel Vogelbacher, itself after
//! `sony_decrypt` in Dave Coffin's dcraw. The directories are read with
//! the style module's IFD reader, which holds every read to the file.

use std::io::Cursor;

use super::style::{Tiff, find, tiff_ifd0, u32_of};

/// `DNGPrivateData`: in an ARW, where the SR2 private directory is.
const TAG_PRIVATE: u16 = 0xc634;
const TAG_SR2_OFFSET: u16 = 0x7200;
const TAG_SR2_LENGTH: u16 = 0x7201;
const TAG_SR2_KEY: u16 = 0x7221;
const TAG_WB_GRBG: u16 = 0x7303;
const TAG_WB_RGGB: u16 = 0x7313;

/// The longest SR2 directory deciphered. A camera's is a few kilobytes;
/// a damaged length is not believed.
const MAX_SR2: u64 = 1 << 20;

/// The camera's white balance gains, red and blue over green (the mean
/// of the two greens), from an ARW's SR2 private directory, as rawler
/// reads them before it drops them. `None` for a file without one, or
/// one whose levels are missing or not positive.
pub(super) fn sr2_gains(file: &[u8]) -> Option<[f32; 3]> {
    let mut tiff = Tiff::new(Cursor::new(file)).ok()?;
    let (ifd0, endian) = tiff_ifd0(&mut tiff).ok()?;
    let private = tiff.bytes(&find(&ifd0, TAG_PRIVATE)?)?;
    let at = u32_of(endian, private.get(..4)?) as u64;
    let fields = tiff.ifd(at, 0, endian).ok()?;
    let offset = u64::try_from(tiff.int(&find(&fields, TAG_SR2_OFFSET)?)?).ok()?;
    let length = u64::try_from(tiff.int(&find(&fields, TAG_SR2_LENGTH)?)?).ok()?;
    let key = tiff.bytes(&find(&fields, TAG_SR2_KEY)?)?;
    let key = u32::from_le_bytes(key.get(..4)?.try_into().ok()?);
    if length > MAX_SR2 || offset.checked_add(length)? > file.len() as u64 {
        return None;
    }
    let plain = sony_decrypt(&file[offset as usize..(offset + length) as usize], key);
    // Its values are placed by their offsets in the file: one out of
    // line is read from the deciphered bytes at that offset less the
    // directory's own.
    let mut sr2 = Tiff::new(Cursor::new(plain.as_slice())).ok()?;
    let fields = sr2.ifd(0, 0, endian).ok()?;
    let levels = |tag: u16, sr2: &mut Tiff<Cursor<&[u8]>>| -> Option<Vec<f32>> {
        let mut f = find(&fields, tag)?;
        if !matches!(f.typ, 3 | 8) || f.count != 4 {
            return None;
        }
        f.at = f.at.checked_sub(offset)?;
        let v: Vec<f32> = sr2.ints(&f)?.into_iter().map(|v| v as f32).collect();
        v.iter().all(|&v| v > 0.0).then_some(v)
    };
    let [r, g1, g2, b] = match levels(TAG_WB_GRBG, &mut sr2) {
        Some(v) => [v[1], v[0], v[3], v[2]],
        None => {
            let v = levels(TAG_WB_RGGB, &mut sr2)?;
            [v[0], v[1], v[2], v[3]]
        }
    };
    let g = (g1 + g2) / 2.0;
    Some([r / g, 1.0, b / g])
}

/// Sony's cipher of the SR2 directory, which is its own inverse: the
/// data, a little-endian word at a time, exclusive-or a stream that
/// `key` seeds. A tail short of a word is dropped, as rawler drops it.
fn sony_decrypt(data: &[u8], key: u32) -> Vec<u8> {
    let mut pad = [0u32; 128];
    let mut mkey = key;
    for p in pad.iter_mut().take(4) {
        mkey = mkey.wrapping_mul(48828125).wrapping_add(1);
        *p = mkey;
    }
    pad[3] = (pad[3] << 1) | ((pad[0] ^ pad[2]) >> 31);
    for p in 4..127 {
        pad[p] = ((pad[p - 4] ^ pad[p - 2]) << 1) | ((pad[p - 3] ^ pad[p - 1]) >> 31);
    }
    for p in pad.iter_mut().take(127) {
        *p = u32::from_be(*p);
    }
    let words = data.as_chunks::<4>().0;
    let mut out = Vec::with_capacity(words.len() * 4);
    for (i, word) in words.iter().enumerate() {
        let p = i + 127;
        pad[p & 127] = pad[(p + 1) & 127] ^ pad[(p + 1 + 64) & 127];
        out.extend((u32::from_le_bytes(*word) ^ pad[p & 127]).to_le_bytes());
    }
    out
}

/// What [`sr2_gains`] reads, laid out as an ARW lays it out: a
/// little-endian TIFF whose IFD0 has `DNGPrivateData`, a private
/// directory naming the SR2 directory's place, length and key, and the
/// SR2 directory enciphered, its one entry `tag`'s four levels kept out
/// of line at their offset in the file.
#[cfg(test)]
pub(super) fn an_arw_with_levels(tag: u16, levels: [u16; 4]) -> Vec<u8> {
    let entry = |tag: u16, typ: u16, count: u32, value: u32| -> Vec<u8> {
        [
            &tag.to_le_bytes()[..],
            &typ.to_le_bytes(),
            &count.to_le_bytes(),
            &value.to_le_bytes(),
        ]
        .concat()
    };
    let ifd = |entries: &[Vec<u8>]| -> Vec<u8> {
        let mut b = (entries.len() as u16).to_le_bytes().to_vec();
        entries.iter().for_each(|e| b.extend(e));
        b.extend(0u32.to_le_bytes());
        b
    };
    let key: u32 = 0x1234_5678;
    // Header, IFD0 at 8 (one entry, 18 bytes), the private directory at
    // 26 (three entries, 42 bytes), padding to 72, the SR2 at 72.
    let (private_at, sr2_at) = (26u32, 72u32);
    let mut file = b"II*\0".to_vec();
    file.extend(8u32.to_le_bytes());
    file.extend(ifd(&[entry(TAG_PRIVATE, 1, 4, private_at)]));
    let mut sr2 = ifd(&[entry(tag, 3, 4, sr2_at + 18)]);
    levels.iter().for_each(|l| sr2.extend(l.to_le_bytes()));
    sr2.resize(sr2.len().next_multiple_of(4), 0);
    file.extend(ifd(&[
        entry(TAG_SR2_OFFSET, 4, 1, sr2_at),
        entry(TAG_SR2_LENGTH, 4, 1, sr2.len() as u32),
        entry(TAG_SR2_KEY, 7, 4, key),
    ]));
    file.resize(sr2_at as usize, 0);
    file.extend(sony_decrypt(&sr2, key));
    file
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The gains come out of the enciphered directory in either order
    /// Sony writes them, red and blue over the greens' mean.
    #[test]
    fn the_gains_are_read_from_the_sr2_directory() {
        let rggb = an_arw_with_levels(TAG_WB_RGGB, [2480, 1024, 1024, 1736]);
        let [r, g, b] = sr2_gains(&rggb).unwrap();
        assert_eq!(g, 1.0);
        assert!((r - 2480.0 / 1024.0).abs() < 1e-6, "{r}");
        assert!((b - 1736.0 / 1024.0).abs() < 1e-6, "{b}");

        let grbg = an_arw_with_levels(TAG_WB_GRBG, [1000, 2000, 1500, 1040]);
        let [r, g, b] = sr2_gains(&grbg).unwrap();
        assert_eq!(g, 1.0);
        assert!((r - 2000.0 / 1020.0).abs() < 1e-6, "{r}");
        assert!((b - 1500.0 / 1020.0).abs() < 1e-6, "{b}");
    }

    /// The cipher is its own inverse, and does encipher.
    #[test]
    fn the_cipher_undoes_itself() {
        let data: Vec<u8> = (0..64u8).collect();
        let once = sony_decrypt(&data, 7);
        assert_ne!(once, data);
        assert_eq!(sony_decrypt(&once, 7), data);
    }

    /// A file with no SR2 directory, a cut one, or levels of zero gives
    /// no gains, and no panic.
    #[test]
    fn a_file_without_good_levels_gives_none() {
        assert_eq!(sr2_gains(b"II*\0\x08\0\0\0\0\0\0\0\0\0"), None);
        assert_eq!(sr2_gains(&[]), None);
        let whole = an_arw_with_levels(TAG_WB_RGGB, [2480, 1024, 1024, 1736]);
        assert_eq!(sr2_gains(&whole[..whole.len() - 8]), None);
        assert_eq!(
            sr2_gains(&an_arw_with_levels(TAG_WB_RGGB, [0, 1024, 1024, 1736])),
            None
        );
        assert_eq!(sr2_gains(&an_arw_with_levels(0x7000, [1; 4])), None);
    }
}
