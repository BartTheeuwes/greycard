//! The learned denoiser's answers kept on disk, so a frame pays the
//! network once and not once a session. Each answer is a linear DNG
//! through `greycard_core::dng`: camera RGB, the color tags of the
//! frame it came from, so it is also a file any raw editor opens. The
//! design is in the notes, §37.
//!
//! The key is what the network was given: the prepared samples
//! themselves, their size and pattern, the gains and ceiling they
//! carry, the noise model, the model's identity, whether the fp16
//! file ran ([`Runs`]), and the tiling. Any
//! change upstream (the white balance, the highlights, a hot pixel
//! setting) changes the samples and so the key; nothing has to
//! enumerate the settings. Hashing 24 MP costs tens of milliseconds.
//!
//! The samples in the file are camera native, the gains divided out,
//! scaled to fit under the white level with `BaselineExposure` saying
//! by how much; reading back undoes both with the gains and ceiling of
//! the prepared frame the key was made from, which the key guarantees
//! are the ones the file was written under.

use std::path::{Path, PathBuf};
use std::time::SystemTime;

use greycard_core::CameraImage;
use greycard_core::develop::Prepared;
use greycard_core::dng::{LinearDngOptions, write_linear_dng};
use greycard_core::raw::{RawFrame, Samples, SensorLayout};
use rayon::prelude::*;

use crate::denoise::{Runs, Tier, Tiling};
use crate::registry::Model;
use crate::runtime::Provider;
use crate::store::{self, Store};

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error(transparent)]
    Store(#[from] store::Error),
    #[error("{0}")]
    Io(#[from] std::io::Error),
    #[error("{0}")]
    Core(#[from] greycard_core::Error),
}

pub type Result<T> = std::result::Result<T, Error>;

/// What the disk holds at most, before the oldest answers go. A 24 MP
/// answer is about 70 MB compressed.
pub const DEFAULT_BUDGET: u64 = 8 << 30;

/// What an fp16 answer's key carries: raise its number when what makes
/// an fp16 answer changes, so none made before is read again. 1: the
/// strict tile checks and the run at fp32 of a tile they refuse.
pub const FP16_KEY: &str = "fp16-checked-1";

/// What an fp32 answer's key carries on a Mac, where answers of the
/// fp16 file made before [`FP16_KEY`] were kept under the fp32 key;
/// nothing elsewhere, where fp16 never ran.
pub const FP32_KEY_MAC: Option<&str> = if cfg!(target_os = "macos") {
    Some("fp32-after-fp16-checked-1")
} else {
    None
};

/// The identity of an answer: a hash of everything the network saw.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Key(u64);

impl Key {
    /// The file's stem.
    pub fn name(self) -> String {
        format!("{:016x}", self.0)
    }
}

/// The answers on disk.
#[derive(Debug, Clone)]
pub struct Cache {
    dir: PathBuf,
    budget: u64,
}

impl Cache {
    /// The user's cache: `denoise` beside the cache's model store, so
    /// `~/.cache/greycard/denoise` on Linux, wherever the models are
    /// kept.
    pub fn user() -> Result<Self> {
        let store = Store::default_user()?;
        let base = store
            .root()
            .parent()
            .map(Path::to_path_buf)
            .unwrap_or_else(|| store.root().to_path_buf());
        Ok(Self::at(base.join("denoise")))
    }

    pub fn at(dir: PathBuf) -> Self {
        Self {
            dir,
            budget: DEFAULT_BUDGET,
        }
    }

    pub fn with_budget(self, budget: u64) -> Self {
        Self { budget, ..self }
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// The key of `model`'s answer for `prepared`, cut by `tiling`, made
    /// as `runs` says: with the tier's fp16 file in place of its own
    /// (Core ML's, [`crate::registry::core_ml_file`]) or not, as it is
    /// now ([`Runs::fp16`]). The provider is not in it: their answers
    /// stand in for each other, as they always have, so the step down
    /// to the CPU or the race between Core ML and WebGPU misses nothing.
    ///
    /// An fp16 answer and an fp32 one never stand in for each other. An
    /// fp16 key carries [`FP16_KEY`], an fp32 one nothing more than it
    /// always did, so the fp32 answers kept before keep being read;
    /// except on a Mac ([`FP32_KEY_MAC`]), the only place fp16 ran,
    /// whose fp16 answers before the tiles were checked as strictly
    /// were kept under the same keys as its fp32 ones and cannot be told
    /// from them: none of those is read again.
    pub fn key(model: &Model, tiling: Tiling, runs: Runs, prepared: &Prepared) -> Key {
        let mut h = Hasher::default();
        h.str(model.id);
        for f in model.files {
            h.str(f.sha256);
        }
        match (runs.fp16(), FP32_KEY_MAC) {
            (true, _) => h.str(FP16_KEY),
            (false, Some(mark)) => h.str(mark),
            (false, None) => {}
        }
        h.word(tiling.tile as u64);
        h.word(tiling.margin as u64);
        h.word(prepared.width as u64);
        h.word(prepared.height as u64);
        match &prepared.pattern {
            Some(p) => h.str(&format!("{p:?}")),
            None => h.word(0),
        }
        for g in prepared.gains {
            h.word(g.to_bits().into());
        }
        h.word(prepared.ceiling.to_bits().into());
        // Only where there is any, so every other frame keeps its
        // answers: an answer's white is read back through it.
        if prepared.headroom != 1.0 {
            h.str("headroom");
            h.word(prepared.headroom.to_bits().into());
        }
        match prepared.noise_model() {
            Some(m) => {
                for v in m.a.iter().chain(&m.b) {
                    h.word(v.to_bits().into());
                }
            }
            None => h.word(0),
        }
        h.floats(&prepared.samples);
        Key(h.finish())
    }

    pub fn path(&self, key: Key) -> PathBuf {
        self.dir.join(format!("{}.dng", key.name()))
    }

    /// Where the provider `model`'s last load settled on is kept
    /// ([`Cache::keep_runs`]).
    fn runs_path(&self, model: &Model) -> PathBuf {
        self.dir.join("runs").join(format!("{}.txt", model.id))
    }

    /// Keep the provider `model`'s load settled on, so the next process
    /// can make its key and read its answers without loading it
    /// ([`Cache::kept_runs`]). Best effort, like the rest of the cache.
    pub fn keep_runs(&self, model: &Model, provider: Provider) {
        let path = self.runs_path(model);
        let line = format!("{} {}\n", model.files[0].sha256, provider.name());
        if std::fs::read_to_string(&path).is_ok_and(|kept| kept == line) {
            return;
        }
        let partial = path.with_extension("txt.partial");
        let written = path
            .parent()
            .map_or(Ok(()), std::fs::create_dir_all)
            .and_then(|()| std::fs::write(&partial, &line))
            .and_then(|()| std::fs::rename(&partial, &path));
        if let Err(e) = written {
            let _ = std::fs::remove_file(&partial);
            log::debug!("denoise cache {}: {e}", path.display());
        }
    }

    /// The tiling and fp16-ness a load of `model` from `store` on
    /// `providers` would settle on now, were it to settle on the
    /// provider its last load did ([`Cache::keep_runs`]): the key its
    /// answers are read by before the model is loaded, so a frame
    /// already answered loads nothing.
    ///
    /// Only the provider is taken from the record. The tile is chosen
    /// for it on this machine as a load chooses it
    /// ([`crate::denoise::tile_on`], `GREYCARD_DENOISE_TILE` included),
    /// whether the fp16 file runs is decided as a load decides it
    /// ([`crate::denoise::core_ml_choice`]), and the NPU is offered as
    /// to a load ([`crate::denoise::offered_on`]), so another card, the
    /// fp16 file or Intel's provider come or gone, or fp16 refused keys
    /// as the load would. The NPU computes at fp16.
    /// `None` with no record, one of another file of the model's, or
    /// one whose provider is no longer among `providers` (the models
    /// moved to the CPU, say).
    pub fn kept_runs(
        &self,
        store: &Store,
        model: &Model,
        providers: &[Provider],
    ) -> Option<(Tiling, Runs)> {
        let line = std::fs::read_to_string(self.runs_path(model)).ok()?;
        let mut words = line.split_whitespace();
        if words.next()? != model.files[0].sha256 {
            return None;
        }
        let name = words.next()?;
        let providers = crate::denoise::offered_on(store, providers);
        let provider = [
            Provider::Cuda,
            Provider::CoreMl,
            Provider::Npu,
            Provider::WebGpu,
            Provider::Cpu,
        ]
        .into_iter()
        .find(|p| p.name() == name)
        .filter(|p| providers.contains(p))?;
        let (tile, _) = crate::denoise::tile_on(provider, Tier::of(model));
        let fp16 = provider == Provider::Npu
            || (provider == Provider::CoreMl
                && crate::denoise::core_ml_choice(store, model, &providers)
                    .0
                    .is_some());
        Some((
            Tiling {
                tile,
                ..Tiling::default()
            },
            Runs::new(fp16),
        ))
    }

    /// The answer for `key`, in `prepared`'s units and size, if it is
    /// here. A file that will not decode or does not fit is removed.
    pub fn read(&self, key: Key, prepared: &Prepared) -> Option<Vec<f32>> {
        let path = self.path(key);
        if !path.is_file() {
            return None;
        }
        match answer(&path, prepared) {
            Some(rgb) => {
                // Read now, so the budget keeps it over one not read.
                // Opened for writing, not read-only: on Windows
                // `set_modified` needs the attribute-write access a
                // read-only handle does not have, and without it the
                // touch fails and the cache's LRU is a FIFO.
                if let Ok(f) = std::fs::OpenOptions::new().write(true).open(&path) {
                    let _ = f.set_modified(SystemTime::now());
                }
                Some(rgb)
            }
            None => {
                let _ = std::fs::remove_file(&path);
                None
            }
        }
    }

    /// Keep `rgb`, the network's answer for `prepared` (interleaved
    /// camera RGB in its units), under `key`. Written beside and
    /// renamed, so a crash leaves nothing that reads as an answer; then
    /// the oldest answers over the budget go.
    pub fn write(
        &self,
        key: Key,
        frame: &RawFrame,
        prepared: &Prepared,
        rgb: &[f32],
    ) -> Result<()> {
        std::fs::create_dir_all(&self.dir)?;
        let headroom = headroom(prepared);
        let inverse = prepared.gains.map(|g| 1.0 / g);
        let native: Vec<f32> = rgb
            .iter()
            .enumerate()
            .map(|(i, v)| v * inverse[i % 3])
            .collect();
        let image = CameraImage::from_data(prepared.width, prepared.height, native)?;
        let options = LinearDngOptions {
            headroom: (headroom > 1.0).then_some(headroom),
            software: Some(concat!(
                "greycard ",
                env!("CARGO_PKG_VERSION"),
                " denoise cache"
            )),
            ..Default::default()
        };
        let path = self.path(key);
        let partial = path.with_extension("dng.partial");
        let result = (|| -> Result<()> {
            let file = std::fs::File::create(&partial)?;
            let mut out = std::io::BufWriter::new(file);
            write_linear_dng(&mut out, frame, &image, prepared.gains, &options)?;
            std::io::Write::flush(&mut out)?;
            drop(out);
            std::fs::rename(&partial, &path)?;
            Ok(())
        })();
        if result.is_err() {
            let _ = std::fs::remove_file(&partial);
        }
        result?;
        self.trim();
        Ok(())
    }

    /// Remove the least recently used answers until the rest fit the
    /// budget. Best effort; the cache is never worth an error.
    fn trim(&self) {
        let Ok(entries) = std::fs::read_dir(&self.dir) else {
            return;
        };
        let mut files: Vec<(SystemTime, u64, PathBuf)> = entries
            .filter_map(|e| {
                let e = e.ok()?;
                let path = e.path();
                if path.extension().is_none_or(|x| x != "dng") {
                    return None;
                }
                let meta = e.metadata().ok()?;
                Some((meta.modified().ok()?, meta.len(), path))
            })
            .collect();
        let mut total: u64 = files.iter().map(|f| f.1).sum();
        files.sort();
        for (_, len, path) in files {
            if total <= self.budget {
                break;
            }
            if std::fs::remove_file(&path).is_ok() {
                total -= len;
            }
        }
    }
}

/// What the file's white level stands for in native units: the ceiling
/// (times the frame's headroom over its white) through the smallest
/// gain, so the brightest reconstructed highlight fits.
fn headroom(prepared: &Prepared) -> f32 {
    let smallest = prepared.gains.iter().copied().fold(f32::INFINITY, f32::min);
    (prepared.ceiling * prepared.headroom / smallest).max(1.0)
}

/// The file's samples back in `prepared`'s units, if the file is an
/// answer of its size.
fn answer(path: &Path, prepared: &Prepared) -> Option<Vec<f32>> {
    let frame = greycard_core::decode::decode_path(path).ok()?;
    if frame.layout != SensorLayout::Linear
        || frame.channels != 3
        || frame.width != prepared.width
        || frame.height != prepared.height
    {
        return None;
    }
    // The writer's levels are one value per channel.
    let scale: [f32; 3] = std::array::from_fn(|c| {
        let black = frame.levels.black.at(0, 0, c);
        let white = frame.levels.white.at(0, 0, c);
        headroom(prepared) * prepared.gains[c] / (white - black).max(f32::EPSILON)
    });
    let black: [f32; 3] = std::array::from_fn(|c| frame.levels.black.at(0, 0, c));
    Some(native_to_prepared(frame.samples, black, scale))
}

/// Pixels a parallel chunk of [`native_to_prepared`] takes.
const CHUNK_PIXELS: usize = 16 * 1024;

/// Interleaved RGB `samples` less `black`, times `scale`, a channel
/// each: one parallel pass that converts and scales together, writing
/// the samples in place when they are floats already. A 40 MP answer
/// is 120 M samples, and two serial passes over them were most of a
/// cache hit's time once the file was decoded.
fn native_to_prepared(samples: Samples, black: [f32; 3], scale: [f32; 3]) -> Vec<f32> {
    let one = |px: &mut [f32; 3], v: [f32; 3]| {
        px[0] = (v[0] - black[0]) * scale[0];
        px[1] = (v[1] - black[1]) * scale[1];
        px[2] = (v[2] - black[2]) * scale[2];
    };
    match samples {
        Samples::U16(v) => {
            let mut rgb = vec![0.0f32; v.len()];
            rgb.par_chunks_mut(CHUNK_PIXELS * 3)
                .zip(v.par_chunks(CHUNK_PIXELS * 3))
                .for_each(|(out, inp)| {
                    let (out, inp) = (out.as_chunks_mut::<3>().0, inp.as_chunks::<3>().0);
                    for (o, i) in out.iter_mut().zip(inp) {
                        one(o, [f32::from(i[0]), f32::from(i[1]), f32::from(i[2])]);
                    }
                });
            rgb
        }
        Samples::F32(mut rgb) => {
            rgb.par_chunks_mut(CHUNK_PIXELS * 3).for_each(|out| {
                for o in out.as_chunks_mut::<3>().0 {
                    one(o, *o);
                }
            });
            rgb
        }
    }
}

/// A hash over words that is the same on every build: what a key
/// needs, since the standard hasher promises nothing across releases.
/// The mix is a multiply and a rotate a word, closed by a finalizer
/// that spreads every bit; this is not a defense against anything,
/// only a name for the input.
#[derive(Default)]
struct Hasher {
    state: u64,
    length: u64,
}

impl Hasher {
    const K: u64 = 0x9E37_79B9_7F4A_7C15;

    fn word(&mut self, w: u64) {
        self.state = (self.state ^ w).wrapping_mul(Self::K).rotate_left(29);
        self.length += 1;
    }

    fn str(&mut self, s: &str) {
        let bytes = s.as_bytes();
        for chunk in bytes.chunks(8) {
            let mut w = [0u8; 8];
            w[..chunk.len()].copy_from_slice(chunk);
            self.word(u64::from_le_bytes(w));
        }
        self.word(bytes.len() as u64);
    }

    fn floats(&mut self, v: &[f32]) {
        let (pairs, rest) = v.as_chunks::<2>();
        for [a, b] in pairs {
            self.word(u64::from(a.to_bits()) | (u64::from(b.to_bits()) << 32));
        }
        for r in rest {
            self.word(r.to_bits().into());
        }
        self.word(v.len() as u64);
    }

    fn finish(self) -> u64 {
        // MurmurHash3's finalizer.
        let mut h = self.state ^ self.length;
        h ^= h >> 33;
        h = h.wrapping_mul(0xFF51_AFD7_ED55_8CCD);
        h ^= h >> 33;
        h = h.wrapping_mul(0xC4CE_B9FE_1A85_EC53);
        h ^= h >> 33;
        h
    }
}

#[cfg(test)]
mod tests {
    use greycard_core::develop::{DevelopSettings, prepare};
    use greycard_core::raw::{
        Calibration, CfaColor, CfaPattern, LevelPattern, Levels, Orientation, Samples,
    };

    use super::*;

    /// A flat RGGB frame of `side` square, gains (2, 1, 4), the camera
    /// Rec.2020 itself (the matrix rows are XYZ to Rec.2020).
    fn frame(side: usize) -> RawFrame {
        let pattern = CfaPattern::rggb();
        let mut samples = Vec::new();
        for y in 0..side {
            for x in 0..side {
                samples.push(match pattern.color_at(y, x) {
                    CfaColor::Red => 600u16,
                    CfaColor::Green => 900,
                    CfaColor::Blue => 350,
                    CfaColor::Other(_) => unreachable!(),
                });
            }
        }
        RawFrame {
            make: "Test".into(),
            model: "Cam".into(),
            other_names: Vec::new(),
            width: side,
            height: side,
            channels: 1,
            layout: SensorLayout::Cfa(pattern),
            samples: Samples::U16(samples),
            levels: Levels {
                black: LevelPattern::uniform(100.0, 1),
                white: LevelPattern::uniform(1100.0, 1),
                black_deltas: None,
                saturation: None,
            },
            as_shot_coefficients: Some([2.0, 1.0, 4.0]),
            calibrations: vec![Calibration {
                illuminant: 21,
                color_matrix: vec![
                    1.7167, -0.3557, -0.2534, -0.6667, 1.6165, 0.0158, 0.0176, -0.0428, 0.9421,
                ],
                forward_matrix: None,
            }],
            crop: None,
            orientation: Orientation::Rotate90,
            shot: Default::default(),
            dng: Default::default(),
        }
    }

    fn model() -> Model {
        crate::registry::DENOISE_FAST
    }

    fn cpu() -> Runs {
        Runs::new(false)
    }

    /// The key as it was before fp16 was in it.
    fn old_key(model: &Model, tiling: Tiling, prepared: &Prepared) -> Key {
        let mut h = Hasher::default();
        h.str(model.id);
        for f in model.files {
            h.str(f.sha256);
        }
        h.word(tiling.tile as u64);
        h.word(tiling.margin as u64);
        h.word(prepared.width as u64);
        h.word(prepared.height as u64);
        match &prepared.pattern {
            Some(p) => h.str(&format!("{p:?}")),
            None => h.word(0),
        }
        for g in prepared.gains {
            h.word(g.to_bits().into());
        }
        h.word(prepared.ceiling.to_bits().into());
        if prepared.headroom != 1.0 {
            h.str("headroom");
            h.word(prepared.headroom.to_bits().into());
        }
        match prepared.noise_model() {
            Some(m) => {
                for v in m.a.iter().chain(&m.b) {
                    h.word(v.to_bits().into());
                }
            }
            None => h.word(0),
        }
        h.floats(&prepared.samples);
        Key(h.finish())
    }

    /// An fp32 answer kept under the key made before fp16 was in it is
    /// still read, but on a Mac, where an fp16 answer (perhaps a bad one)
    /// was kept under that key too; an fp16 run reads none of them, and
    /// an fp16 answer and an fp32 one never stand in for each other.
    #[test]
    fn an_old_answer_is_read_only_where_it_cannot_be_fp16() {
        let frame = frame(8);
        let prepared = prepare(&frame, &DevelopSettings::default(), false).unwrap();
        let cache = temp_cache();
        let rgb = vec![0.5; prepared.width * prepared.height * 3];
        let old = old_key(&model(), Tiling::default(), &prepared);
        cache.write(old, &frame, &prepared, &rgb).unwrap();
        let fp32 = Cache::key(&model(), Tiling::default(), Runs::new(false), &prepared);
        let fp16 = Cache::key(&model(), Tiling::default(), Runs::new(true), &prepared);
        assert_ne!(fp16, fp32);
        assert_ne!(fp16, old);
        assert!(cache.read(fp16, &prepared).is_none());
        assert_eq!(fp32 == old, FP32_KEY_MAC.is_none());
        assert_eq!(
            cache.read(fp32, &prepared).is_some(),
            !cfg!(target_os = "macos")
        );
        greycard_core::testing::remove_dir_retry(cache.dir());
    }

    fn temp_cache() -> Cache {
        let dir = std::env::temp_dir().join(format!(
            "greycard-denoise-cache-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        greycard_core::testing::remove_dir_retry(&dir);
        Cache::at(dir)
    }

    #[test]
    fn an_answer_comes_back_in_the_prepared_units() {
        let frame = frame(8);
        let settings = DevelopSettings::default();
        let prepared = prepare(&frame, &settings, false).unwrap();
        // An answer with highlights above one in every channel, and a
        // deep shadow.
        let n = prepared.width * prepared.height;
        let rgb: Vec<f32> = (0..n * 3)
            .map(|i| match i % 3 {
                0 => 1.5,
                1 => prepared.ceiling.min(3.0),
                _ => 0.01,
            })
            .collect();
        let cache = temp_cache();
        let key = Cache::key(&model(), Tiling::default(), cpu(), &prepared);
        assert!(cache.read(key, &prepared).is_none());
        cache.write(key, &frame, &prepared, &rgb).unwrap();
        assert!(cache.path(key).is_file());
        let back = cache.read(key, &prepared).unwrap();
        assert_eq!(back.len(), rgb.len());
        let step = headroom(&prepared) * 4.0 / 65535.0;
        for (a, b) in back.iter().zip(&rgb) {
            assert!((a - b).abs() <= step, "{a} vs {b}");
        }
        greycard_core::testing::remove_dir_retry(cache.dir());
    }

    #[test]
    fn the_key_names_what_the_network_saw() {
        let frame = frame(8);
        let settings = DevelopSettings::default();
        let prepared = prepare(&frame, &settings, false).unwrap();
        let key = Cache::key(&model(), Tiling::default(), cpu(), &prepared);
        assert_eq!(
            key,
            Cache::key(&model(), Tiling::default(), cpu(), &prepared)
        );
        assert_ne!(
            key,
            Cache::key(
                &crate::registry::DENOISE_BEST,
                Tiling::default(),
                cpu(),
                &prepared
            )
        );
        assert_ne!(
            key,
            Cache::key(
                &model(),
                Tiling {
                    tile: 512,
                    margin: 96
                },
                cpu(),
                &prepared
            )
        );
        let mut other = prepared.clone();
        other.samples[5] += 1e-3;
        assert_ne!(key, Cache::key(&model(), Tiling::default(), cpu(), &other));
        let mut other = prepared.clone();
        other.ceiling += 1.0;
        assert_ne!(key, Cache::key(&model(), Tiling::default(), cpu(), &other));
        let mut other = prepared.clone();
        other.headroom = 1.15;
        assert_ne!(key, Cache::key(&model(), Tiling::default(), cpu(), &other));
        assert_eq!(key.name().len(), 16);
    }

    /// A frame with headroom over its white keeps an answer as bright
    /// as its rebuilt highlights reach, and reads it back in its units.
    #[test]
    fn an_answer_past_the_white_comes_back_whole() {
        let mut frame = frame(8);
        frame.levels.saturation = Some(1250.0);
        // A photosite past the white, or the frame takes no headroom.
        if let Samples::U16(v) = &mut frame.samples {
            v[9] = 1200;
        }
        let prepared = prepare(&frame, &DevelopSettings::default(), false).unwrap();
        assert_eq!(prepared.headroom, 1.15);
        let n = prepared.width * prepared.height;
        let top = prepared.ceiling * prepared.headroom;
        let rgb: Vec<f32> = (0..n * 3).map(|i| [top, top * 0.9, 0.01][i % 3]).collect();
        let cache = temp_cache();
        let key = Cache::key(&model(), Tiling::default(), cpu(), &prepared);
        cache.write(key, &frame, &prepared, &rgb).unwrap();
        let back = cache.read(key, &prepared).unwrap();
        let step = headroom(&prepared) * 4.0 / 65535.0;
        for (a, b) in back.iter().zip(&rgb) {
            assert!((a - b).abs() <= step, "{a} vs {b}");
        }
        greycard_core::testing::remove_dir_retry(cache.dir());
    }

    #[test]
    fn a_wrong_file_is_dropped_and_the_budget_keeps_the_newest() {
        let frame = frame(8);
        let settings = DevelopSettings::default();
        let prepared = prepare(&frame, &settings, false).unwrap();
        let cache = temp_cache();
        let key = Cache::key(&model(), Tiling::default(), cpu(), &prepared);
        std::fs::create_dir_all(cache.dir()).unwrap();
        std::fs::write(cache.path(key), b"not a dng").unwrap();
        assert!(cache.read(key, &prepared).is_none());
        assert!(!cache.path(key).is_file());

        let rgb = vec![0.5; prepared.width * prepared.height * 3];
        let other = Key(key.0 ^ 1);
        let roomy = cache.clone().with_budget(DEFAULT_BUDGET);
        roomy.write(other, &frame, &prepared, &rgb).unwrap();
        let size = std::fs::metadata(cache.path(other)).unwrap().len();
        std::thread::sleep(std::time::Duration::from_millis(20));
        // Room for one and a half answers: the older goes.
        let tight = cache.clone().with_budget(size * 3 / 2);
        tight.write(key, &frame, &prepared, &rgb).unwrap();
        assert!(cache.path(key).is_file());
        assert!(!cache.path(other).is_file());
        greycard_core::testing::remove_dir_retry(cache.dir());
    }

    /// The provider a load settled on is read back for the next
    /// process's key, with the tile and fp16-ness that provider takes
    /// here and now; for that model's file only, and only while the
    /// provider is still offered. Nothing is read before a load.
    #[test]
    fn the_last_loads_provider_keys_the_next_process() {
        let cache = temp_cache();
        let store = Store::at(cache.dir().join("models"));
        let model = model();
        let on_cpu = [Provider::Cpu];
        let cpu_tiling = Tiling {
            tile: crate::denoise::tile_on(Provider::Cpu, Tier::of(&model)).0,
            ..Tiling::default()
        };
        assert_eq!(cache.kept_runs(&store, &model, &on_cpu), None);
        cache.keep_runs(&model, Provider::Cpu);
        assert_eq!(
            cache.kept_runs(&store, &model, &on_cpu),
            Some((cpu_tiling, cpu()))
        );
        assert_eq!(
            cache.kept_runs(&store, &crate::registry::DENOISE_BEST, &on_cpu),
            None,
            "another model's"
        );
        // Kept again over the old one: a provider not offered here now
        // keys nothing.
        cache.keep_runs(&model, Provider::WebGpu);
        assert_eq!(cache.kept_runs(&store, &model, &on_cpu), None);
        // Core ML with no fp16 file in the store runs the fp32 file.
        cache.keep_runs(&model, Provider::CoreMl);
        assert_eq!(
            cache.kept_runs(&store, &model, &[Provider::CoreMl]),
            Some((Tiling::default(), cpu())),
        );
        // Another file of the model's, a record of the older shape, and
        // one that is not a record.
        let path = cache.runs_path(&model);
        let line = std::fs::read_to_string(&path).unwrap();
        std::fs::write(&path, line.replacen(model.files[0].sha256, "0123", 1)).unwrap();
        assert_eq!(cache.kept_runs(&store, &model, &[Provider::CoreMl]), None);
        std::fs::write(&path, format!("{} 1024 96 0\n", model.files[0].sha256)).unwrap();
        assert_eq!(cache.kept_runs(&store, &model, &on_cpu), None);
        std::fs::write(&path, "garbage").unwrap();
        assert_eq!(cache.kept_runs(&store, &model, &on_cpu), None);
        greycard_core::testing::remove_dir_retry(cache.dir());
    }

    /// The one parallel pass gives what converting and then scaling
    /// sample by sample gave, from integers and floats, over a length
    /// that does not fill its last chunk.
    #[test]
    fn the_parallel_pass_is_the_serial_one() {
        let n = (CHUNK_PIXELS * 2 + 5) * 3;
        let ints: Vec<u16> = (0..n).map(|i| (i * 7919 % 65536) as u16).collect();
        let black = [100.0, 120.0, 90.0];
        let scale = [1.5e-4, 2.0e-4, 3.5e-4];
        let serial: Vec<f32> = ints
            .iter()
            .enumerate()
            .map(|(i, &v)| (f32::from(v) - black[i % 3]) * scale[i % 3])
            .collect();
        assert_eq!(
            native_to_prepared(Samples::U16(ints.clone()), black, scale),
            serial
        );
        let floats = ints.iter().map(|&v| f32::from(v)).collect();
        assert_eq!(
            native_to_prepared(Samples::F32(floats), black, scale),
            serial
        );
    }

    #[test]
    fn the_hash_is_the_same_every_time() {
        let mut h = Hasher::default();
        h.str("greycard");
        h.floats(&[1.0, 2.0, 3.0]);
        assert_eq!(h.finish(), 0x8f09_b722_7ad8_d7ea);
    }
}
