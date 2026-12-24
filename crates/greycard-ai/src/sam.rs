//! Objects: Segment Anything 2.1 from points and boxes. The image is
//! embedded once, then every prompt is a decoder call of a few
//! milliseconds, which is what makes click-to-mask feel instant.

use ort::session::builder::GraphOptimizationLevel;
use ort::value::Tensor;

use crate::image::{IMAGENET_MEAN, IMAGENET_STD, Mask, Rgb8};
use crate::registry::{Model, SAM};
use crate::runtime::{self, Error, Loaded, Provider, Result};
use crate::store::Store;

/// The model's square.
pub const SIZE: usize = 1024;
/// The decoder's mask side.
pub const MASK: usize = 256;

/// The three feature maps the encoder gives the decoder.
pub struct Embedding {
    high: Vec<f32>,
    mid: Vec<f32>,
    low: Vec<f32>,
}

const HIGH: [usize; 4] = [1, 32, 256, 256];
const MID: [usize; 4] = [1, 64, 128, 128];
const LOW: [usize; 4] = [1, 256, 64, 64];

/// A prompt, in image fractions: (0, 0) top left, (1, 1) bottom right.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Prompt {
    /// A click: inside the object, or (negative) outside it.
    Point { x: f32, y: f32, positive: bool },
    /// A drag: the object's box.
    Box { x0: f32, y0: f32, x1: f32, y1: f32 },
}

/// One of the decoder's three answers to an object's prompts.
#[derive(Debug, Clone, PartialEq)]
pub struct Answer {
    /// `MASK`×`MASK` in the model's stretched square: over nothing is
    /// the object.
    pub logits: Vec<f32>,
    /// The model's own estimate of how good it is.
    pub score: f32,
}

pub struct Sam {
    encoder: Loaded,
    decoder: Loaded,
}

/// The providers SAM is tried on, of those `given`: not Core ML,
/// which would only add sessions and warm runs at every load.
pub fn offered(given: &[Provider]) -> Vec<Provider> {
    Provider::without_core_ml(given)
}

impl Sam {
    pub fn load(store: &Store, providers: &[Provider]) -> Result<Self> {
        Self::load_model(store, &SAM, providers)
    }

    /// [`Sam::load`] with `model`, one of [`SAM`]'s inputs and answers:
    /// it, or `registry::SAM_LARGE`.
    pub fn load_model(store: &Store, model: &Model, providers: &[Provider]) -> Result<Self> {
        if !store.have(model) {
            return Err(Error::Missing(model.name));
        }
        let providers = &offered(providers);
        // Level1: ORT 1.28's transpose optimizer throws on this export
        // at higher levels.
        let level = GraphOptimizationLevel::Level1;
        let encoder = runtime::open(
            &store.path(model, &model.files[0]),
            level,
            providers,
            Some(runtime::Remembered {
                store_root: store.root(),
                model: model.id,
                hash: model.files[0].sha256,
            }),
            |s| {
                let zeros =
                    Tensor::from_array(([1usize, 3, SIZE, SIZE], vec![0.0f32; 3 * SIZE * SIZE]))?;
                s.run(ort::inputs!["pixel_values" => zeros])?;
                Ok(())
            },
        )?;
        let decoder = runtime::open(
            &store.path(model, &model.files[2]),
            level,
            providers,
            Some(runtime::Remembered {
                store_root: store.root(),
                model: model.id,
                hash: model.files[2].sha256,
            }),
            |s| {
                let feed = decoder_inputs(
                    &Embedding {
                        high: vec![0.0; HIGH.iter().product()],
                        mid: vec![0.0; MID.iter().product()],
                        low: vec![0.0; LOW.iter().product()],
                    },
                    &[Prompt::Point {
                        x: 0.5,
                        y: 0.5,
                        positive: true,
                    }],
                )?;
                s.run(feed)?;
                Ok(())
            },
        )?;
        Ok(Self { encoder, decoder })
    }

    pub fn providers(&self) -> (Provider, Provider) {
        (self.encoder.provider, self.decoder.provider)
    }

    /// Embed the image: the slow half, once an image. Sampled a point a
    /// pixel, which a Sky's outline was fitted on; an Object's is
    /// [`Sam::embed_antialiased`].
    pub fn embed(&mut self, image: &Rgb8) -> Result<Embedding> {
        self.embed_planes(image.to_planes(SIZE, IMAGENET_MEAN, IMAGENET_STD))
    }

    /// [`Sam::embed`] with every pixel of the image counted on the way
    /// down to the model's square, as the model was trained.
    pub fn embed_antialiased(&mut self, image: &Rgb8) -> Result<Embedding> {
        self.embed_planes(planes_antialiased(image))
    }

    fn embed_planes(&mut self, planes: Vec<f32>) -> Result<Embedding> {
        let input = Tensor::from_array(([1usize, 3, SIZE, SIZE], planes))?;
        let outputs = self
            .encoder
            .session
            .run(ort::inputs!["pixel_values" => input])?;
        let take = |name: &str, dims: [usize; 4]| -> Result<Vec<f32>> {
            let (shape, data) = outputs[name].try_extract_tensor::<f32>()?;
            if data.len() != dims.iter().product::<usize>() {
                return Err(Error::Shape(format!("{name}: {shape}")));
            }
            Ok(data.to_vec())
        };
        Ok(Embedding {
            high: take("image_embeddings.0", HIGH)?,
            mid: take("image_embeddings.1", MID)?,
            low: take("image_embeddings.2", LOW)?,
        })
    }

    /// The mask for `prompts` on an embedded image, `MASK`×`MASK` in
    /// the model's stretched square, and the model's own estimate of
    /// how good it is (the worst over the objects).
    ///
    /// The decoder answers one object a call: a box, with the clicks
    /// that go with it ([`objects`]), or the clicks in no box. Several
    /// boxes are several objects, decoded one at a time and joined;
    /// passing them in one call makes the model answer with one mask a
    /// box, and with clicks as well it cannot shape its prompt at all.
    pub fn decode(&mut self, embedding: &Embedding, prompts: &[Prompt]) -> Result<(Mask, f32)> {
        self.decode_joined(embedding, &objects(prompts, |b| b))
    }

    /// [`Sam::decode`] with the clicks as they went before
    /// `object-2`: one that takes away outside every box is dropped. For
    /// the trial of the two side by side (`GREYCARD_OBJECT_LEGACY`).
    pub fn decode_legacy(
        &mut self,
        embedding: &Embedding,
        prompts: &[Prompt],
    ) -> Result<(Mask, f32)> {
        self.decode_joined(embedding, &objects_legacy(prompts))
    }

    fn decode_joined(
        &mut self,
        embedding: &Embedding,
        objects: &[Vec<Prompt>],
    ) -> Result<(Mask, f32)> {
        if objects.is_empty() {
            return Err(Error::Shape("no prompts".into()));
        }
        let mut logits = vec![f32::NEG_INFINITY; MASK * MASK];
        let mut score = f32::INFINITY;
        for object in objects {
            // Three candidates for the ambiguity of a prompt; take the
            // one the model rates best.
            let best = self
                .answers(embedding, object)?
                .into_iter()
                .max_by(|a, b| a.score.total_cmp(&b.score))
                .expect("three candidates");
            for (a, b) in logits.iter_mut().zip(best.logits) {
                *a = a.max(b);
            }
            score = score.min(best.score);
        }
        Ok((Mask::from_logits(MASK, MASK, &logits), score))
    }

    /// The three answers to one object's prompts: a box at most, and
    /// clicks.
    pub fn answers(&mut self, embedding: &Embedding, prompts: &[Prompt]) -> Result<Vec<Answer>> {
        let feed = decoder_inputs(embedding, prompts)?;
        let outputs = self.decoder.session.run(feed)?;
        let (_, scores) = outputs["iou_scores"].try_extract_tensor::<f32>()?;
        let (shape, masks) = outputs["pred_masks"].try_extract_tensor::<f32>()?;
        let n = MASK * MASK;
        if masks.len() != 3 * n || scores.len() != 3 {
            return Err(Error::Shape(format!("pred_masks {shape}")));
        }
        Ok((0..3)
            .map(|k| Answer {
                logits: masks[k * n..(k + 1) * n].to_vec(),
                score: scores[k],
            })
            .collect())
    }
}

/// `image` stretched to the model's square by a triangle filter as wide
/// as the scale when shrinking, normalized, channels planar.
fn planes_antialiased(image: &Rgb8) -> Vec<f32> {
    let src: Vec<f32> = image.data.iter().map(|&v| v as f32 / 255.0).collect();
    let small = crate::sky::resize_triangle(&src, image.width, image.height, SIZE, SIZE);
    let n = SIZE * SIZE;
    let mut planes = vec![0.0f32; 3 * n];
    for (i, p) in small.as_chunks::<3>().0.iter().enumerate() {
        for c in 0..3 {
            planes[c * n + i] = (p[c] - IMAGENET_MEAN[c]) / IMAGENET_STD[c];
        }
    }
    planes
}

/// Whether (`x`, `y`) is in `b` (x0, y0, x1, y1), its edges included.
pub(crate) fn within(b: [f32; 4], x: f32, y: f32) -> bool {
    (b[0]..=b[2]).contains(&x) && (b[1]..=b[3]).contains(&y)
}

/// The prompts as objects for the decoder: each box with its clicks,
/// then the clicks that add in no box, with every click that takes
/// away. In whatever units the prompts are in.
///
/// A click that adds goes to each box it is in, and is an object of its
/// own where it is in none. One that takes away is told to every object
/// it may be meant for, since they are joined after, and a spot left in
/// one is left in the whole: to the loose clicks, and to each box whose
/// `reach` (the box, and what of the picture round it its object is
/// looked for in) holds it, or the nearest box where none does. Alone,
/// with nothing to take from, such clicks are no object. (One past all
/// a box is looked at in is left out when that box is asked: its mask
/// is nothing out there already.)
pub fn objects(prompts: &[Prompt], reach: impl Fn([f32; 4]) -> [f32; 4]) -> Vec<Vec<Prompt>> {
    let boxes: Vec<[f32; 4]> = prompts
        .iter()
        .filter_map(|p| match *p {
            Prompt::Box { x0, y0, x1, y1 } => Some([x0, y0, x1, y1]),
            Prompt::Point { .. } => None,
        })
        .collect();
    let reaches: Vec<[f32; 4]> = boxes.iter().map(|&b| reach(b)).collect();
    let mut objects: Vec<Vec<Prompt>> = boxes
        .iter()
        .map(|&[x0, y0, x1, y1]| vec![Prompt::Box { x0, y0, x1, y1 }])
        .collect();
    let mut loose = Vec::new();
    for p in prompts {
        let Prompt::Point { x, y, positive } = *p else {
            continue;
        };
        let holds = |i: usize| within(boxes[i], x, y) || (!positive && within(reaches[i], x, y));
        let mut to: Vec<usize> = (0..boxes.len()).filter(|&i| holds(i)).collect();
        if to.is_empty() && !positive {
            let away = |b: [f32; 4]| {
                let dx = (b[0] - x).max(x - b[2]).max(0.0);
                let dy = (b[1] - y).max(y - b[3]).max(0.0);
                dx.hypot(dy)
            };
            to.extend((0..boxes.len()).min_by(|&a, &b| away(boxes[a]).total_cmp(&away(boxes[b]))));
        }
        if to.is_empty() || !positive {
            loose.push(*p);
        }
        for i in to {
            objects[i].push(*p);
        }
    }
    if loose
        .iter()
        .any(|p| matches!(p, Prompt::Point { positive: true, .. }))
    {
        objects.push(loose);
    }
    objects
}

/// [`objects`] as it was before `object-2`: each box with the clicks
/// inside it (a click in two boxes goes to both), then the clicks in
/// no box, if a positive one is among them; negatives alone say
/// nothing.
fn objects_legacy(prompts: &[Prompt]) -> Vec<Vec<Prompt>> {
    let boxes: Vec<Prompt> = prompts
        .iter()
        .filter(|p| matches!(p, Prompt::Box { .. }))
        .copied()
        .collect();
    let mut objects: Vec<Vec<Prompt>> = boxes.iter().map(|b| vec![*b]).collect();
    let mut loose = Vec::new();
    for p in prompts {
        let Prompt::Point { x, y, .. } = *p else {
            continue;
        };
        let mut inside = false;
        for (object, b) in objects.iter_mut().zip(&boxes) {
            if let Prompt::Box { x0, y0, x1, y1 } = *b
                && (x0..=x1).contains(&x)
                && (y0..=y1).contains(&y)
            {
                object.push(*p);
                inside = true;
            }
        }
        if !inside {
            loose.push(*p);
        }
    }
    if loose
        .iter()
        .any(|p| matches!(p, Prompt::Point { positive: true, .. }))
    {
        objects.push(loose);
    }
    objects
}

type Feed = Vec<(&'static str, ort::value::DynValue)>;

fn decoder_inputs(embedding: &Embedding, prompts: &[Prompt]) -> ort::Result<Feed> {
    let mut points = Vec::new();
    let mut labels = Vec::new();
    let mut boxes = Vec::new();
    for p in prompts {
        match *p {
            Prompt::Point { x, y, positive } => {
                points.extend([x * SIZE as f32, y * SIZE as f32]);
                labels.push(if positive { 1i64 } else { 0 });
            }
            Prompt::Box { x0, y0, x1, y1 } => {
                boxes.extend([x0, y0, x1, y1].map(|v| v * SIZE as f32));
            }
        }
    }
    let np = labels.len();
    let nb = boxes.len() / 4;
    Ok(vec![
        (
            "input_points",
            Tensor::from_array(([1usize, 1, np, 2], points))?.into_dyn(),
        ),
        (
            "input_labels",
            Tensor::from_array(([1usize, 1, np], labels))?.into_dyn(),
        ),
        (
            "input_boxes",
            Tensor::from_array(([1usize, nb, 4], boxes))?.into_dyn(),
        ),
        (
            "image_embeddings.0",
            Tensor::from_array((HIGH, embedding.high.clone()))?.into_dyn(),
        ),
        (
            "image_embeddings.1",
            Tensor::from_array((MID, embedding.mid.clone()))?.into_dyn(),
        ),
        (
            "image_embeddings.2",
            Tensor::from_array((LOW, embedding.low.clone()))?.into_dyn(),
        ),
    ])
}

#[cfg(test)]
mod tests {
    #[test]
    fn sam_is_never_tried_on_core_ml() {
        use crate::Provider;
        let all = [Provider::CoreMl, Provider::WebGpu, Provider::Cpu];
        assert_eq!(super::offered(&all), [Provider::WebGpu, Provider::Cpu]);
    }

    use super::*;

    fn point(x: f32, y: f32, positive: bool) -> Prompt {
        Prompt::Point { x, y, positive }
    }

    fn boxed(x0: f32, y0: f32, x1: f32, y1: f32) -> Prompt {
        Prompt::Box { x0, y0, x1, y1 }
    }

    /// A box's reach as far again each way as `by`.
    fn grown(by: f32) -> impl Fn([f32; 4]) -> [f32; 4] {
        move |b| [b[0] - by, b[1] - by, b[2] + by, b[3] + by]
    }

    #[test]
    fn boxes_are_objects_and_clicks_go_to_the_box_they_are_in() {
        let a = boxed(0.0, 0.0, 0.4, 0.4);
        let b = boxed(0.5, 0.5, 0.9, 0.9);
        let prompts = [
            point(0.1, 0.1, true),
            a,
            point(0.7, 0.7, false),
            b,
            point(0.45, 0.95, true),
            point(0.2, 0.9, false),
        ];
        // The click that takes away in no box goes to the nearest, and
        // both that take away go to the loose object as well.
        assert_eq!(
            objects(&prompts, |b| b),
            vec![
                vec![a, point(0.1, 0.1, true)],
                vec![b, point(0.7, 0.7, false), point(0.2, 0.9, false)],
                vec![
                    point(0.7, 0.7, false),
                    point(0.45, 0.95, true),
                    point(0.2, 0.9, false)
                ],
            ]
        );
        // Before, it was the loose object's alone.
        assert_eq!(
            objects_legacy(&prompts),
            vec![
                vec![a, point(0.1, 0.1, true)],
                vec![b, point(0.7, 0.7, false)],
                vec![point(0.45, 0.95, true), point(0.2, 0.9, false)],
            ]
        );
    }

    /// The right click on a leak outside the one box drawn is that
    /// box's, however far off: it was dropped.
    #[test]
    fn a_click_that_takes_away_outside_the_one_box_is_that_boxs() {
        let a = boxed(0.0, 0.0, 0.4, 0.4);
        for away in [point(0.42, 0.2, false), point(0.8, 0.8, false)] {
            assert_eq!(objects(&[a, away], |b| b), vec![vec![a, away]]);
            assert_eq!(objects_legacy(&[a, away]), vec![vec![a]]);
        }
    }

    /// Of several boxes, it goes to those whose reach holds it, and to
    /// the nearest where none does.
    #[test]
    fn a_click_that_takes_away_goes_to_the_boxes_that_reach_it() {
        let a = boxed(0.1, 0.1, 0.2, 0.2);
        let b = boxed(0.3, 0.1, 0.4, 0.2);
        let c = boxed(0.7, 0.7, 0.8, 0.8);
        let click = |x, y| {
            let p = point(x, y, false);
            objects(&[a, b, c, p], grown(0.06))
                .iter()
                .map(|o| o.contains(&p))
                .collect::<Vec<_>>()
        };
        assert_eq!(click(0.21, 0.15), [true, false, false], "just outside a");
        assert_eq!(click(0.25, 0.15), [true, true, false], "between the two");
        assert_eq!(click(0.75, 0.83), [false, false, true], "just outside c");
        assert_eq!(click(0.75, 0.5), [false, false, true], "in no reach");
        assert_eq!(click(0.15, 0.15), [true, false, false], "in a alone");
        // One that adds is a box's only from inside it.
        let adds = point(0.21, 0.15, true);
        assert_eq!(
            objects(&[a, b, c, adds], grown(0.06)),
            vec![vec![a], vec![b], vec![c], vec![adds]]
        );
    }

    /// With no box, as a Sky asks: the clicks are one object, in the
    /// order they came, and none that adds is none at all.
    #[test]
    fn clicks_alone_are_one_object_as_they_were() {
        let (add, cut) = (point(0.8, 0.8, true), point(0.2, 0.3, false));
        for prompts in [
            vec![add],
            vec![add, cut],
            vec![cut, add, cut],
            vec![add, add],
        ] {
            assert_eq!(objects(&prompts, |b| b), vec![prompts.clone()]);
            assert_eq!(objects_legacy(&prompts), vec![prompts]);
        }
        assert!(objects(&[cut], |b| b).is_empty());
        assert!(objects(&[cut, cut], |b| b).is_empty());
        assert!(objects(&[], |b| b).is_empty());
    }

    /// A checkerboard a pixel fine is the grey it averages to, where a
    /// point a pixel reads one of its squares; a flat picture is flat,
    /// shrunk or grown.
    #[test]
    fn the_antialiased_input_averages_what_it_shrinks() {
        let picture = |side: usize, f: &dyn Fn(usize, usize) -> u8| {
            let data = (0..side * side)
                .flat_map(|k| [f(k % side, k / side); 3])
                .collect();
            Rgb8::new(side, side, data)
        };
        let shown = |planes: &[f32]| planes[SIZE * 512 + 512] * IMAGENET_STD[0] + IMAGENET_MEAN[0];
        let fine = picture(3 * SIZE, &|x, y| if (x + y) % 2 == 0 { 255 } else { 0 });
        let planes = planes_antialiased(&fine);
        assert!((shown(&planes) - 0.5).abs() < 0.08, "{}", shown(&planes));
        let aliased = shown(&fine.to_planes(SIZE, IMAGENET_MEAN, IMAGENET_STD));
        assert!((aliased - 0.5).abs() > 0.4, "{aliased}");
        for side in [300, 1500] {
            let planes = planes_antialiased(&picture(side, &|_, _| 80));
            assert_eq!(planes.len(), 3 * SIZE * SIZE);
            assert!((shown(&planes) - 80.0 / 255.0).abs() < 1e-4);
        }
    }
}
