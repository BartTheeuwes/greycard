//! The Object mask on the worker: greycard-ai's `object` given the open
//! frame to look at and SAM to look with.

use greycard_ai::object::{self, Found, Sight, Tuning};
use greycard_ai::runtime;
use greycard_ai::sam::Answer;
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

/// What an Object is made of: its clicks and boxes, in the masks' units.
#[derive(Clone, Copy)]
pub(super) struct Asked<'a> {
    pub picks: &'a [greycard_edit::mask::Pick],
    pub boxes: &'a [[[f32; 2]; 2]],
    /// Whether the edge is asked of Subject.
    pub fine: bool,
}

/// The numbers of [`Tuning`] an Object mask is made by, for its slot in the
/// disk cache: one of them changed makes the masks again. Any other change
/// to how one is made raises `OBJECT_PIPELINE`.
pub(super) fn object_numbers() -> String {
    format!("{:?} {}", Tuning::default(), object::GUIDE_SIDE)
}

/// The number of the fine edges' making, for the same.
pub(super) fn edge_number() -> u32 {
    object::edge::VERSION
}

/// What an Object being made calls on its way, which the worker hands
/// over for the open frame's ([`Ai::set_on_the_way`]).
pub struct OnTheWay {
    /// Given the mask with SAM's edge while Subject draws its finer one,
    /// and whether all that was asked for is in it but that edge
    /// ([`Sight::so_far`]).
    pub so_far: Box<dyn Fn(Raster, bool) + Send>,
    /// Whether the mask is wanted no more: asked before each run of a
    /// model that takes long.
    pub stop: Box<dyn Fn() -> bool + Send>,
}

/// The open frame, SAM, and Subject for the edge, as [`object::find`]
/// asks for them.
struct Looking<'a> {
    ai: &'a mut Ai,
    on: Seen<'a>,
    store: &'a Store,
    /// The Subject model the edge is asked of, or why it is SAM's; none
    /// where it was not asked for.
    edge: Option<Result<&'static Model, Edgeless>>,
    on_the_way: Option<OnTheWay>,
    /// The raster's size, and what is in it already.
    size: (usize, usize),
    made: Vec<Piece>,
}

impl Looking<'_> {
    /// Stopped where the mask is wanted no more.
    fn go_on(&self) -> runtime::Result<()> {
        match &self.on_the_way {
            Some(o) if (o.stop)() => Err(runtime::Error::Stopped),
            _ => Ok(()),
        }
    }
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
        self.go_on()?;
        self.ai
            .sam_for(self.store, true)?
            .embed_antialiased(picture)
    }

    fn answers(&mut self, on: &Embedding, prompts: &[Prompt]) -> runtime::Result<Vec<Answer>> {
        self.ai.sam_for(self.store, false)?.answers(on, prompts)
    }

    fn has_matte(&self) -> bool {
        matches!(self.edge, Some(Ok(_)))
    }

    /// One that fails is asked no more, and the mask is made with SAM's
    /// edge: it is a mask still.
    fn matte(&mut self, picture: &Rgb8) -> runtime::Result<Option<greycard_ai::Mask>> {
        let Some(Ok(model)) = self.edge else {
            return Ok(None);
        };
        self.go_on()?;
        let subject = self.ai.subject_for(model, self.store);
        match subject.and_then(|s| s.mask(picture).map_err(|e| e.to_string())) {
            Ok(matte) => Ok(Some(matte)),
            Err(e) => {
                self.edge = Some(Err(Edgeless {
                    why: format!("Subject did not run ({e})"),
                    failed: true,
                }));
                Ok(None)
            }
        }
    }

    fn so_far(&mut self, now: &[Piece], whole: bool) {
        let Some(o) = &self.on_the_way else {
            return;
        };
        let mut pieces = self.made.clone();
        pieces.extend_from_slice(now);
        let (w, h) = self.size;
        let frame = self.on.frame;
        let mask = greycard_ai::Mask::new(w, h, sam3::draw(&pieces, frame, self.size));
        let aspect = frame.1 as f32 / frame.0.max(1) as f32;
        (o.so_far)(Raster::from_data(aspect, w, mask.to_u8()), whole);
    }

    fn made(&mut self, pieces: &[Piece]) {
        if self.on_the_way.is_some() {
            self.made.extend_from_slice(pieces);
        }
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

impl Ai {
    /// SAM, loaded if it is not, with the card asked for room before a load
    /// and before a run of the encoder (`encode`).
    fn sam_for(&mut self, store: &Store, encode: bool) -> runtime::Result<&mut Sam> {
        if encode || self.sam.is_none() {
            self.mask_room(MaskModel::Sam)
                .map_err(runtime::Error::Short)?;
        }
        if self.sam.is_none() {
            self.cpu_chosen.sam = self.mask_cpu;
            self.sam = Some(Sam::load(store, &self.mask_providers())?);
        }
        Ok(self.sam.as_mut().expect("just loaded"))
    }

    /// The Subject model an Object's edge is asked of, or why there is
    /// none.
    fn object_edge(&self) -> Result<&'static Model, Edgeless> {
        let without = |why: &str| Edgeless {
            why: why.into(),
            failed: false,
        };
        #[cfg(any(test, feature = "testing"))]
        if self.sams_edge_only {
            return Err(without("SAM's edge asked for by a test"));
        }
        self.subject_in_store()
            .ok_or_else(|| without("the Subject model is not downloaded"))
    }

    /// What the next Object made calls on its way; none for one nobody
    /// is looking at.
    pub fn set_on_the_way(&mut self, calls: Option<OnTheWay>) {
        self.on_the_way = calls;
    }

    /// The Subject mask with fine edges of the model's `look` at the
    /// picture, `raster` texels, and why a second look could not be
    /// taken where one was wanted.
    pub(super) fn finely(
        &mut self,
        on: Seen,
        look: &greycard_ai::Mask,
        raster: (usize, usize),
        model: &'static Model,
        store: &Store,
    ) -> Result<(greycard_ai::Mask, Option<Edgeless>), String> {
        let mut looking = Looking {
            ai: self,
            on,
            store,
            edge: Some(Ok(model)),
            on_the_way: None,
            size: raster,
            made: Vec::new(),
        };
        let mask = greycard_ai::subject::fine::drawn(&mut looking, look, on.frame, raster)
            .map_err(|e| e.to_string())?;
        Ok((mask, looking.edge.and_then(Result::err)))
    }

    /// The raster of the Object `asked` for, `size` (width, height)
    /// texels, the provider that made it, and why it kept SAM's edge
    /// where Subject could not be asked for its own. The preview is made
    /// already.
    pub(super) fn object(
        &mut self,
        on: Seen,
        asked: Asked,
        size: (usize, usize),
        store: &Store,
    ) -> Result<(Vec<u8>, Provider, Option<Edgeless>), String> {
        let start = Instant::now();
        let frame = on.frame;
        let prompts = prompts_of(asked, frame.0 as f32);
        let mut views = std::mem::take(&mut self.object_views);
        let edge = asked.fine.then(|| self.object_edge());
        // For the first look alone: one made again under its fills has the
        // mask on screen.
        let on_the_way = self.on_the_way.take();
        let mut looking = Looking {
            ai: self,
            on,
            store,
            edge,
            on_the_way,
            size,
            made: Vec::new(),
        };
        let found = object::find(
            &mut looking,
            &mut views,
            on.stamp,
            &prompts,
            frame,
            &Tuning::default(),
        );
        let edgeless = looking.edge.and_then(Result::err);
        self.object_views = views;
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
        tracing::info!(
            "object mask ({}): render {:.3}s, encode {:.3}s ({} run), decode {:.3}s ({} run), \
             refine {:.3}s, edge {:.3}s ({} run, {} of {} taken), \
             {} clicks with nothing to change, total {:.3}s",
            crops.join("; "),
            report.render,
            report.encode,
            report.encodes,
            report.decode,
            report.decodes,
            report.refine,
            report.edge,
            report.looks,
            report.edged,
            report.edges,
            report.unheeded,
            start.elapsed().as_secs_f64(),
        );
        let provider = self.sam.as_ref().map_or(Provider::Cpu, |s| s.providers().1);
        let bytes = greycard_ai::Mask::new(size.0, size.1, raster).to_u8();
        Ok((bytes, provider, edgeless))
    }
}

/// What is `asked` as the model's prompts, in the pixels of a frame
/// `width` wide: the masks' units are the frame's width both ways.
fn prompts_of(asked: Asked, width: f32) -> Vec<Prompt> {
    let points = asked.picks.iter().map(|p| Prompt::Point {
        x: p.pos[0] * width,
        y: p.pos[1] * width,
        positive: p.positive,
    });
    let boxes = asked.boxes.iter().map(|[a, b]| Prompt::Box {
        x0: a[0].min(b[0]) * width,
        y0: a[1].min(b[1]) * width,
        x1: a[0].max(b[0]) * width,
        y1: a[1].max(b[1]) * width,
    });
    points.chain(boxes).collect()
}

#[cfg(test)]
mod tests;
