//! Fills kept on disk: the file's format and version, the slot
//! and its bases, the window's print and how prints compare, the
//! sweep of stale fills, and the reduced develop's reader.

use super::*;

impl Ai {
    /// The patch's fill read from its slot on disk into memory, if it
    /// is there as the patch is now and its print is `print`'s within
    /// [`PRINT_TOLERANCE`].
    pub(super) fn fill_from_disk(
        &mut self,
        patch: &Patch,
        region: &Region,
        size: (usize, usize),
        window: Window,
        print: &[[u16; 3]],
    ) -> bool {
        let Some(path) = self.fill_path(patch, region, size, window) else {
            return false;
        };
        if let Some(root) = path.parent() {
            sweep_stale_fills(root);
        }
        self.let_go_of_earlier(patch, region, size, window);
        let dims = (region.width, region.height);
        let read = read_slot(&path, size, window, dims, |stored| {
            prints_agree(stored, print, PRINT_TOLERANCE, Compare::Every)
        });
        let Some(((engine, lesser), stored, data)) = read else {
            return false;
        };
        let hidden = self.hidden_key(window, size);
        let made = (patch.clone(), window, hidden, stored, engine, lesser, data);
        // LaMa's fill of a removal past the remove's old size cap: the
        // remove makes it where it can hold it here, and its fill takes
        // the slot; LaMa's is shown meanwhile ([`Ai::stand_in`]), and
        // served if the card is short of the remove when asked.
        if engine == Engine::Lama && self.remove_runs_here(patch, window) {
            tracing::info!(
                "fill {}: the fill cache's was LaMa's, made past the remove's old size cap; the remove makes it now",
                patch.name()
            );
            self.superseded.insert((patch.id, patch.seed), made);
            return false;
        }
        tracing::info!(
            "fill {}: read from the fill cache, {}x{} made by {engine:?}",
            patch.name(),
            region.width,
            region.height
        );
        self.fills.insert((patch.id, patch.seed), made);
        true
    }

    /// Where the fills on disk live: beside the made rasters.
    fn fills_root(&self) -> Option<PathBuf> {
        if !self.disk {
            return None;
        }
        self.masks_root.clone()
    }

    /// What reads the fills kept on disk for `file` without this `Ai`:
    /// the reduced develop's. None off the disk.
    pub fn fill_reader(&self, file: &Path) -> Option<FillReader> {
        Some(FillReader {
            root: self.fills_root()?,
            file: file.to_path_buf(),
        })
    }

    /// The slot the patch's fill on the open file lives in on disk
    /// ([`fill_slot`], its files [`slot_files`]): a fill made under
    /// another turn or crop is another slot; one made under another
    /// white balance or lens, a virtual copy's among them, is the same
    /// slot, told apart by the print kept in each of its files, which
    /// hold [`BASES_A_SLOT`] bases. A virtual copy with the same base
    /// is the same fill.
    pub(super) fn fill_path(
        &self,
        patch: &Patch,
        region: &Region,
        size: (usize, usize),
        window: Window,
    ) -> Option<PathBuf> {
        let file = self.file.as_ref()?;
        Some(hidden_slot(
            fill_slot(&self.fills_root()?, file, patch, region, size, window),
            self.hidden_key(window, size),
        ))
    }

    /// The slots the patch's fill lived in under an earlier headroom
    /// version, let go ([`earlier_fill_slots`]).
    fn let_go_of_earlier(
        &self,
        patch: &Patch,
        region: &Region,
        size: (usize, usize),
        window: Window,
    ) {
        if let (Some(file), Some(root)) = (self.file.as_ref(), self.fills_root()) {
            let hidden = self.hidden_key(window, size);
            let earlier: Vec<PathBuf> =
                earlier_fill_slots(&root, file, patch, region, size, window)
                    .into_iter()
                    .map(|slot| hidden_slot(slot, hidden))
                    .collect();
            let_go_of_earlier_slots(&earlier);
        }
    }

    /// The patch's fill made: kept in memory and on disk, at half
    /// precision in both, so a fill read back is the one first shown.
    pub(super) fn keep_fill(
        &mut self,
        patch: &Patch,
        region: &Region,
        image: &WorkingImage,
        window: Window,
        made: (Engine, bool),
        data: Vec<f32>,
    ) -> FillData {
        let data: FillData = data
            .iter()
            .map(|v| half::f16::from_f32(v.clamp(-65504.0, 65504.0)))
            .collect();
        let size = (image.width, image.height);
        let print = window_print(image, region, window);
        if let Some(path) = self.fill_path(patch, region, size, window) {
            self.let_go_of_earlier(patch, region, size, window);
            let wrote = write_slot(
                &path,
                made,
                size,
                window,
                (region.width, region.height),
                &print,
                &data,
            );
            if wrote {
                self.mark_made(patch, region, size, window, &print);
            }
        }
        let hidden = self.hidden_key(window, size);
        // LaMa's kept from before the remove took the window has served
        // its turn once another fill takes the slot.
        self.superseded.remove(&(patch.id, patch.seed));
        self.fills.insert(
            (patch.id, patch.seed),
            (
                patch.clone(),
                window,
                hidden,
                print,
                made.0,
                made.1,
                Arc::clone(&data),
            ),
        );
        data
    }
}

/// The fills kept on disk's format: bumped when a change to either
/// engine, or to how a fill is put together, makes another fill of the
/// same patch, so the old ones are made again. The frame's grain is
/// kept in the fill ([`regrain`]), so a change to how it is measured or
/// drawn counts: 4, the surround's line drawn to its bins' relative
/// error, without the bins of texture; 5, the window's print kept in
/// the file and compared, no longer hashed into its name; 6, the
/// mosaic's noise line drawn past its bins of texture, so a frame
/// whose old line read its grain several times over is denoised less,
/// and a fill made on the smoother base would sit smooth in a grainier
/// surround; 7, the remove's sampler started from the window with the
/// hole filled from round it, so a large colored object is no longer
/// painted back ([`greycard_ai::remove::prefilled`]); 8, a deep hole
/// in one smooth surface made that surface, whatever the model drew
/// there ([`greycard_ai::remove::surfaced`]); 9, that surface made only
/// where the surround decides it and the model departs from it.
///
/// Not raised for the fills at a frame's edge, past white, and in
/// texture mended on 2026-12-24: most fills come out as they were, and
/// one kept from before keeps its look until its patch or the picture
/// under it changes, or it is remade. Nor, for the same reason, when the
/// remove's fill of a window past its size was given the detail it lacks
/// ([`greycard_ai::borrow::Own::Kept`]).
pub(super) const FILL_VERSION: u8 = 9;

/// The version before the print was kept in the file, whose file holds
/// none: what [`read_fill`] and [`write_fill`] tell the two layouts
/// apart by. Its slots are not read any more: their fills were made on
/// a base denoised by the old noise line.
const FILL_VERSION_HASHED: u8 = 4;

/// The first bytes of a fill kept on disk.
const FILL_MAGIC: &[u8; 6] = b"GCFILL";

/// The stamp a fills' folder keeps once [`sweep_fills_folder`] has
/// gone over it at [`FILL_VERSION`].
fn sweep_stamp(root: &Path) -> PathBuf {
    root.join(format!("fills-swept-{FILL_VERSION}"))
}

/// The fills kept in `root` at a version older than [`FILL_VERSION`]
/// let go, once a run for each folder ([`sweep_fills_folder`]).
fn sweep_stale_fills(root: &Path) {
    static SWEPT: std::sync::OnceLock<std::sync::Mutex<std::collections::HashSet<PathBuf>>> =
        std::sync::OnceLock::new();
    let first = SWEPT
        .get_or_init(Default::default)
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .insert(root.to_path_buf());
    if first {
        sweep_fills_folder(root);
    }
}

/// The fills kept in `root` at a version older than [`FILL_VERSION`]
/// let go: nothing reads them again, and nothing else deletes them.
/// Only a `.fill` file that opens with [`FILL_MAGIC`]: the folder holds
/// the masks' rasters too, and a file of anyone else's is left alone; a
/// newer build's fills stay for it. Once for the folder: a sweep that
/// went over every entry and let go of every stale fill leaves
/// [`sweep_stamp`], and a folder with the stamp is not read again. A
/// stamp that could not be written, or a fill held open, means the next
/// run sweeps again.
fn sweep_fills_folder(root: &Path) {
    let stamp = sweep_stamp(root);
    if stamp.exists() {
        return;
    }
    let Ok(dir) = std::fs::read_dir(root) else {
        return;
    };
    let (mut gone, mut whole) = (0, true);
    for entry in dir {
        let Ok(entry) = entry else {
            whole = false;
            continue;
        };
        let path = entry.path();
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if name.starts_with("fills-swept-") && path != stamp {
            // A stamp of another version's sweep.
            let _ = std::fs::remove_file(&path);
        } else if name.ends_with(".fill")
            && entry.file_type().is_ok_and(|t| t.is_file())
            && stale_fill(&path)
        {
            if std::fs::remove_file(&path).is_ok() {
                gone += 1;
            } else {
                whole = false;
            }
        }
    }
    if gone > 0 {
        tracing::info!(
            "fill cache: {gone} fills of an older version let go in {}",
            root.display()
        );
    }
    if whole {
        let _ = std::fs::write(&stamp, b"");
    }
}

/// Whether `path` opens as a fill of ours at a version older than
/// [`FILL_VERSION`].
fn stale_fill(path: &Path) -> bool {
    use std::io::Read;
    let mut head = [0u8; FILL_MAGIC.len() + 1];
    std::fs::File::open(path)
        .and_then(|mut f| f.read_exact(&mut head))
        .is_ok()
        && head[..FILL_MAGIC.len()] == FILL_MAGIC[..]
        && head[FILL_MAGIC.len()] < FILL_VERSION
}

/// A fill kept on disk's header: the magic, the version and engine
/// bytes, and [`fill_numbers`] as u32s.
const FILL_HEADER: usize = FILL_MAGIC.len() + 2 + 8 * 4;

/// The side of the blocks [`window_print`] takes means over.
const PRINT_BLOCK: usize = 16;

/// A print of the picture under a fill's window ([`window_print`]):
/// each block's mean per channel as f16 bits, [`EMPTY_BLOCK`] for a
/// block with none of the window's known pixels.
pub(super) type WindowPrint = Vec<[u16; 3]>;

/// A print block with none of the window's known pixels in it.
const EMPTY_BLOCK: u16 = u16::MAX;

/// How far a block's mean may move, relative to the larger of the two
/// and [`PRINT_FLOOR`], and the print still be of the picture the fill
/// was made from. Measured on two raws, a Canon CR3 and a Nikon NEF,
/// five windows each (`the_fill_print_measured`): the CPU's base and
/// lavapipe's (CA and demosaic on the device) differ by at most 0.0008,
/// one step of half precision; one mired of white balance moves some
/// block by 0.0056 and 0.016, a step of the lens's distortion by 0.83
/// and 0.95, and exposure, the finish's, by nothing. The tolerance sits
/// between, nearer the rounding: a few steps of half precision.
pub(super) const PRINT_TOLERANCE: f32 = 0.003;

/// The level under which a block's mean is compared as if it were
/// this: a 256th of the working range, whose white is 1.0, so a black
/// block, whose relative moves are large and mean nothing, compares
/// sanely.
const PRINT_FLOOR: f32 = 1.0 / 256.0;

/// How far the median block's mean of the reduced develop's picture
/// may move from the full develop's, relative as [`PRINT_TOLERANCE`]
/// ([`Compare::Median`]): the bin stands in for the demosaic, the
/// profiled denoiser is left out, and a block's edge falls between the
/// reduced picture's pixels, which moves single blocks by up to 0.34
/// and the median by 0.002 and 0.004 on the raws measured. One mired
/// moves the median by 0.003, three by 0.009, a lens step by 0.06 and
/// 0.08: a reduced picture tells a fill's picture from one moved by a
/// few mired or more, not by one.
const REDUCED_PRINT_TOLERANCE: f32 = 0.01;

/// How two prints are compared ([`prints_agree`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Compare {
    /// Every block's mean within the tolerance, an empty block matching
    /// only an empty one: the full develop's, against the picture the
    /// fill was made from.
    Every,
    /// The median block's move within the tolerance, over the values
    /// known in both, at least one: the reduced develop's, whose bin
    /// moves a block at an edge as far as an edit does, while the run of
    /// blocks stays where the full develop's are.
    Median,
}

/// Whether the picture whose print is `now` is the one `stored` was
/// taken of, as `compare` says, each value's move relative to the
/// larger of the two and [`PRINT_FLOOR`].
pub(super) fn prints_agree(
    stored: &[[u16; 3]],
    now: &[[u16; 3]],
    tolerance: f32,
    compare: Compare,
) -> bool {
    if stored.len() != now.len() {
        return false;
    }
    let mut moves = Vec::new();
    for (s, n) in stored.iter().zip(now) {
        for (&s, &n) in s.iter().zip(n) {
            if s == EMPTY_BLOCK || n == EMPTY_BLOCK {
                if compare == Compare::Every && s != n {
                    return false;
                }
                continue;
            }
            let moved = value_move(s, n);
            if compare == Compare::Every {
                if moved > tolerance {
                    return false;
                }
            } else {
                moves.push(moved);
            }
        }
    }
    match compare {
        Compare::Every => true,
        Compare::Median if moves.is_empty() => false,
        Compare::Median => {
            let mid = moves.len() / 2;
            let (_, median, _) = moves.select_nth_unstable_by(mid, f32::total_cmp);
            *median <= tolerance
        }
    }
}

/// How far a print's value `b` is from `a`, both f16 bits, relative to
/// the larger of the two and [`PRINT_FLOOR`]; NaN for a value that is
/// not a number, which no tolerance takes.
fn value_move(a: u16, b: u16) -> f32 {
    let (a, b) = (
        half::f16::from_bits(a).to_f32(),
        half::f16::from_bits(b).to_f32(),
    );
    let moved = (a - b).abs() / a.abs().max(b.abs()).max(PRINT_FLOOR);
    if moved.is_nan() { f32::INFINITY } else { moved }
}

/// The largest relative move of any block between two prints, as
/// [`prints_agree`] measures it, over the blocks known in both: what
/// the tolerances were measured with.
#[cfg(test)]
pub(crate) fn print_distance(a: &[[u16; 3]], b: &[[u16; 3]]) -> f32 {
    a.iter()
        .zip(b)
        .flat_map(|(a, b)| a.iter().zip(b))
        .filter(|(a, b)| **a != EMPTY_BLOCK && **b != EMPTY_BLOCK)
        .map(|(&a, &b)| value_move(a, b))
        .fold(0.0, f32::max)
}

/// The print of a fill over `region` of a picture `width` by `height`
/// under its window, taken of `image`, that picture reduced by
/// `factor`: what a fill would be kept and served under.
#[cfg(test)]
pub(crate) fn fill_print(
    region: &Region,
    image: &WorkingImage,
    width: usize,
    height: usize,
    factor: usize,
) -> WindowPrint {
    let (window, _) = window_for(region, width, height);
    reduced_print(image, region, window, factor)
}

/// A coarse print of the picture a fill is made from: the means of the
/// window's pixels outside the hole over 16-pixel blocks, at half
/// precision, a block with none of them marked empty. Whatever changes
/// the base develop under the window (white balance, profile, lens,
/// noise, a turn) changes it, and a fill made from another picture is
/// not served for this one.
pub(super) fn window_print(image: &WorkingImage, region: &Region, window: Window) -> WindowPrint {
    reduced_print(image, region, window, 1)
}

/// [`window_print`] of the full develop's `window` and `region`, taken
/// of `image`, that develop's picture reduced by `factor`: a reduced
/// pixel is in the block its center falls in, and left out where any
/// of the full pixels it stands for is in the hole. A factor of one is
/// [`window_print`] itself. A frame turned whose side is not a whole
/// number of bins leaves the reduced picture's pixels off the full
/// ones by that side modulo the factor, at most one full pixel at a
/// factor of two; the median compare takes it in.
///
/// Each row of blocks is summed on its own thread, its pixels added in
/// the order one pass down the window adds them, so the print is the
/// same to the bit on any number of threads (the tests' `print_plain`).
fn reduced_print(
    image: &WorkingImage,
    region: &Region,
    window: Window,
    factor: usize,
) -> WindowPrint {
    use rayon::prelude::*;
    let covered = |px: usize, py: usize| {
        px >= region.x
            && px < region.x + region.width
            && py >= region.y
            && py < region.y + region.height
            && region.cover[(py - region.y) * region.width + (px - region.x)] > 0.0
    };
    let (bw, bh) = (
        window.width.div_ceil(PRINT_BLOCK),
        window.height.div_ceil(PRINT_BLOCK),
    );
    let (x0, x1) = (
        window.x / factor,
        (window.x + window.width).div_ceil(factor).min(image.width),
    );
    let (y0, y1) = (
        window.y / factor,
        (window.y + window.height)
            .div_ceil(factor)
            .min(image.height),
    );
    let inside = |c: usize, from: usize, len: usize| c >= from && c < from + len;
    let rows: Vec<Vec<([f64; 3], usize)>> = (0..bh)
        .into_par_iter()
        .map(|by| {
            // The window's rows whose blocks are this row's.
            let top = window.y + by * PRINT_BLOCK;
            let band = top..(top + PRINT_BLOCK).min(window.y + window.height);
            let mut sums = vec![([0.0f64; 3], 0usize); bw];
            for ry in y0..y1 {
                let cy = ry * factor + factor / 2;
                if !band.contains(&cy) {
                    continue;
                }
                for rx in x0..x1 {
                    let cx = rx * factor + factor / 2;
                    if !inside(cx, window.x, window.width) {
                        continue;
                    }
                    let hole = (0..factor).any(|dy| {
                        (0..factor).any(|dx| covered(rx * factor + dx, ry * factor + dy))
                    });
                    if hole {
                        continue;
                    }
                    let i = (ry * image.width + rx) * 3;
                    let (sum, n) = &mut sums[(cx - window.x) / PRINT_BLOCK];
                    for (s, v) in sum.iter_mut().zip(&image.data[i..i + 3]) {
                        *s += f64::from(*v);
                    }
                    *n += 1;
                }
            }
            sums
        })
        .collect();
    rows.iter()
        .flatten()
        .map(|(sum, n)| {
            if *n == 0 {
                return [EMPTY_BLOCK; 3];
            }
            sum.map(|v| half::f16::from_f64(v / *n as f64).to_bits())
        })
        .collect()
}

/// A fill kept on disk: the magic, the version, the engine, then the
/// picture's size, the window and the region's size as little-endian
/// u32s; from version 5 the print's block count as a u32 and its
/// blocks as little-endian f16 bits; then the region's values as
/// little-endian f16. Half precision halves a fill that can run to tens
/// of megabytes; its step, under a part in two thousand, is below the
/// grain put back over the fill.
#[allow(clippy::too_many_arguments)]
fn write_fill(
    path: &Path,
    version: u8,
    made: (Engine, bool),
    size: (usize, usize),
    window: Window,
    region: (usize, usize),
    print: &[[u16; 3]],
    data: &[half::f16],
) -> bool {
    use std::io::Write;
    let part = path.with_extension("fill-part");
    let write = || -> Result<(), Box<dyn std::error::Error>> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let mut out = std::io::BufWriter::new(std::fs::File::create(&part)?);
        out.write_all(FILL_MAGIC)?;
        out.write_all(&[version, engine_byte(made)])?;
        for n in fill_numbers(size, window, region) {
            out.write_all(&u32::try_from(n)?.to_le_bytes())?;
        }
        if version > FILL_VERSION_HASHED {
            out.write_all(&u32::try_from(print.len())?.to_le_bytes())?;
            for v in print.iter().flatten() {
                out.write_all(&v.to_le_bytes())?;
            }
        }
        for v in data {
            out.write_all(&v.to_le_bytes())?;
        }
        let out = out.into_inner().map_err(|e| e.into_error())?;
        greycard_core::fs::sync_file(&out, &part, true)?;
        std::fs::rename(&part, path)?;
        Ok(())
    };
    match write() {
        Ok(()) => true,
        Err(e) => {
            tracing::warn!("fill cache {}: {e}", path.display());
            let _ = std::fs::remove_file(&part);
            false
        }
    }
}

/// The files a fill's slot (`<slot>.fill`, [`fill_slot`]) keeps its
/// bases' fills in, `<slot>-<n>.fill`, [`BASES_A_SLOT`] of them:
/// virtual copies of a frame whose bases differ (a white balance each)
/// read theirs in turn rather than make it again.
fn slot_files(slot: &Path) -> Vec<PathBuf> {
    let stem = slot
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or_default();
    let dir = slot.parent().unwrap_or(Path::new(""));
    (0..BASES_A_SLOT)
        .map(|n| dir.join(format!("{stem}-{n}.fill")))
        .collect()
}

/// The fill in `slot` whose print `takes`, at [`FILL_VERSION`], its
/// files read newest first.
fn read_slot(
    slot: &Path,
    size: (usize, usize),
    window: Window,
    region: (usize, usize),
    takes: impl Fn(&[[u16; 3]]) -> bool,
) -> Option<((Engine, bool), WindowPrint, FillData)> {
    let mut files: Vec<_> = slot_files(slot)
        .into_iter()
        .filter_map(|f| {
            let made = std::fs::metadata(&f).and_then(|m| m.modified()).ok()?;
            Some((made, f))
        })
        .collect();
    files.sort_by_key(|(made, _)| std::cmp::Reverse(*made));
    files
        .iter()
        .find_map(|(_, f)| read_fill(f, FILL_VERSION, size, window, region, &takes))
}

/// A fill kept in `slot` at [`FILL_VERSION`]: over the file whose print
/// is `print`'s within [`PRINT_TOLERANCE`], else in a file not there,
/// else over the oldest. True when it was written.
fn write_slot(
    slot: &Path,
    made: (Engine, bool),
    size: (usize, usize),
    window: Window,
    region: (usize, usize),
    print: &[[u16; 3]],
    data: &[half::f16],
) -> bool {
    let files = slot_files(slot);
    let same = |f: &Path| {
        let mut same = false;
        read_fill(f, FILL_VERSION, size, window, region, |stored| {
            same = prints_agree(stored, print, PRINT_TOLERANCE, Compare::Every);
            false
        });
        same
    };
    let modified = |f: &Path| std::fs::metadata(f).and_then(|m| m.modified()).ok();
    let Some(target) = files
        .iter()
        .find(|f| same(f))
        .or_else(|| files.iter().find(|f| !f.exists()))
        .or_else(|| files.iter().min_by_key(|f| modified(f)))
    else {
        return false;
    };
    write_fill(
        target,
        FILL_VERSION,
        made,
        size,
        window,
        region,
        print,
        data,
    )
}

/// A fill kept on disk, if the file is there and was written at
/// `version` for a picture of `size`, `window` and a region of
/// `region`'s size, and `takes` its print (none before version 5): the
/// engine that made it and whether below its size ([`engine_byte`]), the
/// print, and the values.
fn read_fill(
    path: &Path,
    version: u8,
    size: (usize, usize),
    window: Window,
    region: (usize, usize),
    takes: impl FnOnce(&[[u16; 3]]) -> bool,
) -> Option<((Engine, bool), WindowPrint, FillData)> {
    use std::io::Read;
    // The header and the print first: a slot of another version or
    // picture is not read through on every develop.
    let mut file = std::fs::File::open(path).ok()?;
    let mut header = [0u8; FILL_HEADER];
    file.read_exact(&mut header).ok()?;
    let (magic, rest) = header.split_at(FILL_MAGIC.len());
    let (&[v, e], head) = rest.split_first_chunk::<2>()?;
    if magic != FILL_MAGIC || v != version {
        return None;
    }
    let engine = match e {
        0 => (Engine::Lama, false),
        1 => (Engine::Remove, true),
        2 => (Engine::Remove, false),
        _ => return None,
    };
    let numbers = fill_numbers(size, window, region);
    let same = head
        .as_chunks::<4>()
        .0
        .iter()
        .zip(numbers)
        .all(|(b, n)| u32::from_le_bytes(*b) as usize == n);
    if !same {
        return None;
    }
    let mut print = Vec::new();
    let mut print_bytes = 0;
    if version > FILL_VERSION_HASHED {
        let mut count = [0u8; 4];
        file.read_exact(&mut count).ok()?;
        let count = u32::from_le_bytes(count) as usize;
        let blocks = window.width.div_ceil(PRINT_BLOCK) * window.height.div_ceil(PRINT_BLOCK);
        if count != blocks {
            return None;
        }
        let mut bytes = vec![0u8; count * 6];
        file.read_exact(&mut bytes).ok()?;
        print = bytes
            .as_chunks::<6>()
            .0
            .iter()
            .map(|b| {
                [
                    u16::from_le_bytes([b[0], b[1]]),
                    u16::from_le_bytes([b[2], b[3]]),
                    u16::from_le_bytes([b[4], b[5]]),
                ]
            })
            .collect();
        print_bytes = 4 + count * 6;
    }
    let want = region.0 * region.1 * 3 * 2;
    if file.metadata().ok()?.len() != (FILL_HEADER + print_bytes + want) as u64 || !takes(&print) {
        return None;
    }
    let mut values = vec![0u8; want];
    file.read_exact(&mut values).ok()?;
    let data = values
        .as_chunks::<2>()
        .0
        .iter()
        .map(|b| half::f16::from_le_bytes(*b))
        .collect();
    Some((engine, print, data))
}

/// Where a fill lives on disk under `root`: named by a hash of the
/// file, the patch as [`same_fill`] compares it, its seed, the
/// picture's size, the region, the window, both engines' models, and
/// the decode's version ([`decode_version`]).
fn fill_slot(
    root: &Path,
    file: &Path,
    patch: &Patch,
    region: &Region,
    size: (usize, usize),
    window: Window,
) -> PathBuf {
    // A file that may decode with light over its white: the headroom's
    // version, so its fills are made again when the table changes and
    // no other file's are; a DNG the DNG decode's, an ARW the Sony
    // decode's, and a picture file the picture decode's, likewise. The
    // four are of different files, so one slot
    // part holds any.
    fill_slot_under(
        root,
        file,
        patch,
        region,
        size,
        window,
        decode_version(file),
    )
}

/// The version of the decode a fill of `file` is keyed with: the
/// headroom's for a file that may have headroom, the DNG decode's for
/// a DNG, the Sony decode's for an ARW, the picture decode's for a
/// picture file, else none.
fn decode_version(file: &Path) -> Option<&'static str> {
    use greycard_core::decode::{
        DNG_DECODE, HEADROOM, SONY_DECODE, may_be_arw, may_be_dng, may_have_headroom,
    };
    if may_have_headroom(file) {
        Some(HEADROOM)
    } else if may_be_dng(file) {
        Some(DNG_DECODE)
    } else if may_be_arw(file) {
        Some(SONY_DECODE)
    } else if greycard_core::picture::is_picture_path(file) {
        Some(greycard_core::picture::PICTURE_DECODE)
    } else {
        None
    }
}

/// The slots the fill of a file that may decode with headroom, or of a
/// DNG, an ARW, or a picture file, lived in under each earlier version of
/// that ([`decode_version`]), none first: what
/// [`let_go_of_earlier_slots`] removes. Empty for any other file.
fn earlier_fill_slots(
    root: &Path,
    file: &Path,
    patch: &Patch,
    region: &Region,
    size: (usize, usize),
    window: Window,
) -> Vec<PathBuf> {
    let earlier = match decode_version(file) {
        Some(greycard_core::decode::HEADROOM) => earlier_headrooms(),
        Some(greycard_core::decode::DNG_DECODE) => earlier_dng_decodes(),
        Some(greycard_core::decode::SONY_DECODE) => earlier_sony_decodes(),
        Some(_) => earlier_picture_decodes(),
        None => return Vec::new(),
    };
    earlier
        .iter()
        .map(|h| fill_slot_under(root, file, patch, region, size, window, h.as_deref()))
        .collect()
}

/// The headroom versions before [`greycard_core::decode::HEADROOM`],
/// `headroom-N`: none (before there was one), then 1 to N - 1.
fn earlier_headrooms() -> Vec<Option<String>> {
    let now: u32 = greycard_core::decode::HEADROOM
        .strip_prefix("headroom-")
        .and_then(|n| n.parse().ok())
        .expect("HEADROOM is headroom-N");
    std::iter::once(None)
        .chain((1..now).map(|k| Some(format!("headroom-{k}"))))
        .collect()
}

/// The DNG decode's versions before
/// [`greycard_core::decode::DNG_DECODE`], `dng-decode-N`: none (before
/// there was one), then 1 to N - 1 by the names they had
/// ([`greycard_core::decode::EARLIER_DNG_DECODES`]).
fn earlier_dng_decodes() -> Vec<Option<String>> {
    use greycard_core::decode::{DNG_DECODE, EARLIER_DNG_DECODES};
    let now: usize = DNG_DECODE
        .strip_prefix("dng-decode-")
        .and_then(|n| n.parse().ok())
        .expect("DNG_DECODE is dng-decode-N");
    assert_eq!(
        EARLIER_DNG_DECODES.len(),
        now - 1,
        "EARLIER_DNG_DECODES names every version before DNG_DECODE"
    );
    std::iter::once(None)
        .chain(EARLIER_DNG_DECODES.iter().map(|k| Some(k.to_string())))
        .collect()
}

/// The picture decode's versions before
/// [`greycard_core::picture::PICTURE_DECODE`], `picture-decode-N`: none
/// (before there was one), then 1 to N - 1 by the names they had
/// ([`greycard_core::picture::EARLIER_PICTURE_DECODES`]).
fn earlier_picture_decodes() -> Vec<Option<String>> {
    use greycard_core::picture::{EARLIER_PICTURE_DECODES, PICTURE_DECODE};
    let now: usize = PICTURE_DECODE
        .strip_prefix("picture-decode-")
        .and_then(|n| n.parse().ok())
        .expect("PICTURE_DECODE is picture-decode-N");
    assert_eq!(
        EARLIER_PICTURE_DECODES.len(),
        now - 1,
        "EARLIER_PICTURE_DECODES names every version before PICTURE_DECODE"
    );
    std::iter::once(None)
        .chain(EARLIER_PICTURE_DECODES.iter().map(|k| Some(k.to_string())))
        .collect()
}

/// The Sony decode's versions before
/// [`greycard_core::decode::SONY_DECODE`], `sony-decode-N`: none
/// (before there was one), then 1 to N - 1 by the names they had
/// ([`greycard_core::decode::EARLIER_SONY_DECODES`]).
fn earlier_sony_decodes() -> Vec<Option<String>> {
    use greycard_core::decode::{EARLIER_SONY_DECODES, SONY_DECODE};
    let now: usize = SONY_DECODE
        .strip_prefix("sony-decode-")
        .and_then(|n| n.parse().ok())
        .expect("SONY_DECODE is sony-decode-N");
    assert_eq!(
        EARLIER_SONY_DECODES.len(),
        now - 1,
        "EARLIER_SONY_DECODES names every version before SONY_DECODE"
    );
    std::iter::once(None)
        .chain(EARLIER_SONY_DECODES.iter().map(|k| Some(k.to_string())))
        .collect()
}

/// The files of the slots a fill lived in under an earlier headroom
/// version removed: nothing reads them again, the folder's sweep goes
/// by the fill's own version, and so it is done where the fill is
/// looked up or written, a few removals of files mostly not there.
fn let_go_of_earlier_slots(slots: &[PathBuf]) {
    for file in slots.iter().flat_map(|s| slot_files(s)) {
        match std::fs::remove_file(&file) {
            Ok(()) => tracing::debug!("let go of {} from before the headroom", file.display()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => tracing::debug!("could not let go of {}: {e}", file.display()),
        }
    }
}

/// [`fill_slot`] with the headroom version given, or none.
fn fill_slot_under(
    root: &Path,
    file: &Path,
    patch: &Patch,
    region: &Region,
    size: (usize, usize),
    window: Window,
    headroom: Option<&str>,
) -> PathBuf {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    file.hash(&mut h);
    "fill".hash(&mut h);
    if let Some(headroom) = headroom {
        headroom.hash(&mut h);
    }
    patch.id.hash(&mut h);
    patch.seed.hash(&mut h);
    for p in &patch.points {
        p.map(f32::to_bits).hash(&mut h);
    }
    patch.radius.to_bits().hash(&mut h);
    // A Fill's further strokes, hashed only when it has any: a fill of
    // one stroke keeps the slot it had before there were more.
    for s in &patch.more {
        for p in &s.points {
            p.map(f32::to_bits).hash(&mut h);
        }
        s.radius.to_bits().hash(&mut h);
    }
    patch.feather.to_bits().hash(&mut h);
    std::mem::discriminant(&patch.method).hash(&mut h);
    patch.remove.hash(&mut h);
    patch.fast.hash(&mut h);
    size.hash(&mut h);
    (region.x, region.y, region.width, region.height).hash(&mut h);
    window.hash(&mut h);
    greycard_ai::FILL.id.hash(&mut h);
    REMOVE.id.hash(&mut h);
    REMOVE_FAST.id.hash(&mut h);
    root.join(format!("{:016x}.fill", h.finish()))
}

/// The hole a Fill's engine is given over `window`, 1 or 0 a pixel:
/// where `region` covers, and where the crop hides the window
/// (`hidden`, row by row), which the engine makes up with the hole and
/// never reads as its surround. Only the region's coverage is put back
/// in the picture ([`greycard_core::develop::retouch::apply_replacement`]).
pub(super) fn engine_hole(region: &Region, window: Window, hidden: Option<&[bool]>) -> Vec<f32> {
    let Window {
        x: wx,
        y: wy,
        width: ww,
        height: wh,
    } = window;
    (0..ww * wh)
        .map(|i| {
            let (px, py) = (wx + i % ww, wy + i / ww);
            let covered = (region.x..region.x + region.width).contains(&px)
                && (region.y..region.y + region.height).contains(&py)
                && region.cover[(py - region.y) * region.width + (px - region.x)] > 0.0;
            f32::from(u8::from(covered || hidden.is_some_and(|h| h[i])))
        })
        .collect()
}

/// The slot of a fill whose window the crop hides `hidden` of
/// ([`crate::shown::fingerprint`]): `slot` itself when it hides none,
/// so a fill no crop reaches keeps its slot; else another, of `slot`
/// and the fingerprint.
fn hidden_slot(slot: PathBuf, hidden: Option<u64>) -> PathBuf {
    let Some(key) = hidden else {
        return slot;
    };
    let mut h = std::collections::hash_map::DefaultHasher::new();
    slot.file_name().hash(&mut h);
    key.hash(&mut h);
    slot.with_file_name(format!("{:016x}.fill", h.finish()))
}

/// What reads the fills kept on disk for a develop that makes none:
/// the reduced develop's, for one file.
#[derive(Debug, Clone)]
pub struct FillReader {
    root: PathBuf,
    file: PathBuf,
}

impl FillReader {
    /// The fill kept for `patch` on the full develop's picture, `full`
    /// in size, read and taken down by `factor` with a box filter to
    /// `region` of `image`, that picture reduced by `factor`: served
    /// when the print of `image` under the fill's window is the stored
    /// one's within [`REDUCED_PRINT_TOLERANCE`]. None for a fill not
    /// kept, made for another picture, or a factor that does not divide
    /// the print's blocks. No model runs.
    pub fn fill_read_only(
        &self,
        patch: &Patch,
        region: &Region,
        image: &WorkingImage,
        factor: usize,
        full: (usize, usize),
        shown: Option<&crate::shown::Shown>,
    ) -> Option<Vec<f32>> {
        if factor == 0 || !PRINT_BLOCK.is_multiple_of(factor) {
            return None;
        }
        let full_region = patch.region(full.0, full.1)?;
        let (window, _) = window_for(&full_region, full.0, full.1);
        let hidden =
            crate::shown::fingerprint(shown.and_then(|s| s.hidden(window, full)).as_deref());
        let path = hidden_slot(
            fill_slot(&self.root, &self.file, patch, &full_region, full, window),
            hidden,
        );
        let print = reduced_print(image, &full_region, window, factor);
        let (fw, fh) = (full_region.width, full_region.height);
        let (_, _, data) = read_slot(&path, full, window, (fw, fh), |stored| {
            prints_agree(stored, &print, REDUCED_PRINT_TOLERANCE, Compare::Median)
        })?;
        tracing::info!(
            "fill {}: read from the fill cache for a picture reduced by {factor}",
            patch.name()
        );
        Some(box_down(&data, &full_region, region, image, factor))
    }
}

/// A fill over `full`, the full develop's region, taken down by
/// `factor` to `region` of `image`: each pixel the mean of the full
/// pixels it stands for inside `full`, or the picture's own where none
/// are. On a turned frame whose side is not a whole number of bins the
/// two grids are off by that side modulo the factor (at most one full
/// pixel at two), which a thumbnail does not show.
fn box_down(
    data: &[half::f16],
    full: &Region,
    region: &Region,
    image: &WorkingImage,
    factor: usize,
) -> Vec<f32> {
    let mut out = Vec::with_capacity(region.width * region.height * 3);
    for y in region.y..region.y + region.height {
        for x in region.x..region.x + region.width {
            let mut sum = [0.0f32; 3];
            let mut n = 0usize;
            for fy in y * factor..(y + 1) * factor {
                if fy < full.y || fy >= full.y + full.height {
                    continue;
                }
                for fx in x * factor..(x + 1) * factor {
                    if fx < full.x || fx >= full.x + full.width {
                        continue;
                    }
                    let i = ((fy - full.y) * full.width + (fx - full.x)) * 3;
                    for (s, v) in sum.iter_mut().zip(&data[i..i + 3]) {
                        *s += f32::from(*v);
                    }
                    n += 1;
                }
            }
            if n == 0 {
                let i = (y * image.width + x) * 3;
                out.extend_from_slice(&image.data[i..i + 3]);
            } else {
                out.extend(sum.map(|s| s / n as f32));
            }
        }
    }
    out
}

/// The numbers a fill kept on disk is checked by.
fn fill_numbers(size: (usize, usize), window: Window, region: (usize, usize)) -> [usize; 8] {
    [
        size.0,
        size.1,
        window.x,
        window.y,
        window.width,
        window.height,
        region.0,
        region.1,
    ]
}

/// The engine's byte in a fill's header: a removal made at its size is
/// 2, and 1 is one made below it for the card's memory, or by a build
/// that did not say, which is taken as below it: a fill is never
/// taken for a full one it may not be. An older build reads 2 as
/// another version's and makes the fill again.
fn engine_byte((engine, lesser): (Engine, bool)) -> u8 {
    match engine {
        Engine::Lama => 0,
        Engine::Remove if lesser => 1,
        Engine::Remove => 2,
    }
}

#[cfg(test)]
mod tests;
