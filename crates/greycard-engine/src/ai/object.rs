//! The Object mask on the worker: greycard-ai's `object` given the open
//! frame to look at and SAM to look with, and, for the trial of the two
//! side by side, the mask as it was made before it.

use greycard_ai::object::{self, Found, Sight, Tuning, compare};
use greycard_ai::runtime;
use greycard_ai::sam::{Answer, MASK};
use greycard_ai::sam3::{Piece, Rect};

use super::*;

/// What a mask is made on: the base's stamp, its picture, and how that
/// is shown.
#[derive(Clone, Copy)]
pub(super) struct Seen<'a> {
    pub stamp: u64,
    /// The full develop's size: a reduced one's `image` is smaller, and
    /// its crops are the full one's all the same.
    pub frame: (usize, usize),
    pub image: &'a WorkingImage,
    pub edit: &'a Edit,
    pub kind: greycard_render::finish::Source,
}

/// What an Object is made of: its clicks and boxes, in the masks' units,
/// and whether the larger model is asked.
#[derive(Clone, Copy)]
pub(super) struct Asked<'a> {
    pub picks: &'a [greycard_edit::mask::Pick],
    pub boxes: &'a [[[f32; 2]; 2]],
    pub large: bool,
}

/// The folder `GREYCARD_AI_COMPARE` names, where each Object mask made
/// is put beside the one the other way makes.
pub(super) fn compare_folder() -> Option<PathBuf> {
    std::env::var_os("GREYCARD_AI_COMPARE")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
}

/// The numbers an Object mask is made by, for its slot in the disk
/// cache: one changed in `greycard_ai::object` makes the masks again.
pub(super) fn object_numbers() -> String {
    format!("{:?} {}", Tuning::default(), object::GUIDE_SIDE)
}

/// The open frame and SAM, the larger or not, as [`object::find`] asks
/// for them.
struct Looking<'a> {
    ai: &'a mut Ai,
    large: bool,
    on: Seen<'a>,
    store: &'a Store,
}

impl Sight for Looking<'_> {
    type Embedding = Embedding;

    fn picture(&mut self, crop: Option<Rect>) -> Rgb8 {
        match crop {
            Some(rect) => {
                let loader = greycard_edit::ForFrame {
                    stores: &greycard_edit_io::Stores::user(),
                    own_curve: self.ai.own_curve.clone(),
                };
                let Seen {
                    frame, image, edit, ..
                } = self.on;
                let rect = on_picture(rect, frame, (image.width, image.height));
                region_through(image, edit, &loader, self.on.kind, rect)
            }
            None => {
                let preview = self.ai.preview.as_ref();
                preview.expect("a preview is made before a mask").1.clone()
            }
        }
    }

    fn embed(&mut self, picture: &Rgb8) -> runtime::Result<Embedding> {
        self.ai
            .sam_for(self.large, self.store, true)?
            .embed_antialiased(picture)
    }

    fn answers(&mut self, on: &Embedding, prompts: &[Prompt]) -> runtime::Result<Vec<Answer>> {
        self.ai
            .sam_for(self.large, self.store, false)?
            .answers(on, prompts)
    }
}

/// `rect` of `frame` on a picture of it `size` large: inside it, and a
/// pixel at least.
fn on_picture(rect: Rect, frame: (usize, usize), size: (usize, usize)) -> Rect {
    let along = |from: usize, to: usize, frame: usize, size: usize| {
        let at = |v: usize| (v as f64 * size as f64 / frame.max(1) as f64).round() as usize;
        let from = at(from).min(size.saturating_sub(1));
        (from, at(to).min(size).max(from + 1))
    };
    let (x0, x1) = along(rect.x0, rect.x1, frame.0, size.0);
    let (y0, y1) = along(rect.y0, rect.y1, frame.1, size.1);
    Rect { x0, y0, x1, y1 }
}

/// A mask made one way: its raster, the provider the decoder ran on,
/// and what it took, for the log and the comparison.
struct Way {
    raster: Vec<f32>,
    provider: Provider,
    said: String,
}

impl Ai {
    /// SAM, or its larger sibling, loaded if it is not, with the card
    /// asked for room before a load and before a run of the encoder
    /// (`encode`). The other one stays loaded, so a mask made by both in
    /// turn waits on neither twice.
    fn sam_for(&mut self, large: bool, store: &Store, encode: bool) -> runtime::Result<&mut Sam> {
        let (room, model) = if large {
            (MaskModel::SamLarge, &SAM_LARGE)
        } else {
            (MaskModel::Sam, &SAM)
        };
        if encode || self.sam_slot(large).is_none() {
            self.mask_room(room).map_err(runtime::Error::Short)?;
        }
        if self.sam_slot(large).is_none() {
            let on = self.mask_providers();
            let chosen = &mut self.cpu_chosen;
            let chosen = if large {
                &mut chosen.sam_large
            } else {
                &mut chosen.sam
            };
            *chosen = self.mask_cpu;
            *self.sam_slot(large) = Some(Sam::load_model(store, model, &on)?);
        }
        Ok(self.sam_slot(large).as_mut().expect("just loaded"))
    }

    fn sam_slot(&mut self, large: bool) -> &mut Option<Sam> {
        if large {
            &mut self.sam_large
        } else {
            &mut self.sam
        }
    }

    /// What the one model or the other has seen of the open picture.
    fn views_of(&mut self, large: bool) -> &mut object::Views<Embedding> {
        if large {
            &mut self.large_views
        } else {
            &mut self.object_views
        }
    }

    /// The raster of the Object `asked` for, `size` (width, height)
    /// texels, and the provider that made it. The preview is made
    /// already.
    pub(super) fn object(
        &mut self,
        on: Seen,
        asked: Asked,
        size: (usize, usize),
        store: &Store,
    ) -> Result<(Vec<u8>, Provider), String> {
        let legacy = self.object_legacy;
        let made = self.object_way(legacy, on, asked, size, store)?;
        tracing::info!("{}", made.said);
        if let Some(dir) = self.object_compare.clone() {
            match self.object_way(!legacy, on, asked, size, store) {
                Ok(other) => {
                    let (old, new) = if legacy {
                        (&made, &other)
                    } else {
                        (&other, &made)
                    };
                    tracing::info!("compared with it: {}", other.said);
                    self.write_compared(&dir, on, asked, size, old, new);
                }
                Err(e) => tracing::warn!("the other way's object mask was not made: {e}"),
            }
        }
        let bytes = greycard_ai::Mask::new(size.0, size.1, made.raster).to_u8();
        Ok((bytes, made.provider))
    }

    fn object_way(
        &mut self,
        legacy: bool,
        on: Seen,
        asked: Asked,
        size: (usize, usize),
        store: &Store,
    ) -> Result<Way, String> {
        let start = Instant::now();
        if legacy {
            return self
                .object_before(on, asked, size, store, start)
                .map_err(|e| e.to_string());
        }
        let frame = on.frame;
        let w = frame.0 as f32;
        // The masks' units are the frame's width both ways.
        let prompts = prompts_of(asked, |[x, y]| [x * w, y * w]);
        let large = asked.large;
        let mut views = std::mem::take(self.views_of(large));
        let mut looking = Looking {
            ai: self,
            large,
            on,
            store,
        };
        let found = object::find(
            &mut looking,
            &mut views,
            on.stamp,
            &prompts,
            frame,
            &Tuning::default(),
        );
        *self.views_of(large) = views;
        let Found {
            pieces,
            report,
            seen,
        } = found.map_err(|e| e.to_string())?;
        let raster = sam3::draw(&pieces, frame, size);
        if let (Some((guide, said)), Some(Piece { mask, .. })) = (&seen, pieces.last()) {
            dump(guide, said, mask);
        }
        let crops: Vec<String> = report
            .crops
            .iter()
            .map(|c| match c {
                Some(r) => format!("cropped {}x{} at {},{}", r.width(), r.height(), r.x0, r.y0),
                None => "whole frame".into(),
            })
            .collect();
        let said = format!(
            "object mask (new, {}, {}): render {:.3}s, encode {:.3}s ({} run), decode {:.3}s ({} run), \
             refine {:.3}s, total {:.3}s",
            if large { "large" } else { "small" },
            crops.join("; "),
            report.render,
            report.encode,
            report.encodes,
            report.decode,
            report.decodes,
            report.refine,
            start.elapsed().as_secs_f64(),
        );
        Ok(Way {
            raster,
            provider: self
                .sam_slot(large)
                .as_ref()
                .map_or(Provider::Cpu, |s| s.providers().1),
            said,
        })
    }

    /// The Object mask as it was made before `greycard_ai::object`: the
    /// whole frame embedded a point a pixel, the clicks as they went
    /// then, and the edge held to the preview's luma alone, by the one
    /// model there was. The embedding is the one a Sky reads.
    fn object_before(
        &mut self,
        on: Seen,
        asked: Asked,
        size: (usize, usize),
        store: &Store,
        start: Instant,
    ) -> runtime::Result<Way> {
        let cold = self.embedding.as_ref().is_none_or(|e| e.0 != on.stamp);
        self.sam_for(false, store, cold)?;
        let aspect = on.image.height as f32 / on.image.width as f32;
        let prompts = prompts_of(asked, |[x, y]| [x, y / aspect]);
        let sam = self.sam.as_mut().expect("just loaded");
        let (_, rgb, luma) = self.preview.as_ref().expect("a preview before a mask");
        let t = Instant::now();
        if cold {
            self.embedding = Some((on.stamp, sam.embed(rgb)?));
        }
        let encode = t.elapsed().as_secs_f64();
        let (_, embedding) = self.embedding.as_ref().expect("just embedded");
        let t = Instant::now();
        let (mask, _) = sam.decode_legacy(embedding, &prompts)?;
        let decode = t.elapsed().as_secs_f64();
        let t = Instant::now();
        let radius = (rgb.width / MASK).max(2);
        let refined = refine(&mask, luma, rgb.width, rgb.height, radius, 1e-3);
        let refining = t.elapsed().as_secs_f64();
        dump(rgb, &mask, &refined);
        Ok(Way {
            raster: refined.resampled(size.0, size.1).data,
            provider: sam.providers().1,
            said: format!(
                "object mask (legacy): encode {encode:.3}s ({} run), decode {decode:.3}s, \
                 refine {refining:.3}s, total {:.3}s",
                u8::from(cold),
                start.elapsed().as_secs_f64(),
            ),
        })
    }

    /// The two masks and what tells them apart, as pictures in `dir`.
    fn write_compared(
        &self,
        dir: &Path,
        on: Seen,
        asked: Asked,
        size: (usize, usize),
        old: &Way,
        new: &Way,
    ) {
        let Some((_, preview, _)) = &self.preview else {
            return;
        };
        let aspect = on.image.height as f32 / on.image.width as f32;
        let prompts = prompts_of(asked, |[x, y]| [x, y / aspect]);
        let mask = |way: &Way| greycard_ai::Mask::new(size.0, size.1, way.raster.clone());
        let mut failed = std::fs::create_dir_all(dir).err().map(|e| e.to_string());
        for (name, picture) in compare::pictures(preview, &prompts, &mask(old), &mask(new)) {
            let (w, h) = (picture.width as u32, picture.height as u32);
            let color = image::ExtendedColorType::Rgb8;
            if let Err(e) = image::save_buffer(dir.join(name), &picture.data, w, h, color) {
                failed.get_or_insert(e.to_string());
            }
        }
        match failed {
            None => tracing::info!("object masks compared in {}", dir.display()),
            Some(e) => tracing::warn!("object masks compared in {}: {e}", dir.display()),
        }
    }
}

/// What is `asked` as the model's prompts, each put `at` its place there
/// from the masks' units, the frame's width both ways.
fn prompts_of(asked: Asked, at: impl Fn([f32; 2]) -> [f32; 2]) -> Vec<Prompt> {
    let points = asked.picks.iter().map(|p| {
        let ([x, y], positive) = (at(p.pos), p.positive);
        Prompt::Point { x, y, positive }
    });
    let boxes = asked.boxes.iter().map(|[a, b]| {
        let [x0, y0] = at([a[0].min(b[0]), a[1].min(b[1])]);
        let [x1, y1] = at([a[0].max(b[0]), a[1].max(b[1])]);
        Prompt::Box { x0, y0, x1, y1 }
    });
    points.chain(boxes).collect()
}

#[cfg(test)]
mod tests;
