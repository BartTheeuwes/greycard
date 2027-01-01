//! Bursts: frames of one folder taken seconds apart whose previews are
//! near-identical, found so that each can be put in a stack with the
//! top first: the sharpest frame of a burst, the first shot of a
//! bracket.
//!
//! A focus bracket the camera says it shot (an Olympus or OM System
//! frame's DriveMode, `greycard_core::decode::Sequence`, kept in the
//! index's `bracket` and `shot`) is grouped by its shot numbers alone:
//! each shot joins the one before when the same body shot it and its
//! number is the next, however far apart in time or look. A shot and a
//! frame that is not one never join. Its previews are not read. A
//! frame that is not a shot but shares a shot's name (the camera's
//! JPEG beside its raw, shown apart, or a TIFF or a HEIF there) is in no
//! burst and splits no run: in name order it stands between every two
//! shots.
//!
//! What a frame is judged by is its look ([`Look`]), made once from the
//! camera's embedded preview (a picture's own pixels for a JPEG or a
//! TIFF) and kept in the index's `looks` table beside the frame's row:
//! a signature, the preview's grey at 16 by 16, which two frames of one
//! burst share and two pictures of different things do not; and its
//! focus score (`greycard_core::sharpness::focus_score`), the one the
//! index keeps in the frame's row and the sort reads, higher the
//! sharper the frame. A look is kept with the file's
//! mtime and read back only while the row's mtime is the same, so a
//! file rewritten in place (a DNG's previews updated) is looked at
//! again, and nothing the index's pass writes has to know of it.
//!
//! [`group`] is the rule, over frames as plain values; [`bursts_in`]
//! applies it to a folder of the index, making the looks it lacks.
//! The rule for a bracket is the note's (focus brackets in Stack
//! bursts); the rest is §473's.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

use rusqlite::params;

use crate::{Library, Result, path_bytes, path_from_bytes};

/// The most seconds between one frame of a burst and the next. A
/// camera's capture time is whole seconds, so two frames 1.9 s apart
/// can read 2 s apart; at 2 every burst and every quick second press
/// (one to five frames a second) is caught, and a frame recomposed or
/// waited for, three seconds and more later, starts a burst of its own.
pub const GAP_SECONDS: i64 = 2;

/// The signature's side: 256 cells, enough to tell a recomposed frame
/// from a held one, too few for focus or a small movement to matter.
pub const SIDE: usize = 16;

/// The most two frames' signatures may differ and still be one burst:
/// the mean absolute difference of their cells, in 8-bit grey levels,
/// after each signature's own mean is taken out (so a burst whose
/// exposure flickers stays one). Set on real frames: neighbors in
/// panning bursts at an airshow measured 0.7 to 7.7, a held burst 1.4,
/// and a sharp picture against its own blur under 2; two different
/// pictures measured 11 at the least (two night skies) and mostly over
/// 30, and the same subject a minute later 36. Frames of open sky
/// minutes apart measured as little as 5.8: there the time parts them.
pub const NEAR: f32 = 8.0;

/// A frame's grey at [`SIDE`] by [`SIDE`], row by row.
pub type Signature = [u8; SIDE * SIDE];

/// What a frame is judged by: see the module.
#[derive(Debug, Clone, PartialEq)]
pub struct Look {
    pub signature: Signature,
    /// The focus score, nought to one; higher is sharper. Comparable
    /// between frames of one camera; across cameras only roughly.
    pub focus: f32,
}

/// The `looks` table, part of the schema and the step from schema 12:
/// a row a frame, going with the frame's row, and the file's mtime the
/// look was made from.
pub(crate) const LOOKS_SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS looks (
    file      INTEGER PRIMARY KEY REFERENCES files(id) ON DELETE CASCADE,
    mtime     INTEGER NOT NULL,
    signature BLOB NOT NULL,
    focus     REAL NOT NULL
);
";

/// A pixel's grey: Rec. 709's weights over the encoded values, which is
/// near enough to lightness for comparing two frames.
fn grey(p: &image::Rgb<u8>) -> u8 {
    let [r, g, b] = p.0.map(u32::from);
    ((54 * r + 183 * g + 19 * b + 128) >> 8) as u8
}

/// A picture's look.
pub fn look_of(rgb: &image::RgbImage) -> Look {
    let (w, h) = (rgb.width() as usize, rgb.height() as usize);
    let grey: Vec<u8> = rgb.pixels().map(grey).collect();
    Look {
        signature: signature_of(&grey, w, h),
        focus: greycard_core::sharpness::focus_score(rgb.as_raw(), w, h).unwrap_or(0.0),
    }
}

/// The grey averaged over a [`SIDE`] by [`SIDE`] grid. A picture
/// narrower than the grid repeats its pixels.
fn signature_of(grey: &[u8], w: usize, h: usize) -> Signature {
    let mut out = [0u8; SIDE * SIDE];
    if w == 0 || h == 0 {
        return out;
    }
    let span = |i: usize, n: usize| {
        let from = (i * n / SIDE).min(n - 1);
        (from, ((i + 1) * n / SIDE).max(from + 1))
    };
    for cy in 0..SIDE {
        let (y0, y1) = span(cy, h);
        for cx in 0..SIDE {
            let (x0, x1) = span(cx, w);
            let mut sum = 0u64;
            for y in y0..y1 {
                sum += grey[y * w + x0..y * w + x1]
                    .iter()
                    .map(|&v| u64::from(v))
                    .sum::<u64>();
            }
            let n = ((y1 - y0) * (x1 - x0)) as u64;
            out[cy * SIDE + cx] = ((sum + n / 2) / n) as u8;
        }
    }
    out
}

/// How far apart two signatures are: the mean absolute difference of
/// their cells, each signature's mean taken out first. See [`NEAR`].
pub fn distance(a: &Signature, b: &Signature) -> f32 {
    let mean = |s: &Signature| s.iter().map(|&v| f32::from(v)).sum::<f32>() / s.len() as f32;
    let shift = mean(a) - mean(b);
    a.iter()
        .zip(b)
        .map(|(&x, &y)| (f32::from(x) - f32::from(y) - shift).abs())
        .sum::<f32>()
        / a.len() as f32
}

/// Whether two signatures are of one burst.
pub fn near(a: &Signature, b: &Signature) -> bool {
    distance(a, b) <= NEAR
}

/// The look of the file at `path`, from the camera's preview in a raw
/// and from the picture itself in a JPEG or a TIFF; none for a file
/// with neither, or one that will not read. The preview is taken as
/// the camera stored it, not turned: the signature compares pixels as
/// they are stored, and a camera held through a burst stores them alike
/// even when its orientation tag flips between frames, which a turn
/// would make two different pictures.
pub fn read_look(path: &Path) -> Option<Look> {
    Some(look_of(&read_preview(path)?))
}

/// The camera's preview in a raw, the picture itself in a JPEG or a
/// TIFF, as stored; none for a file with neither, or one that will not
/// read. A picture is taken to sRGB by its embedded profile, floats as
/// linear, as its thumbnail is, since the score and the signature read
/// sRGB's values; a raw's preview is taken as sRGB's.
pub(crate) fn read_preview(path: &Path) -> Option<image::RgbImage> {
    use greycard_core::picture::ToSrgb;
    // A HEIF is the system decoder's (or libheif's), held to the same
    // cap as the image crate's read below.
    if greycard_core::picture::is_heif_path(path) {
        let (decoded, icc, _) = greycard_core::picture::heif_samples_path(path, None).ok()?;
        return Some(ToSrgb::of_profile(icc.as_deref()).ok()?.rgb8(&decoded));
    }
    Some(if greycard_core::picture::is_picture_path(path) {
        let reader = image::ImageReader::open(path)
            .ok()?
            .with_guessed_format()
            .ok()?;
        let mut decoder = greycard_core::picture::picture_decoder(reader).ok()?;
        let icc = image::ImageDecoder::icc_profile(&mut decoder)
            .ok()
            .flatten();
        let to_srgb = ToSrgb::of_profile(icc.as_deref()).ok()?;
        decoder.beside_srgb8(&to_srgb).ok()?;
        to_srgb.rgb8(&image::DynamicImage::from_decoder(decoder).ok()?)
    } else {
        // Of a raw with several previews, the smallest at the focus
        // score's edge. The score downscales by a whole factor to no
        // more than that edge, so one just past it (2112 pixels) is
        // scored at half the edge: a step of a few hundredths from a
        // full-size preview's, the same for every frame of the camera,
        // which is what a burst and a sort compare.
        greycard_core::decode::preview_path_at_least(
            path,
            greycard_core::sharpness::SCORE_EDGE as u32,
        )
        .ok()??
        .0
    })
}

/// A frame as [`group`] takes it.
#[derive(Debug, Clone, Default)]
pub struct Frame {
    /// When it was taken, in seconds; none for a frame with no time,
    /// which is in no burst.
    pub taken: Option<i64>,
    /// None for a frame with no preview, or one the caller leaves out
    /// (already in a stack): it is in no burst, and a run of frames
    /// either side of it is two runs.
    pub look: Option<Look>,
    /// The camera's word that this is a shot of a bracket, and the body
    /// that shot it; none for every other frame, and for one the caller
    /// leaves out.
    pub shot: Option<Shot>,
    /// The name a raw and a picture of it beside it share
    /// ([`crate::pairs::picture_stem`]).
    pub stem: Option<String>,
}

/// A frame's place in a bracket, as [`group`] takes it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Shot {
    /// `files.camera`, the make and model.
    pub body: String,
    pub sequence: greycard_core::decode::Sequence,
}

impl Shot {
    /// Whether `next` is the shot after this one in the same bracket:
    /// the same body, the same kind, and the next number.
    fn followed_by(&self, next: &Shot) -> bool {
        self.body == next.body
            && self.sequence.bracket == next.sequence.bracket
            && self.sequence.shot.checked_add(1) == Some(next.sequence.shot)
    }
}

/// One burst: its frames by their place in what [`group`] was given,
/// the top first: the sharpest frame of a burst, then the rest in the
/// order they were taken; the first shot of a bracket, then the rest in
/// shot order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Burst {
    pub frames: Vec<usize>,
}

/// The bursts among one folder's frames: runs in capture order where
/// each frame is at most [`GAP_SECONDS`] after the last and near it by
/// signature ([`near`]), or, for a bracket's shots, where each is the
/// next shot of the last ([`Shot`]); two frames or more, a shot and a
/// frame that is not one never in one run. A frame that is not a shot
/// but has a shot's stem is in none and splits none ([`beside_a_shot`]).
/// Frames taken in the same
/// second keep the order they were given in, which for a folder in
/// name order is the camera's count. Each burst the top first: the
/// sharpest frame of a burst, the first shot of a bracket.
pub fn group(frames: &[Frame]) -> Vec<Burst> {
    let stems = shot_stems(frames.iter().map(|f| (f.shot.is_some(), f.stem.as_deref())));
    let mut order: Vec<usize> = (0..frames.len())
        .filter(|&i| {
            let f = &frames[i];
            f.taken.is_some() && !beside_a_shot(f.shot.is_some(), f.stem.as_deref(), &stems)
        })
        .collect();
    order.sort_by_key(|&i| frames[i].taken);
    let mut out = Vec::new();
    let mut run: Vec<usize> = Vec::new();
    for i in order {
        let joins = run.last().is_some_and(|&last| {
            let (a, b) = (&frames[last], &frames[i]);
            match (&a.shot, &b.shot) {
                (Some(a), Some(b)) => return a.followed_by(b),
                (None, None) => {}
                _ => return false,
            }
            let close = b
                .taken
                .zip(a.taken)
                .is_some_and(|(b, a)| b - a <= GAP_SECONDS);
            let alike = a
                .look
                .as_ref()
                .zip(b.look.as_ref())
                .is_some_and(|(a, b)| near(&a.signature, &b.signature));
            close && alike
        });
        if !joins {
            close_run(frames, &mut run, &mut out);
        }
        run.push(i);
    }
    close_run(frames, &mut run, &mut out);
    out
}

/// The stems of the shots among frames given as (is a shot, stem).
fn shot_stems<'a>(frames: impl Iterator<Item = (bool, Option<&'a str>)>) -> HashSet<&'a str> {
    frames
        .filter_map(|(shot, stem)| stem.filter(|_| shot))
        .collect()
}

/// Whether a frame that is not a shot has a shot's stem: the camera's
/// JPEG of a bracket's raw, shown apart, or a TIFF or a HEIF of it. It
/// is in no burst, and the run it stands in goes on past it.
fn beside_a_shot(shot: bool, stem: Option<&str>, stems: &HashSet<&str>) -> bool {
    !shot && stem.is_some_and(|s| stems.contains(s))
}

/// A run of two or more made a burst, the top first: for a run that is
/// not a bracket, its sharpest frame moved to the front, the earlier
/// frame winning a tie; a bracket's first shot is first already.
fn close_run(frames: &[Frame], run: &mut Vec<usize>, out: &mut Vec<Burst>) {
    if run.len() > 1 {
        let bracket = frames[run[0]].shot.is_some();
        if !bracket {
            let focus = |i: usize| frames[i].look.as_ref().map_or(0.0, |l| l.focus);
            let top = (0..run.len())
                .reduce(|best, j| {
                    if focus(run[j]) > focus(run[best]) {
                        j
                    } else {
                        best
                    }
                })
                .unwrap_or(0);
            let first = run.remove(top);
            run.insert(0, first);
        }
        out.push(Burst {
            frames: std::mem::take(run),
        });
    }
    run.clear();
}

/// One frame of a folder as the index holds it for the bursts.
#[derive(Debug, Clone, PartialEq)]
pub struct Row {
    /// As the index keys it.
    pub path: PathBuf,
    /// The content hash, which a stack's reference keeps.
    pub hash: String,
    pub mtime: i64,
    /// The capture time, the sidecar's shift applied, as the index's
    /// `taken_at` has it.
    pub taken: Option<String>,
    /// The look kept for the file as it is now; none when there is
    /// none yet, or the file changed since.
    pub look: Option<Look>,
    /// `files.camera`, the make and model, a bracket's body.
    pub camera: Option<String>,
    /// The frame's place in a sequence the camera shot, as the index
    /// keeps it (`bracket` and `shot`).
    pub sequence: Option<greycard_core::decode::Sequence>,
    /// Whether the index has read the maker's tags, the sequence among
    /// them; a row not read yet keeps none.
    pub style_read: bool,
    /// The file is an export of ours (`made_from`): beside a raw of its
    /// stem it is in no burst and splits none ([`bursts_in`]).
    pub export: bool,
}

impl Row {
    /// The frame [`group`] takes.
    fn frame(&self) -> Frame {
        Frame {
            // A date with no time cannot be seconds from another.
            taken: self
                .taken
                .as_deref()
                .filter(|t| t.len() > 10)
                .and_then(greycard_core::exif::seconds_of),
            look: self.look.clone(),
            shot: self.sequence.map(|sequence| Shot {
                body: self.camera.clone().unwrap_or_default(),
                sequence,
            }),
            stem: crate::pairs::picture_stem(&self.path),
        }
    }
}

impl Library {
    /// The frames directly in one folder (canonical, as the index keys
    /// it), the missing and the camera's JPEGs beside raws left out, by
    /// name, each with its look when one is kept for its mtime.
    pub fn burst_rows(&self, folder: &Path) -> Result<Vec<Row>> {
        let sql = format!(
            "SELECT files.path, files.hash, files.mtime, files.taken_at, looks.signature, \
             coalesce({}, looks.focus), files.camera, files.bracket, files.shot, \
             files.style_read, coalesce(files.made_from, '') <> '' FROM files \
             LEFT JOIN looks ON looks.file = files.id AND looks.mtime = files.mtime \
             WHERE files.folder = ?1 AND files.missing_since IS NULL{} ORDER BY files.name",
            crate::FOCUS_SQL,
            self.frames_only_in_folder()
        );
        let mut stmt = self.conn.prepare_cached(&sql)?;
        let rows = stmt.query_map(params![path_bytes(folder)], |r| {
            let signature: Option<Vec<u8>> = r.get(4)?;
            let focus: Option<f64> = r.get(5)?;
            Ok(Row {
                path: path_from_bytes(&r.get::<_, Vec<u8>>(0)?),
                hash: r.get(1)?,
                mtime: r.get(2)?,
                taken: r.get(3)?,
                look: signature
                    .and_then(|s| Signature::try_from(s.as_slice()).ok())
                    .zip(focus)
                    .map(|(signature, focus)| Look {
                        signature,
                        focus: focus as f32,
                    }),
                camera: r.get(6)?,
                sequence: crate::sequence_of_columns(r.get(7)?, r.get(8)?),
                style_read: r.get::<_, i64>(9)? != 0,
                export: r.get(10)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    /// Keep these looks, each against the file's row at its path while
    /// the row's mtime is still the one the look was made from: a file
    /// that changed meanwhile keeps none, and is looked at again.
    pub fn keep_looks(&mut self, looks: &[(PathBuf, i64, Look)]) -> Result<()> {
        let tx = crate::index::begin(&mut self.conn)?;
        {
            let mut stmt = tx.prepare_cached(
                "INSERT OR REPLACE INTO looks (file, mtime, signature, focus) \
                 SELECT id, mtime, ?, ? FROM files WHERE path = ? AND mtime = ?",
            )?;
            for (path, mtime, look) in looks {
                stmt.execute(params![
                    look.signature.as_slice(),
                    f64::from(look.focus),
                    path_bytes(path),
                    mtime
                ])?;
            }
        }
        tx.commit()?;
        Ok(())
    }
}

/// What [`bursts_in`] found.
#[derive(Debug, Default)]
pub struct Found {
    /// Each burst's rows, the top first: the sharpest frame of a
    /// burst, the first shot of a bracket.
    pub bursts: Vec<Vec<Row>>,
    /// How many frames were looked at for the first time.
    pub looked: usize,
}

/// The bursts of one folder of the index (canonical): the looks it
/// lacks made from the files on `threads` threads and kept, then
/// [`group`]. A bracket's shots need no look, and none is made for
/// them, nor for a frame beside a shot that [`group`] passes over. A
/// frame `leave` says yes to (one already in a stack) is in none, and
/// splits a run it stands in. `beat` is called after each sequence read
/// of a row not read yet, on the calling thread, and after each preview
/// read, from the reading threads, so a caller can tell a long run from
/// one stuck on a file that stopped answering.
pub fn bursts_in(
    lib: &mut Library,
    folder: &Path,
    leave: &dyn Fn(&Path) -> bool,
    beat: &(dyn Fn() + Sync),
    threads: usize,
) -> Result<Found> {
    let mut rows = lib.burst_rows(folder)?;
    fill_unread_sequences(&mut rows, leave, beat);
    let stems: Vec<Option<String>> = rows
        .iter()
        .map(|r| crate::pairs::picture_stem(&r.path))
        .collect();
    // An export of ours, of any kind, beside a raw of its stem: the
    // raw's picture made again, of its time and its look, and no shot of
    // a burst. In none, and splitting none, as a frame with no time is;
    // no look is made for it.
    let raw_stems: HashSet<&str> = rows
        .iter()
        .zip(&stems)
        .filter(|(r, _)| greycard_core::decode::is_raw_path(&r.path))
        .filter_map(|(_, s)| s.as_deref())
        .collect();
    let aside: Vec<bool> = rows
        .iter()
        .zip(&stems)
        .map(|(r, s)| {
            r.export
                && !greycard_core::decode::is_raw_path(&r.path)
                && s.as_deref().is_some_and(|s| raw_stems.contains(s))
        })
        .collect();
    let shots: Vec<bool> = rows
        .iter()
        .map(|r| r.sequence.is_some() && !leave(&r.path))
        .collect();
    let shot_stems = shot_stems(
        shots
            .iter()
            .copied()
            .zip(stems.iter().map(|s| s.as_deref())),
    );
    let wanted: Vec<usize> = (0..rows.len())
        .filter(|&i| {
            rows[i].look.is_none()
                && rows[i].sequence.is_none()
                && !leave(&rows[i].path)
                && !aside[i]
                && !beside_a_shot(shots[i], stems[i].as_deref(), &shot_stems)
        })
        .collect();
    let made = read_looks(&rows, &wanted, beat, threads);
    let keep: Vec<(PathBuf, i64, Look)> = made
        .iter()
        .map(|(i, look)| (rows[*i].path.clone(), rows[*i].mtime, look.clone()))
        .collect();
    lib.keep_looks(&keep)?;
    let looked = made.len();
    for (i, look) in made {
        rows[i].look = Some(look);
    }
    let frames: Vec<Frame> = rows
        .iter()
        .zip(&aside)
        .map(|(r, &aside)| {
            let mut f = r.frame();
            if leave(&r.path) {
                f.look = None;
                f.shot = None;
            }
            if aside {
                f.taken = None;
            }
            f
        })
        .collect();
    let bursts: Vec<Vec<Row>> = group(&frames)
        .into_iter()
        .map(|b| b.frames.into_iter().map(|i| rows[i].clone()).collect())
        .collect();
    let brackets = bursts
        .iter()
        .filter(|b| b.first().is_some_and(|r| r.sequence.is_some()))
        .count();
    if brackets > 0 {
        log::info!(
            "{}: {brackets} of {} bursts are brackets",
            folder.display(),
            bursts.len()
        );
    }
    Ok(Found { bursts, looked })
}

/// The sequence of each row whose maker's tags the index has not read
/// yet (a library from before it kept them, until a pass over the
/// folder reads them), read from the file's head as the pass would and
/// not kept: the pass stays the one writer of the columns. A file that
/// will not say has none, at debug. Only a maker's raws that may say
/// are opened (`greycard_core::decode::may_have_sequence`), and rows
/// `leave` says yes to are not. `beat` is called after each read.
fn fill_unread_sequences(rows: &mut [Row], leave: &dyn Fn(&Path) -> bool, beat: &dyn Fn()) {
    for row in rows.iter_mut() {
        if row.style_read
            || !greycard_core::decode::may_have_sequence(&row.path)
            || leave(&row.path)
        {
            continue;
        }
        row.sequence = greycard_core::decode::sequence_path(&row.path).unwrap_or_else(|e| {
            log::debug!("{}: its sequence: {e}", row.path.display());
            None
        });
        beat();
    }
}

/// The looks of rows `wanted`, read on up to `threads` threads, `beat`
/// called after each; a file with no preview is left out.
fn read_looks(
    rows: &[Row],
    wanted: &[usize],
    beat: &(dyn Fn() + Sync),
    threads: usize,
) -> Vec<(usize, Look)> {
    let next = AtomicUsize::new(0);
    let out = Mutex::new(Vec::with_capacity(wanted.len()));
    std::thread::scope(|s| {
        for _ in 0..threads.clamp(1, wanted.len().max(1)) {
            s.spawn(|| {
                while let Some(&i) = wanted.get(next.fetch_add(1, Ordering::Relaxed)) {
                    match read_look(&rows[i].path) {
                        Some(look) => out.lock().expect("looks").push((i, look)),
                        None => log::debug!("{}: no preview to look at", rows[i].path.display()),
                    }
                    beat();
                }
            });
        }
    });
    let mut out = out.into_inner().expect("looks");
    out.sort_by_key(|(i, _)| *i);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A picture with detail at every scale: rings and a checker.
    fn scene(w: u32, h: u32, phase: f32) -> image::RgbImage {
        image::RgbImage::from_fn(w, h, |x, y| {
            let (fx, fy) = (x as f32, y as f32);
            let r = ((fx - w as f32 * 0.4).hypot(fy - h as f32 * 0.5) * 0.15 + phase).sin();
            let check = if (x / 8 + y / 8) % 2 == 0 {
                40.0
            } else {
                -40.0
            };
            let v = (128.0 + 70.0 * r + check).clamp(0.0, 255.0) as u8;
            image::Rgb([v, v.saturating_sub(10), v / 2 + 60])
        })
    }

    /// A box blur of radius `r`, twice: near enough to a lens's.
    fn blurred(img: &image::RgbImage, r: i64) -> image::RgbImage {
        let pass = |src: &image::RgbImage, dx: i64, dy: i64| {
            let (w, h) = (src.width() as i64, src.height() as i64);
            image::RgbImage::from_fn(w as u32, h as u32, |x, y| {
                let mut sum = [0u32; 3];
                for k in -r..=r {
                    let sx = (x as i64 + k * dx).clamp(0, w - 1) as u32;
                    let sy = (y as i64 + k * dy).clamp(0, h - 1) as u32;
                    for (s, v) in sum.iter_mut().zip(src.get_pixel(sx, sy).0) {
                        *s += u32::from(v);
                    }
                }
                let n = (2 * r + 1) as u32;
                image::Rgb(sum.map(|s| (s / n) as u8))
            })
        };
        let once = pass(&pass(img, 1, 0), 0, 1);
        pass(&pass(&once, 1, 0), 0, 1)
    }

    /// The sharp frame scores higher than its blur; the two are one
    /// burst by signature, and a picture of something else is not.
    #[test]
    fn the_sharp_frame_scores_higher_and_its_blur_is_near() {
        let sharp = scene(600, 400, 0.0);
        let soft = blurred(&sharp, 2);
        let (a, b) = (look_of(&sharp), look_of(&soft));
        assert!(a.focus > b.focus + 0.05, "{} against {}", a.focus, b.focus);
        let d = distance(&a.signature, &b.signature);
        assert!(d < 2.0, "{d}");
        assert!(near(&a.signature, &b.signature));
        // Brighter by a stop's worth of levels: still one burst.
        let brighter = image::RgbImage::from_fn(600, 400, |x, y| {
            image::Rgb(sharp.get_pixel(x, y).0.map(|v| v.saturating_add(20)))
        });
        assert!(near(&a.signature, &look_of(&brighter).signature));
        // Another picture: the scene turned over.
        let other =
            image::imageops::flip_vertical(&image::imageops::rotate180(&scene(600, 400, 2.0)));
        let d = distance(&a.signature, &look_of(&other).signature);
        assert!(d > 1.5 * NEAR, "{d}");
        // A flat picture has no focus, and a tiny one no Laplacian.
        let flat = image::RgbImage::from_pixel(64, 48, image::Rgb([90, 90, 90]));
        assert_eq!(look_of(&flat).focus, 0.0);
        assert_eq!(look_of(&image::RgbImage::new(2, 2)).focus, 0.0);
    }

    /// An ICC profile of sRGB's primaries under a gamma of `gamma`: the
    /// least a matrix profile is read by.
    fn gamma_profile(gamma: f64) -> Vec<u8> {
        let fixed = |v: f64| ((v * 65536.0).round() as i32).to_be_bytes();
        let xyz = |v: [f64; 3]| [b"XYZ \0\0\0\0".to_vec(), v.map(fixed).concat()].concat();
        let curve = [&b"para\0\0\0\0\0\0\0\0"[..], &fixed(gamma)].concat();
        let tags = [
            (b"rXYZ", xyz([0.4360, 0.2225, 0.0139])),
            (b"gXYZ", xyz([0.3851, 0.7169, 0.0971])),
            (b"bXYZ", xyz([0.1431, 0.0606, 0.7141])),
            (b"rTRC", curve.clone()),
            (b"gTRC", curve.clone()),
            (b"bTRC", curve),
        ];
        let mut out = vec![0u8; 128];
        out[16..24].copy_from_slice(b"RGB XYZ ");
        out.extend((tags.len() as u32).to_be_bytes());
        let mut at = 132 + tags.len() * 12;
        for (sig, data) in &tags {
            out.extend(*sig);
            out.extend((at as u32).to_be_bytes());
            out.extend((data.len() as u32).to_be_bytes());
            at += data.len();
        }
        out.extend(tags.iter().flat_map(|(_, data)| data));
        let size = (out.len() as u32).to_be_bytes();
        out[..4].copy_from_slice(&size);
        out
    }

    /// One picture scores and looks alike however its file codes it: as
    /// sRGB's samples, as linear floats, and under a profile of another
    /// curve. Within a level of the signature's 255 and 0.002 of the
    /// score, for the rounding to 8 and 16 bits on the way.
    #[test]
    fn a_picture_is_judged_by_its_color_not_its_coding() {
        use greycard_core::color::srgb_decode;
        let dir = crate::index::tests::scratch("look-color");
        let scene = scene(600, 400, 0.0);
        let linear = |v: u8| srgb_decode(f32::from(v) / 255.0);
        let (png, float, gamma) = (
            dir.join("srgb.png"),
            dir.join("float.tif"),
            dir.join("gamma.tif"),
        );
        scene.save(&png).unwrap();
        image::Rgb32FImage::from_fn(600, 400, |x, y| {
            image::Rgb(scene.get_pixel(x, y).0.map(linear))
        })
        .save(&float)
        .unwrap();
        let samples: Vec<u16> = scene
            .as_raw()
            .iter()
            .map(|&v| (linear(v).powf(1.0 / 1.8) * 65535.0).round() as u16)
            .collect();
        greycard_core::exif::write_rgb16_tiff(
            std::fs::File::create(&gamma).unwrap(),
            600,
            400,
            &samples,
            Some(&gamma_profile(1.8)),
            None,
        )
        .unwrap();

        let want = read_look(&png).unwrap();
        assert!(want.focus > 0.1 && want.focus < 0.9, "{}", want.focus);
        let mut off = Vec::new();
        for path in [&float, &gamma] {
            let name = path.file_name().unwrap().to_string_lossy();
            let got = read_look(path).unwrap();
            assert_eq!(crate::score::read_focus(path), Some(got.focus), "{name}");
            let cell = want
                .signature
                .iter()
                .zip(&got.signature)
                .map(|(a, b)| a.abs_diff(*b))
                .max()
                .unwrap();
            if cell > 1 || (got.focus - want.focus).abs() > 0.002 {
                off.push(format!(
                    "{name}: focus {} for {}, a cell {cell} levels off",
                    got.focus, want.focus
                ));
            }
        }
        assert!(off.is_empty(), "{off:#?}");
    }

    fn sig(v: u8) -> Signature {
        let mut s = [0u8; SIDE * SIDE];
        for (i, c) in s.iter_mut().enumerate() {
            *c = if (i + v as usize).is_multiple_of(3) {
                200
            } else {
                30
            };
        }
        s
    }

    fn frame(taken: i64, scene: u8, focus: f32) -> Frame {
        Frame {
            taken: Some(taken),
            look: Some(Look {
                signature: sig(scene),
                focus,
            }),
            shot: None,
            stem: None,
        }
    }

    #[test]
    fn a_burst_is_close_in_time_and_alike() {
        let frames = vec![
            // A burst of three, the middle sharpest.
            frame(100, 0, 5.0),
            frame(101, 0, 9.0),
            frame(103, 0, 7.0),
            // Three seconds on: a burst of its own with the next.
            frame(106, 0, 1.0),
            frame(106, 0, 1.0),
            // Within the gap but another picture.
            frame(107, 1, 1.0),
            // Alone.
            frame(200, 0, 1.0),
        ];
        let got: Vec<Vec<usize>> = group(&frames).into_iter().map(|b| b.frames).collect();
        // The sharpest first, the rest in time; a tie keeps the first.
        assert_eq!(got, vec![vec![1, 0, 2], vec![3, 4]]);
    }

    #[test]
    fn a_frame_without_a_look_or_a_time_splits_or_stays_out() {
        let mut frames = vec![
            frame(10, 0, 1.0),
            frame(11, 0, 1.0),
            // Already stacked, or no preview: the run breaks here.
            Frame {
                taken: Some(12),
                look: None,
                shot: None,
                stem: None,
            },
            frame(13, 0, 1.0),
            frame(14, 0, 2.0),
            // No time: in nothing, and not in the way either.
            Frame {
                taken: None,
                ..frame(0, 0, 1.0)
            },
        ];
        let got: Vec<Vec<usize>> = group(&frames).into_iter().map(|b| b.frames).collect();
        assert_eq!(got, vec![vec![0, 1], vec![4, 3]]);
        // Given out of order: sorted by time, a same-second pair in the
        // order given.
        frames.swap(0, 1);
        frames.reverse();
        let got: Vec<Vec<usize>> = group(&frames).into_iter().map(|b| b.frames).collect();
        assert_eq!(got, vec![vec![4, 5], vec![1, 2]]);
        assert!(group(&[]).is_empty());
    }

    /// Shot `n` of a focus bracket by `body`, with a look of its own.
    fn shot(taken: i64, body: &str, n: u16, scene: u8, focus: f32) -> Frame {
        use greycard_core::decode::{Bracket, Sequence};
        Frame {
            shot: Some(Shot {
                body: body.to_string(),
                sequence: Sequence {
                    bracket: Bracket::Focus,
                    shot: n,
                },
            }),
            ..frame(taken, scene, focus)
        }
    }

    fn grouped(frames: &[Frame]) -> Vec<Vec<usize>> {
        group(frames).into_iter().map(|b| b.frames).collect()
    }

    const OM1: &str = "OM Digital Solutions OM-1";

    #[test]
    fn a_focus_bracket_is_one_stack_in_shot_order() {
        // Ten seconds apart, no two alike, shot 4 the sharpest.
        let frames: Vec<Frame> = (1..=5u16)
            .map(|n| {
                let focus = if n == 4 { 9.0 } else { f32::from(n) };
                shot(100 + 10 * i64::from(n), OM1, n, n as u8, focus)
            })
            .collect();
        assert_eq!(grouped(&frames), [[0, 1, 2, 3, 4]]);
    }

    #[test]
    fn a_gap_a_restart_or_a_left_frame_splits_a_bracket() {
        let run = |shots: &[(i64, u16)]| -> Vec<Frame> {
            shots
                .iter()
                .map(|&(t, n)| shot(t, OM1, n, 0, 1.0))
                .collect()
        };
        // A frame deleted in camera.
        let gap = run(&[(100, 1), (100, 2), (101, 4), (101, 5)]);
        assert_eq!(grouped(&gap), [[0, 1], [2, 3]]);
        // Two brackets in one second.
        let restart = run(&[(100, 1), (100, 2), (100, 3), (100, 1), (100, 2)]);
        assert_eq!(grouped(&restart), [vec![0, 1, 2], vec![3, 4]]);
        // Shot 3 already in a stack: no shot and no look.
        let mut left = run(&[(100, 1), (100, 2), (101, 3), (101, 4), (101, 5)]);
        left[2].shot = None;
        left[2].look = None;
        assert_eq!(grouped(&left), [[0, 1], [3, 4]]);
        // Its first shots deleted.
        let late = run(&[(100, 3), (100, 4), (101, 5)]);
        assert_eq!(grouped(&late), [[0, 1, 2]]);
        // A run needs two.
        assert!(grouped(&run(&[(100, 1)])).is_empty());
    }

    #[test]
    fn a_bracket_and_its_neighbors_never_share() {
        // A frame alike and within the gap on each side.
        let frames = vec![
            frame(100, 0, 1.0),
            shot(101, OM1, 1, 0, 1.0),
            shot(102, OM1, 2, 0, 1.0),
            frame(103, 0, 1.0),
        ];
        assert_eq!(grouped(&frames), [[1, 2]]);
        // A burst on each side: each by today's rule.
        let frames = vec![
            frame(98, 0, 1.0),
            frame(99, 0, 5.0),
            shot(100, OM1, 1, 0, 1.0),
            shot(100, OM1, 2, 0, 9.0),
            shot(101, OM1, 3, 0, 1.0),
            frame(102, 0, 1.0),
            frame(103, 0, 1.0),
        ];
        assert_eq!(grouped(&frames), [vec![1, 0], vec![2, 3, 4], vec![5, 6]]);
    }

    #[test]
    fn a_shots_jpeg_shown_apart_neither_joins_nor_splits() {
        // P1.JPG, P1.ORF, P2.JPG, ... in name order, each JPEG alike
        // and within the gap.
        let named = |f: Frame, stem: &str| Frame {
            stem: Some(stem.to_string()),
            ..f
        };
        let mut frames = Vec::new();
        for n in 1..=5u16 {
            let stem = format!("p{n}");
            frames.push(named(frame(100, 0, 9.0), &stem));
            frames.push(named(shot(100, OM1, n, 0, 1.0), &stem));
        }
        assert_eq!(grouped(&frames), [[1, 3, 5, 7, 9]]);
        // A JPEG of another name between two shots still splits them.
        frames[4].stem = Some("q".to_string());
        assert_eq!(grouped(&frames), [vec![1, 3], vec![5, 7, 9]]);
        // Two frames alike in one second with a shot's JPEG between
        // them, unlike both; the shot itself in no run (no time). While
        // it is a shot, its JPEG is passed over and the two stack.
        let mut raw = named(shot(100, OM1, 3, 0, 1.0), "p3");
        raw.taken = None;
        let between = |raw: Frame| {
            vec![
                frame(100, 0, 1.0),
                named(frame(100, 1, 1.0), "p3"),
                frame(100, 0, 1.0),
                raw,
            ]
        };
        assert_eq!(grouped(&between(raw.clone())), [[0, 2]]);
        // The shot left out (already stacked): its JPEG is a frame
        // like any other, and splits the two.
        raw.shot = None;
        raw.look = None;
        assert!(grouped(&between(raw)).is_empty());
    }

    #[test]
    fn two_bodies_shots_do_not_join() {
        let frames = vec![
            shot(100, OM1, 1, 0, 1.0),
            shot(100, OM1, 2, 0, 1.0),
            shot(100, "OM Digital Solutions OM-5", 3, 0, 1.0),
        ];
        assert_eq!(grouped(&frames), [[0, 1]]);
    }

    #[test]
    fn a_shot_with_no_time_is_in_none() {
        let mut frames: Vec<Frame> = (1..=5u16).map(|n| shot(100, OM1, n, 0, 1.0)).collect();
        frames[2].taken = None;
        assert_eq!(grouped(&frames), [[0, 1], [3, 4]]);
    }

    #[test]
    fn same_second_shots_keep_the_order_given() {
        // One bracket ends and the next starts in second 101, the
        // frames in name order: by shot number, 1 and 2 would come
        // ahead of 5 and 6 and split both.
        let frames = vec![
            shot(100, OM1, 4, 0, 1.0),
            shot(101, OM1, 5, 0, 1.0),
            shot(101, OM1, 6, 0, 1.0),
            shot(101, OM1, 1, 0, 1.0),
            shot(101, OM1, 2, 0, 1.0),
            shot(102, OM1, 3, 0, 1.0),
        ];
        assert_eq!(grouped(&frames), [[0, 1, 2], [3, 4, 5]]);
    }

    /// A bracket shot raw and JPEG, the JPEGs shown apart: the raws one
    /// burst, the JPEGs in none and never looked at, and only the raws'
    /// heads read for their sequence, a beat after each.
    #[test]
    fn bursts_in_passes_over_a_brackets_jpegs() {
        use greycard_core::testing::olympus_head_with;
        let dir = crate::index::tests::scratch("bursts-bracket-jpegs");
        let shoot = dir.join("shoot");
        std::fs::create_dir_all(&shoot).unwrap();
        let (area, whole) = ([8, 8, 5184, 3888], [0, 0, 5183, 3887]);
        for n in 1..=5u16 {
            std::fs::write(
                shoot.join(format!("P{n}.ORF")),
                olympus_head_with(1, area, whole, Some(&[5, n, 64, 0, 4, 39])),
            )
            .unwrap();
            scene(64, 48, 0.0)
                .save(shoot.join(format!("P{n}.JPG")))
                .unwrap();
        }
        let mut lib = Library::open(&dir.join("library.sqlite")).unwrap();
        lib.set_jpegs_apart(true);
        lib.index_tree(&shoot, &mut |_| {}).unwrap();
        // Every frame in one second, its maker's tags unread.
        lib.conn
            .execute_batch(
                "UPDATE files SET make = 'OM Digital Solutions', \
                 camera = 'OM Digital Solutions OM-1', style_read = 0, \
                 taken = '2026-12-09 10:00:00';",
            )
            .unwrap();
        let beats = AtomicUsize::new(0);
        let beat = || {
            beats.fetch_add(1, Ordering::Relaxed);
        };
        let found = bursts_in(&mut lib, &shoot, &|_| false, &beat, 2).unwrap();
        let names: Vec<Vec<String>> = found
            .bursts
            .iter()
            .map(|b| {
                b.iter()
                    .map(|r| r.path.file_name().unwrap().to_string_lossy().into_owned())
                    .collect()
            })
            .collect();
        assert_eq!(names, [["P1.ORF", "P2.ORF", "P3.ORF", "P4.ORF", "P5.ORF"]]);
        assert_eq!(found.looked, 0);
        assert_eq!(beats.load(Ordering::Relaxed), 5);
        drop(lib);
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// The file names of each burst found.
    fn names_of(found: &Found) -> Vec<Vec<String>> {
        let name = |r: &Row| r.path.file_name().unwrap().to_string_lossy().into_owned();
        found
            .bursts
            .iter()
            .map(|b| b.iter().map(name).collect())
            .collect()
    }

    /// A TIFF beside each raw of a bracket, a frame of its own to the
    /// index, splits it no more than a JPEG does and is never looked at.
    #[test]
    fn bursts_in_passes_over_a_brackets_tiffs() {
        use greycard_core::testing::olympus_head_with;
        let dir = crate::index::tests::scratch("bursts-bracket-tiffs");
        let shoot = dir.join("shoot");
        std::fs::create_dir_all(&shoot).unwrap();
        let (area, whole) = ([8, 8, 5184, 3888], [0, 0, 5183, 3887]);
        for n in 1..=3u16 {
            std::fs::write(
                shoot.join(format!("P{n}.ORF")),
                olympus_head_with(1, area, whole, Some(&[5, n, 64, 0, 4, 39])),
            )
            .unwrap();
            scene(64, 48, 0.0)
                .save(shoot.join(format!("P{n}.TIF")))
                .unwrap();
        }
        let mut lib = Library::open(&dir.join("library.sqlite")).unwrap();
        lib.index_tree(&shoot, &mut |_| {}).unwrap();
        lib.conn
            .execute_batch(
                "UPDATE files SET make = 'OM Digital Solutions', \
                 camera = 'OM Digital Solutions OM-1', style_read = 0, \
                 taken = '2026-12-09 10:00:00';",
            )
            .unwrap();
        assert_eq!(lib.burst_rows(&shoot).unwrap().len(), 6);
        let found = bursts_in(&mut lib, &shoot, &|_| false, &|| {}, 2).unwrap();
        assert_eq!(names_of(&found), [["P1.ORF", "P2.ORF", "P3.ORF"]]);
        assert_eq!(found.looked, 0);
        drop(lib);
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// An export of ours as a TIFF or a PNG beside its raw is in no
    /// burst and splits none, as one named as the camera's JPEG is.
    #[test]
    fn a_tiff_or_png_export_beside_its_raw_joins_no_burst() {
        use greycard_core::testing::exports;
        let dir = crate::index::tests::scratch("bursts-export-kinds");
        let shoot = dir.join("shoot");
        std::fs::create_dir_all(&shoot).unwrap();
        for name in ["P1.CR3", "P2.CR3", "P3.CR3"] {
            std::fs::write(shoot.join(name), b"not a raw").unwrap();
        }
        exports::write_later(&shoot.join("P1.tif"), &exports::marked_tiff("P1.CR3"));
        exports::write_later(&shoot.join("P2.png"), &exports::marked_png("P2.CR3"));
        let mut lib = Library::open(&dir.join("library.sqlite")).unwrap();
        lib.index_tree(&shoot, &mut |_| {}).unwrap();
        lib.conn
            .execute_batch("UPDATE files SET taken = '2026-12-09 10:00:00';")
            .unwrap();
        let rows = lib.burst_rows(&shoot).unwrap();
        assert_eq!(rows.iter().filter(|r| r.export).count(), 2);
        // One look for all, as an export has its raw's.
        let look = Look {
            signature: sig(0),
            focus: 1.0,
        };
        let looks: Vec<(PathBuf, i64, Look)> = rows
            .iter()
            .map(|r| (r.path.clone(), r.mtime, look.clone()))
            .collect();
        lib.keep_looks(&looks).unwrap();
        let found = bursts_in(&mut lib, &shoot, &|_| false, &|| {}, 2).unwrap();
        assert_eq!(names_of(&found), [["P1.CR3", "P2.CR3", "P3.CR3"]]);
        drop(lib);
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// Issue 469: an export of ours named as the camera's JPEG beside its
    /// raw, of the raw's time and look, is a frame the index lists, in
    /// no burst and splitting none; the raws either side of it are one.
    #[test]
    fn an_export_of_ours_beside_its_raw_joins_no_burst() {
        use greycard_core::testing::exports;
        let dir = crate::index::tests::scratch("bursts-export");
        let shoot = dir.join("shoot");
        std::fs::create_dir_all(&shoot).unwrap();
        for name in ["P1.CR3", "P2.CR3"] {
            std::fs::write(shoot.join(name), b"not a raw").unwrap();
        }
        exports::write_later(&shoot.join("P1.jpg"), &exports::marked_jpeg("P1.CR3"));
        let mut lib = Library::open(&dir.join("library.sqlite")).unwrap();
        lib.index_tree(&shoot, &mut |_| {}).unwrap();
        lib.conn
            .execute_batch("UPDATE files SET taken = '2026-12-09 10:00:00';")
            .unwrap();
        let rows = lib.burst_rows(&shoot).unwrap();
        let names: Vec<String> = rows
            .iter()
            .map(|r| r.path.file_name().unwrap().to_string_lossy().into_owned())
            .collect();
        assert_eq!(names, ["P1.CR3", "P1.jpg", "P2.CR3"], "the export a frame");
        assert!(rows[1].export);
        // One look for all three, as the export of the first would have.
        let looks: Vec<(PathBuf, i64, Look)> = rows
            .iter()
            .map(|r| {
                let look = Look {
                    signature: sig(0),
                    focus: 1.0,
                };
                (r.path.clone(), r.mtime, look)
            })
            .collect();
        lib.keep_looks(&looks).unwrap();
        let found = bursts_in(&mut lib, &shoot, &|_| false, &|| {}, 2).unwrap();
        let names: Vec<Vec<String>> = found
            .bursts
            .iter()
            .map(|b| {
                b.iter()
                    .map(|r| r.path.file_name().unwrap().to_string_lossy().into_owned())
                    .collect()
            })
            .collect();
        assert_eq!(names, [["P1.CR3", "P2.CR3"]]);
        assert_eq!(found.looked, 0);
        // A raw with the mark on its row (a DNG of ours) is a raw still,
        // and a shot of the burst.
        lib.conn
            .execute_batch("UPDATE files SET made_from = 'P1.CR3' WHERE name = 'P2.CR3';")
            .unwrap();
        let found = bursts_in(&mut lib, &shoot, &|_| false, &|| {}, 2).unwrap();
        let names: Vec<Vec<String>> = found
            .bursts
            .iter()
            .map(|b| {
                b.iter()
                    .map(|r| r.path.file_name().unwrap().to_string_lossy().into_owned())
                    .collect()
            })
            .collect();
        assert_eq!(names, [["P1.CR3", "P2.CR3"]], "the marked raw a shot");
        drop(lib);
    }

    /// Five shots of a bracket far apart, whose heads hold no preview:
    /// one burst in shot order, no look made, read from the files' heads
    /// before a pass has filled the columns and from the columns after.
    #[test]
    fn bursts_in_stacks_a_bracket_without_reading_its_previews() {
        use greycard_core::testing::olympus_head_with;
        let dir = crate::index::tests::scratch("bursts-bracket");
        let shoot = dir.join("shoot");
        std::fs::create_dir_all(&shoot).unwrap();
        let (area, whole) = ([8, 8, 5184, 3888], [0, 0, 5183, 3887]);
        let paths: Vec<PathBuf> = (1..=5).map(|n| shoot.join(format!("P{n}.ORF"))).collect();
        for (n, p) in (1..=5u16).zip(&paths) {
            std::fs::write(
                p,
                olympus_head_with(1, area, whole, Some(&[5, n, 64, 0, 4, 39])),
            )
            .unwrap();
        }
        let mut lib = Library::open(&dir.join("library.sqlite")).unwrap();
        lib.index_tree(&shoot, &mut |_| {}).unwrap();
        // The heads are no raws the decoder opens: their make and time
        // set here, a minute apart, and their maker's tags unread.
        let unread = |lib: &Library| {
            lib.conn
                .execute_batch(
                    "UPDATE files SET make = 'OM Digital Solutions', \
                     camera = 'OM Digital Solutions OM-1', style_read = 0, \
                     taken = '2026-12-09 10:0' || substr(name, 2, 1) || ':00';",
                )
                .unwrap();
        };
        unread(&lib);
        let columns = |lib: &Library| -> Vec<(Option<String>, Option<i64>)> {
            lib.conn
                .prepare("SELECT bracket, shot FROM files ORDER BY name")
                .unwrap()
                .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
                .unwrap()
                .collect::<rusqlite::Result<_>>()
                .unwrap()
        };
        let names = |found: &Found| -> Vec<Vec<String>> {
            found
                .bursts
                .iter()
                .map(|b| {
                    b.iter()
                        .map(|r| r.path.file_name().unwrap().to_string_lossy().into_owned())
                        .collect()
                })
                .collect()
        };
        let all = [["P1.ORF", "P2.ORF", "P3.ORF", "P4.ORF", "P5.ORF"]];

        // Before a pass: read from the heads, and not kept.
        let found = bursts_in(&mut lib, &shoot, &|_| false, &|| {}, 2).unwrap();
        assert_eq!(names(&found), all);
        assert_eq!(found.looked, 0);
        assert!(columns(&lib).iter().all(|c| *c == (None, None)));

        // After: from the columns.
        lib.index_tree(&shoot, &mut |_| {}).unwrap();
        assert_eq!(
            columns(&lib),
            (1..=5)
                .map(|n| (Some("focus".to_string()), Some(n)))
                .collect::<Vec<_>>()
        );
        let found = bursts_in(&mut lib, &shoot, &|_| false, &|| {}, 2).unwrap();
        assert_eq!(names(&found), all);
        assert_eq!(found.looked, 0);
        assert!(found.bursts[0].iter().all(|r| r.style_read));

        // Shot 3 already in a stack.
        let third = paths[2].clone();
        let found = bursts_in(&mut lib, &shoot, &|p| p == third, &|| {}, 2).unwrap();
        assert_eq!(names(&found), [["P1.ORF", "P2.ORF"], ["P4.ORF", "P5.ORF"]]);

        // Shot 3 rewritten as a single shot: out of the bracket after
        // the next pass.
        std::fs::write(
            &third,
            olympus_head_with(1, area, whole, Some(&[0, 0, 0, 0, 0, 1])),
        )
        .unwrap();
        let later = std::time::SystemTime::now() + std::time::Duration::from_secs(5);
        std::fs::File::options()
            .write(true)
            .open(&third)
            .unwrap()
            .set_modified(later)
            .unwrap();
        lib.index_tree(&shoot, &mut |_| {}).unwrap();
        unread(&lib);
        lib.index_tree(&shoot, &mut |_| {}).unwrap();
        assert_eq!(columns(&lib)[2], (None, None));
        let found = bursts_in(&mut lib, &shoot, &|_| false, &|| {}, 2).unwrap();
        assert_eq!(names(&found), [["P1.ORF", "P2.ORF"], ["P4.ORF", "P5.ORF"]]);
        drop(lib);
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// A schema 12 library gains the looks table in place, its rows
    /// kept; a look is read back while the file's mtime holds and not
    /// after, and goes with its row.
    #[test]
    fn the_looks_table_comes_with_schema_13() {
        use crate::fixture::{R5, write_frame};
        let dir = crate::index::tests::scratch("looks");
        let shoot = dir.join("shoot");
        std::fs::create_dir_all(&shoot).unwrap();
        let db = dir.join("library.sqlite");
        let (a, b) = (shoot.join("a.tif"), shoot.join("b.tif"));
        write_frame(&a, &R5, 1);
        write_frame(&b, &R5, 2);
        {
            let mut lib = Library::open(&db).unwrap();
            lib.index_tree(&shoot, &mut |_| {}).unwrap();
            lib.conn
                .execute_batch(
                    "DROP TABLE looks; ALTER TABLE files DROP COLUMN focus; \
                     PRAGMA user_version = 12;",
                )
                .unwrap();
        }
        let mut lib = Library::open(&db).unwrap();
        let version: i32 = lib
            .conn
            .query_row("PRAGMA user_version", [], |r| r.get(0))
            .unwrap();
        assert_eq!(version, crate::SCHEMA_VERSION);
        let rows = lib.burst_rows(&shoot).unwrap();
        assert_eq!(rows.len(), 2, "the rows kept");
        assert!(rows.iter().all(|r| r.look.is_none()));
        assert_eq!(rows[0].taken.as_deref(), Some("2024-08-24 15:32:39"));

        // Made once, read back.
        let beats = AtomicUsize::new(0);
        let beat = || {
            beats.fetch_add(1, Ordering::Relaxed);
        };
        let found = bursts_in(&mut lib, &shoot, &|_| false, &beat, 2).unwrap();
        assert_eq!(found.looked, 2);
        assert_eq!(beats.into_inner(), 2, "a beat a preview read");
        assert_eq!(found.bursts.len(), 1, "one second, one picture");
        let again = bursts_in(&mut lib, &shoot, &|_| false, &|| {}, 2).unwrap();
        assert_eq!(again.looked, 0);
        assert_eq!(found.bursts, again.bursts);
        // A frame left out is in none.
        let left = bursts_in(&mut lib, &shoot, &|p| p == a, &|| {}, 2).unwrap();
        assert!(left.bursts.is_empty());

        // The file rewritten: its look is stale until made again.
        write_frame(&b, &R5, 3);
        let later = std::time::SystemTime::now() + std::time::Duration::from_secs(5);
        std::fs::File::options()
            .write(true)
            .open(&b)
            .unwrap()
            .set_modified(later)
            .unwrap();
        lib.index_tree(&shoot, &mut |_| {}).unwrap();
        let rows = lib.burst_rows(&shoot).unwrap();
        assert!(rows[0].look.is_some() && rows[1].look.is_none());
        // Gone with its row.
        std::fs::remove_file(&a).unwrap();
        lib.index_tree(&shoot, &mut |_| {}).unwrap();
        lib.prune_missing().unwrap();
        let count = |sql: &str| -> i64 { lib.conn.query_row(sql, [], |r| r.get(0)).unwrap() };
        assert_eq!(
            count("SELECT count(*) FROM looks WHERE file NOT IN (SELECT id FROM files)"),
            0,
            "a's went with its row"
        );
        assert_eq!(
            count("SELECT count(*) FROM looks"),
            1,
            "b's stale one waits"
        );
        drop(lib);
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// The consecutive frames of a folder of raws, as the rule sees
    /// them: the seconds between, the signatures' distance, and each
    /// focus score. For setting [`NEAR`] on real bursts:
    /// `GREYCARD_BURSTS=<folder> cargo test -p greycard-library
    /// measure_bursts -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn measure_bursts() {
        let Ok(dir) = std::env::var("GREYCARD_BURSTS") else {
            return;
        };
        let dir = crate::canonical(Path::new(&dir)).unwrap();
        let scratch = crate::index::tests::scratch("measure-bursts");
        let mut lib = Library::open(&scratch.join("library.sqlite")).unwrap();
        lib.index_tree(&dir, &mut |_| {}).unwrap();
        let rows = lib.burst_rows(&dir).unwrap();
        let mut last: Option<(&Row, Option<i64>, Look)> = None;
        for row in &rows {
            let started = std::time::Instant::now();
            let name = row.path.file_name().unwrap().to_string_lossy();
            let Some(look) = read_look(&row.path) else {
                println!("{name}: no preview");
                continue;
            };
            let ms = started.elapsed().as_millis();
            let taken = row.frame().taken;
            if let Some((lr, lt, ll)) = &last {
                println!(
                    "{} -> {name}: {:?} s, distance {:.2}",
                    lr.path.file_name().unwrap().to_string_lossy(),
                    taken.zip(*lt).map(|(a, b)| a - b),
                    distance(&ll.signature, &look.signature)
                );
            }
            println!("{name}: focus {:.1} ({ms} ms)", look.focus);
            last = Some((row, taken, look));
        }
        drop(lib);
        greycard_core::testing::remove_dir_retry(&scratch);
    }

    /// What the focus score costs over a folder: a fresh pass, which
    /// scores nothing; the scorer after it; and the bytes read, the
    /// pass and the scorer apart, with the folder taken for a network
    /// mount's. `GREYCARD_FOCUS_PASS=<folder> cargo test -p
    /// greycard-library --release measure_focus_pass -- --ignored
    /// --nocapture`.
    #[test]
    #[ignore]
    fn measure_focus_pass() {
        let Ok(dir) = std::env::var("GREYCARD_FOCUS_PASS") else {
            return;
        };
        let dir = crate::canonical(Path::new(&dir)).unwrap();
        // Bytes this process has read, cached or not.
        let read = || -> u64 {
            std::fs::read_to_string("/proc/self/io")
                .unwrap()
                .lines()
                .find_map(|l| l.strip_prefix("rchar: "))
                .unwrap()
                .trim()
                .parse()
                .unwrap()
        };
        for far in [false, true] {
            let scratch = crate::index::tests::scratch("measure-focus-pass");
            let mut lib = Library::open(&scratch.join("library.sqlite")).unwrap();
            if far {
                lib.set_network(|_| true, Default::default());
            }
            let (bytes, started) = (read(), std::time::Instant::now());
            let report = lib.index_tree(&dir, &mut |_| {}).unwrap();
            let pass = (started.elapsed().as_secs_f64(), read() - bytes);
            let (bytes, started) = (read(), std::time::Instant::now());
            let scored =
                crate::score::score(&mut lib, crate::score::THREADS, &|| false, &mut |_| {})
                    .unwrap()
                    .scored;
            let scoring = (started.elapsed().as_secs_f64(), read() - bytes);
            println!(
                "{}: pass {:.2} s, {} MB, {} added; scorer {:.2} s, {} MB, {scored} scored",
                if far { "network" } else { "local" },
                pass.0,
                pass.1 >> 20,
                report.added,
                scoring.0,
                scoring.1 >> 20,
            );
            if !far {
                let mut stmt = lib
                    .conn
                    .prepare("SELECT name, focus FROM files ORDER BY focus DESC")
                    .unwrap();
                let rows = stmt
                    .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, f64>(1)?)))
                    .unwrap();
                for row in rows {
                    let (name, focus) = row.unwrap();
                    println!("{name}: {focus:.3}");
                }
            }
            drop(lib);
            greycard_core::testing::remove_dir_retry(&scratch);
        }
    }
}
