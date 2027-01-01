//! The reduced develop of a held slider: what it is made of, that it is
//! made once a drag, what is developed in full instead, and that the
//! develop after it is the one it would have been.

use super::develop::{Round, develop_round};
use super::held::{Held, develop_held, print_up};
use super::seen::Seen;
use super::tests::{aberrated_frame, read_viewport, skipped};
use super::*;
use crate::stages::{
    Keep, Purpose, Stage, Step, held_factor, held_purpose, may_reduce_held, stages,
};
use crate::walk::{Hold, NoHold};
use greycard_core::develop::{dehaze, local_contrast};
use greycard_render::reduce::reduce_to_cover;

/// Sides no factor here divides.
const W: usize = 641;
const H: usize = 479;

/// The edit a drag starts from: the capture sharpen on, as a new raw's
/// is, so a picture without it is another one.
fn start() -> Edit {
    let mut edit = Edit::default();
    edit.light.exposure = 0.5;
    edit.sharpen.auto_radius = false;
    edit
}

fn detail(clarity: f32, dehaze: f32) -> Edit {
    let mut edit = start();
    edit.detail.clarity = clarity;
    edit.detail.dehaze = dehaze;
    edit
}

/// The open frame in the worker's hands, on a device.
struct Open {
    input: Input,
    base: Option<FrameKept>,
    held: Option<FrameKept>,
    ai: Ai,
    gpu: Option<greycard_gpu::Context>,
    generation: u64,
}

impl Open {
    /// The pixels of an export of the open frame at `edit`, on the
    /// device, and of the frame with nothing of it open.
    fn exported(&mut self, edit: &Edit) -> Vec<u16> {
        self.export(edit, true)
    }

    fn unopened(&mut self, edit: &Edit) -> Vec<u16> {
        self.export(edit, false)
    }

    fn export(&mut self, edit: &Edit, open: bool) -> Vec<u16> {
        let settings = greycard_render::export::Settings {
            format: greycard_render::export::Format::Tiff,
            ..Default::default()
        };
        let deliver: Deliver = Arc::new(|_| {});
        let (rendered, left_out) = super::export::render_open(
            edit,
            0,
            &self.input,
            self.base.as_ref().filter(|_| open),
            &mut WorkerModels::new(&mut self.ai, None, &deliver, 0),
            None,
            &mut self.gpu,
            &settings,
        )
        .expect("exported");
        assert!(left_out.is_empty(), "{left_out:?}");
        match rendered.pixels {
            greycard_render::export::Pixels::Sixteen(p) => p,
            _ => panic!("a 16-bit file"),
        }
    }

    fn new(what: &str) -> Option<Self> {
        let Ok(ctx) = greycard_gpu::Context::own() else {
            skipped(what);
            return None;
        };
        Some(Self {
            input: Input::Raw(Arc::new(aberrated_frame(W, H))),
            base: None,
            held: None,
            ai: Ai::new(),
            gpu: Some(ctx),
            generation: 0,
        })
    }

    /// A develop in full, as the engine's loop makes one: what the drag
    /// kept goes first.
    fn full(&mut self, edit: &Edit) -> WorkingImage {
        match self.at_rest(edit) {
            Developed::Texture(t) => read_viewport(self.gpu.as_ref().unwrap(), &t),
            _ => panic!("a whole develop on the device"),
        }
    }

    /// [`Open::full`], its picture as the window is given it.
    fn at_rest(&mut self, edit: &Edit) -> Developed {
        self.held = None;
        self.generation += 1;
        let (outcome, _) = develop_job(
            &self.input,
            edit,
            0,
            self.generation,
            &mut self.base,
            &mut self.ai,
            None,
            None,
            &mut self.gpu,
            &(Arc::new(|_| {}) as Deliver),
        );
        let Outcome::Developed {
            image,
            settles: false,
            ..
        } = outcome
        else {
            panic!("a whole develop");
        };
        image
    }

    fn try_held(&mut self, edit: &Edit, factor: u32, hold: &dyn Hold) -> Held {
        self.generation += 1;
        develop_held(
            &self.input,
            edit,
            (0, self.generation, factor),
            self.base.as_mut(),
            &mut self.held,
            &mut self.ai,
            (None, None),
            &mut self.gpu,
            &(Arc::new(|_| {}) as Deliver),
            hold,
        )
    }

    /// A held move's picture, and the size it is drawn as.
    fn held(&mut self, edit: &Edit, factor: u32) -> (WorkingImage, (u32, u32)) {
        let outcome = match self.try_held(edit, factor, &NoHold) {
            Held::Made(outcome) => *outcome,
            Held::GaveWay => panic!("gave way"),
            Held::Cannot(why) => panic!("{why}"),
        };
        let Outcome::Developed {
            image,
            generation,
            settles,
            sharpen,
            ..
        } = outcome
        else {
            panic!("a picture");
        };
        assert_eq!(generation, self.generation);
        assert!(settles, "never the picture at rest");
        assert!(sharpen.is_none(), "no capture sharpen");
        let size = (image.width(), image.height());
        let Developed::Reduced { texture, full } = image else {
            panic!("a reduced picture");
        };
        assert_eq!(size, full, "its size is the develop's it stands for");
        (read_viewport(self.gpu.as_ref().unwrap(), &texture), full)
    }
}

fn same(a: &WorkingImage, b: &WorkingImage) -> bool {
    (a.width, a.height) == (b.width, b.height)
        && a.data
            .iter()
            .zip(&b.data)
            .all(|(a, b)| a.to_bits() == b.to_bits())
}

/// The line the maintainer cares about: the develop after a drag is, to
/// the bit, the one of a session that had no drag, and what the frame
/// keeps for an export and the next develop is the very pictures it
/// kept before.
#[test]
fn the_develop_after_a_drag_is_the_one_without_it() {
    let what = "the develop after a held drag";
    let Some(mut dragged) = Open::new(what) else {
        return;
    };
    let mut plain = Open::new(what).expect("as the first");
    for open in [&mut dragged, &mut plain] {
        open.full(&detail(0.2, 0.0));
    }
    let kept = |o: &Open| {
        let k = &o.base.as_ref().unwrap().kept;
        [Keep::Base, Keep::Patched].map(|at| k.picture(at).expect("kept").clone())
    };
    let stamp = dragged.base.as_ref().unwrap().stamp;
    let before = kept(&dragged);
    for (clarity, dehaze) in [(0.3, 0.0), (0.6, 0.0), (0.0, 0.0), (0.6, 0.4)] {
        dragged.held(&detail(clarity, dehaze), 2);
    }
    for (was, is) in before.iter().zip(kept(&dragged)) {
        assert!(Arc::ptr_eq(was, &is), "the frame's own point");
    }
    let base = dragged.base.as_ref().unwrap();
    assert_eq!(base.stamp, stamp, "no new base for the masks");
    let last = detail(0.7, 0.3);
    let after = dragged.full(&last);
    assert!(dragged.held.is_none(), "let go");
    assert!(same(&after, &plain.full(&last)));
    // And the frame keeps the same points for the next one.
    for keep in [Keep::Base, Keep::Patched, Keep::PreSharpen] {
        let holds = |o: &Open| o.base.as_ref().unwrap().kept.holds(keep);
        assert!(holds(&dragged) && holds(&plain), "{keep:?}");
    }
}

/// The same with a curved linear mask in the edit, its curvature moved
/// between the drags: the mask is the finish's alone, so the drag is
/// still drawn reduced, and the develop after it is to the bit the one
/// of a session without a drag, and the one of the edit without a mask.
#[test]
fn a_curved_mask_leaves_the_develop_after_a_drag_as_it_was() {
    use greycard_edit::mask::{Component, Shape};
    let curved = |clarity: f32, curvature: f32| {
        let mut edit = detail(clarity, 0.0);
        let mut a = greycard_edit::Adjustment::default();
        a.look.light.exposure = -0.7;
        a.mask.components.push(Component {
            shape: Shape::Linear {
                from: [0.5, 0.1],
                to: [0.5, 0.4],
                curvature,
            },
            ..Default::default()
        });
        edit.adjustments.push(a);
        edit
    };
    assert!(may_reduce_held(&curved(0.3, 1.2)));
    let Some(mut dragged) = Open::new("a drag with a curved mask") else {
        return;
    };
    let mut plain = Open::new("as the first").expect("as the first");
    for open in [&mut dragged, &mut plain] {
        open.full(&curved(0.2, 0.0));
    }
    for (clarity, curvature) in [(0.3, 0.0), (0.5, 1.2), (0.6, -2.0)] {
        dragged.held(&curved(clarity, curvature), 2);
    }
    let last = curved(0.7, -2.0);
    let after = dragged.full(&last);
    assert!(same(&after, &plain.full(&last)), "with no drag");
    assert!(same(&after, &plain.full(&detail(0.7, 0.0))), "with no mask");
}

/// A held move's picture is the ops run by hand on the CPU, the
/// reference: the picture the Detail section starts from, reduced, then
/// the local contrast and the dehaze at that size, and nothing after.
#[test]
fn a_held_picture_is_the_reduced_picture_through_the_detail_section() {
    let Some(mut open) = Open::new("a held picture against the CPU") else {
        return;
    };
    open.full(&start());
    let mut edit = detail(0.5, 0.4);
    edit.detail.texture = 0.3;
    edit.detail.structure = 0.6;
    for factor in [2, 3] {
        let base = open.base.as_ref().unwrap();
        let mut want = reduce_to_cover(&base.patched_picture(), factor as usize);
        let clip = base.meta.clip_level;
        local_contrast::local_contrast(&mut want, &edit.detail.options().unwrap(), clip);
        dehaze::dehaze(&mut want, &edit.detail.dehaze_options().unwrap());
        let (got, full) = open.held(&edit, factor);
        assert_eq!(full, (W as u32, H as u32));
        let k = factor as usize;
        assert_eq!((got.width, got.height), (W.div_ceil(k), H.div_ceil(k)));
        let worst = (got.data.iter().zip(&want.data))
            .map(|(a, b)| (a - b).abs())
            .fold(0.0, f32::max);
        assert!(worst < 4e-3, "by {factor}: {worst} off the reference");
    }
}

/// With every Detail slider at zero, where a drag passes, nothing runs
/// on the device: the picture is the reduced one, and reduced still.
#[test]
fn a_held_picture_at_zero_is_the_reduced_picture() {
    let Some(mut open) = Open::new("a held picture at zero") else {
        return;
    };
    open.full(&detail(0.3, 0.0));
    let want = reduce_to_cover(&open.base.as_ref().unwrap().patched_picture(), 2);
    let (got, _) = open.held(&start(), 2);
    let worst = (got.data.iter().zip(&want.data))
        .map(|(a, b)| (a - b).abs())
        .fold(0.0, f32::max);
    assert!(worst < 1e-3, "half floats of it: {worst}");
}

/// The picture is reduced by a drag's first develop and read by the
/// rest; the next drag, after a develop in full, reduces its own.
#[test]
fn a_drag_reduces_its_picture_once() {
    let Some(mut open) = Open::new("a drag's one reduce") else {
        return;
    };
    open.full(&detail(0.05, 0.0));
    let kept = &open.base.as_ref().unwrap().kept;
    assert!(kept.holds(Keep::PreSharpen), "on the card");
    let reduced = |o: &Open| {
        let held = o.held.as_ref().expect("kept between the moves");
        held.kept.picture(Keep::Held).expect("reduced").clone()
    };
    open.held(&detail(0.1, 0.0), 2);
    let first = reduced(&open);
    open.held(&detail(0.2, 0.0), 2);
    open.held(&detail(0.2, 0.5), 2);
    assert!(Arc::ptr_eq(&first, &reduced(&open)), "made once");
    let kept = &open.base.as_ref().unwrap().kept;
    assert!(
        !kept.holds(Keep::PreSharpen),
        "the last develop's picture before the sharpen is off the card"
    );
    open.full(&detail(0.2, 0.5));
    open.held(&detail(0.3, 0.5), 2);
    assert!(!Arc::ptr_eq(&first, &reduced(&open)), "the next drag's own");
}

/// [`start`] under a film, on greycard-film's made pack.
fn printed(exposure: f32) -> Edit {
    let pack = crate::film::use_made_pack();
    let mut edit = start();
    edit.light.exposure = exposure;
    edit.film.enabled = true;
    edit.film.negative = crate::film::default_negative(&pack).unwrap();
    edit.film.paper = crate::film::default_paper(&pack, &edit.film.negative).unwrap();
    edit.film.base = Some(-0.5);
    edit
}

/// Under a film too the develop after a drag, of the Exposure, a Bloom,
/// a film's own slider, or Clarity, is to the bit the one of a session
/// without it.
#[test]
fn the_print_after_a_drag_is_the_one_without_it() {
    let Some(mut dragged) = Open::new("the print after a held drag") else {
        return;
    };
    let mut plain = Open::new("as the first").expect("as the first");
    type Move = fn(&mut Edit, f32);
    let drags: [(&str, Move); 4] = [
        ("Exposure", |e, v| e.light.exposure = v),
        ("the film's Exposure", |e, v| e.film.exposure = v),
        ("Bloom", |e, v| {
            e.effects.bloom.enabled = true;
            e.effects.bloom.amount = v;
        }),
        ("Clarity", |e, v| e.detail.clarity = v),
    ];
    for (what, set) in drags {
        let mut from = printed(0.2);
        from.detail.clarity = 0.05;
        let at = |v: f32| {
            let mut edit = from.clone();
            set(&mut edit, v);
            edit
        };
        for open in [&mut dragged, &mut plain] {
            open.full(&from);
        }
        let mut last = None;
        for v in [0.3, 0.9, 0.6] {
            let (held, _) = dragged.held(&at(v), 2);
            assert!(last.is_none_or(|l| !same(&l, &held)), "{what}: moves");
            last = Some(held);
        }
        let after = dragged.full(&at(0.7));
        assert!(same(&after, &plain.full(&at(0.7))), "{what}");
    }
}

/// A held picture under a film is, against the CPU's reference, the
/// picture the Detail section starts from, reduced, and printed as the
/// whole print is seen that small; it is drawn as a print, its regions
/// placed among the print's own cells on the whole picture's plane; and
/// neither the whole print's rate nor its room is judged by it.
#[test]
fn a_held_print_is_the_reduced_picture_s() {
    use crate::film::{Applied, apply};
    let Some(mut open) = Open::new("a held print against the CPU") else {
        return;
    };
    open.full(&printed(0.2));
    let edit = printed(0.8);
    for factor in [2u32, 3] {
        let facts = open.input.walked().facts(0);
        let stage = |purpose: &Purpose| {
            let steps = stages(&edit, purpose, &facts, None);
            let film = steps.ops().find_map(|s| match s {
                Stage::Film(f) => Some(f.clone()),
                _ => None,
            });
            film.expect("printed")
        };
        let held = stage(&Purpose::Held(factor));
        assert_eq!(held.reduced_by, factor);
        let whole = stage(&Purpose::Viewport);
        assert_eq!(whole.reduced_by, 1);
        assert_eq!(
            crate::film::FilmStage {
                reduced_by: 1,
                ..held.clone()
            },
            whole
        );
        let small = reduce_to_cover(
            &open.base.as_ref().unwrap().patched_picture(),
            factor as usize,
        );
        let Ok(Applied::Printed(want, _)) = apply(small, &held, &|| false) else {
            panic!("printed on the CPU");
        };
        let ctx = open.gpu.as_ref().unwrap();
        ctx.note_film_seconds_per_megapixel(7.0);
        let Held::Made(outcome) = open.try_held(&edit, factor, &NoHold) else {
            panic!("made reduced");
        };
        let Outcome::Developed {
            image: Developed::Reduced { texture, .. },
            kind,
            guide,
            ..
        } = *outcome
        else {
            panic!("a reduced picture");
        };
        assert!(kind.is_film());
        let ctx = open.gpu.as_ref().unwrap();
        assert_eq!(ctx.film_seconds_per_megapixel(), Some(7.0), "not noted");
        let got = read_viewport(ctx, &texture);
        assert_eq!((got.width, got.height), (want.width, want.height));
        // A grain's count tipped by one here and there, as the device's
        // print of the whole frame has it: the mean, not the worst.
        let off = (got.data.iter().zip(&want.data))
            .map(|(a, b)| f64::from((a - b).abs()))
            .sum::<f64>()
            / got.data.len() as f64;
        assert!(off < 1e-3, "by {factor}: {off} off the reference");
        let scene = &open.base.as_ref().unwrap().guide;
        assert_eq!((guide.width, guide.height), (scene.width, scene.height));
        assert_eq!(guide.scale, scene.scale);
        assert_eq!(guide.data, scene.data, "the scene's regions");
        assert_ne!(guide.cells, scene.cells, "the print's cells");
        let placed = scene.over_reduced(&want, factor as usize, facts.full());
        for (got, want) in [(&guide.cells, &placed.cells), (&guide.hold, &placed.hold)] {
            assert_eq!(got.len(), want.len());
            let off = (got.iter().zip(want))
                .map(|(a, b)| f64::from((a - b).abs()))
                .sum::<f64>()
                / got.len() as f64;
            assert!(off < 5e-3, "by {factor}: cells {off} stops off");
        }
    }
}

/// The guide's cells the device measures over a print it keeps are the
/// ones the CPU measures over that print read back, blocks that straddle
/// two cells or the picture's edge too; and the viewport's texture is, to
/// the bit, the halves of that print.
#[test]
fn a_print_kept_on_the_device_is_the_one_read_back() {
    use greycard_render::finish::{GuideCells, guide_plane};
    let what = "a held print kept on the device";
    let Ok(ctx) = greycard_gpu::Context::own() else {
        return skipped(what);
    };
    let edit = printed(0.4);
    // Cells of one pixel and of three, by factors that split them.
    for (w, h, factor) in [(641usize, 479usize, 2u32), (2600, 95, 2), (2600, 95, 5)] {
        let frame = Input::Raw(Arc::new(aberrated_frame(w, h)));
        let facts = frame.walked().facts(0);
        let steps = stages(&edit, &Purpose::Held(factor), &facts, None);
        let stage = steps.ops().find_map(|s| match s {
            Stage::Film(f) => Some(f.clone()),
            _ => None,
        });
        let stage = stage.expect("printed");
        let mut full = WorkingImage::new(w, h);
        for (i, px) in full.data.as_chunks_mut::<3>().0.iter_mut().enumerate() {
            let v = 0.9 * (i * 7919 % 1013) as f32 / 1013.0 * (i % w) as f32 / w as f32;
            *px = [v, 0.7 * v + 0.01, 0.4 * v + 0.02];
        }
        let small = reduce_to_cover(&full, factor as usize);
        let size = (small.width, small.height);
        let made = crate::film::Made::of(&ctx, &stage, size, None).unwrap();
        let scene = ctx.upload(&small).unwrap();
        let drawn =
            crate::film::draw_on_device(&ctx, &scene, (w, h), &made, &|| false, &mut |_, _| false);
        let drawn = drawn.unwrap().expect("nothing newer");
        let crate::film::Applied::Printed(back, read) =
            crate::film::apply_on_device(&ctx, &small, &stage, &|| false, &mut |_, _| false)
                .unwrap()
        else {
            panic!("nothing newer");
        };
        assert_eq!(drawn.print, read);
        let bits = |v: &[half::f16]| v.iter().map(|h| h.to_bits()).collect::<Vec<_>>();
        let rows = ctx.read_viewport_rows(&drawn.texture, 0, size.1 as u32);
        let texels: Vec<half::f16> = (rows.unwrap().as_chunks::<2>().0.iter())
            .map(|b| half::f16::from_le_bytes(*b))
            .collect();
        assert_eq!(bits(&texels), bits(&Halves::from_image(&back, None).pixels));
        let guide = guide_plane(&full);
        let want = guide.over_reduced(&back, factor as usize, (w, h));
        assert_eq!(drawn.cells.picture, (w, h));
        assert_eq!(
            GuideCells::grid(w, h),
            (guide.scale, (guide.width, guide.height))
        );
        let got = guide.over_cells(drawn.cells);
        for (got, want) in [(&got.cells, &want.cells), (&got.hold, &want.hold)] {
            assert_eq!(got.len(), want.len());
            let worst = (got.iter().zip(want)).fold(0f32, |m, (a, b)| m.max((a - b).abs()));
            println!("{w}x{h} by {factor}: {worst:.2e} stops");
            assert!(worst < 1e-3, "{w}x{h} by {factor}: {worst} stops");
        }
    }
}

/// Under a film a held move that leaves what is before the film alone
/// prints the scene the last one left on the device, the Detail section
/// not run again; and one that leaves the film alone prints by what the
/// last one made of it.
#[test]
fn a_held_print_makes_again_only_what_moved() {
    let Some(mut open) = Open::new("what a held print makes again") else {
        return;
    };
    let at = |exposure: f32, clarity: f32| {
        let mut edit = printed(exposure);
        edit.detail.clarity = clarity;
        edit
    };
    open.full(&at(0.2, 0.3));
    let scene = |o: &Open| {
        let kept = &o.held.as_ref().expect("a drag's").kept;
        kept.film_scene().expect("on the device").clone()
    };
    open.held(&at(0.3, 0.3), 2);
    let first = scene(&open);
    let _ = crate::film::tests::take_made();
    let (moved, _) = open.held(&at(0.6, 0.3), 2);
    assert!(Arc::ptr_eq(&first, &scene(&open)), "Exposure: one scene");
    assert_eq!(crate::film::tests::take_made(), 1, "another exposure");
    let (clearer, _) = open.held(&at(0.6, 0.8), 2);
    let second = scene(&open);
    assert!(!Arc::ptr_eq(&first, &second), "Clarity: another scene");
    assert_eq!(crate::film::tests::take_made(), 0, "the same film");
    assert!(!same(&moved, &clearer));
    // What was kept through the moves changes nothing: a drag of its own
    // to the same edit is drawn the same.
    open.full(&at(0.2, 0.3));
    let (alone, _) = open.held(&at(0.6, 0.8), 2);
    assert!(same(&clearer, &alone));
}

/// At rest under a film on the device, a move of what the film reads is
/// the print alone, from the developed picture kept before it, and a move
/// of the Detail section is made from before it; the picture of each is,
/// to the bit, the one a frame opened at that edit has, its guide too,
/// and the window is given it as a texture. An export of the open frame,
/// which may start from the same kept picture, is the file of one that
/// is not open.
#[test]
fn a_print_at_rest_starts_from_the_picture_before_it() {
    let what = "a print at rest";
    let Some(mut open) = Open::new(what) else {
        return;
    };
    let at = |exposure: f32, clarity: f32| {
        let mut edit = printed(exposure);
        edit.detail.clarity = clarity;
        edit
    };
    open.full(&at(0.2, 0.3));
    let developed = |o: &Open| {
        let kept = &o.base.as_ref().unwrap().kept;
        kept.picture(Keep::Developed).expect("kept").clone()
    };
    let first = developed(&open);
    for (exposure, clarity, prints_alone) in
        [(0.6, 0.3, true), (-0.4, 0.3, true), (0.6, 0.7, false)]
    {
        let edit = at(exposure, clarity);
        let moved = open.full(&edit);
        assert_eq!(Arc::ptr_eq(&first, &developed(&open)), prints_alone);
        let base = open.base.as_ref().unwrap();
        assert!(base.printed.is_none(), "on the device, not in memory");
        let mut alone = Open::new(what).expect("as the first");
        assert!(same(&moved, &alone.full(&edit)), "{exposure}, {clarity}");
        assert_eq!(base.guide, alone.base.as_ref().unwrap().guide);
        assert!(
            open.exported(&edit) == alone.unopened(&edit),
            "the export, {exposure}, {clarity}"
        );
    }
}

/// A held print says what it is printed on, move by move, though the
/// scene it prints stays the last move's: Auto reads the picture only
/// where that is the film the edit asks for.
#[test]
fn a_held_print_names_the_film_of_its_own_move() {
    let Some(mut open) = Open::new("what a held print is printed on") else {
        return;
    };
    open.full(&printed(0.2));
    for (exposure, filter) in [
        (0.0, greycard_edit::LensFilter::None),
        (0.5, greycard_edit::LensFilter::None),
        (0.5, greycard_edit::LensFilter::Red),
    ] {
        let mut edit = printed(0.2);
        edit.film.exposure = exposure;
        edit.film.filter = filter;
        let Held::Made(outcome) = open.try_held(&edit, 2, &NoHold) else {
            panic!("made reduced");
        };
        let Outcome::Developed { guide, .. } = *outcome else {
            panic!("a picture");
        };
        let before = guide.before_film.as_ref().expect("the scene printed");
        let asked = crate::film::stock_here(&edit.film).flatten();
        assert_eq!(Some(before.stock()), asked.as_ref());
    }
}

/// The bits of a develop at rest's picture.
fn bits(gpu: &Option<greycard_gpu::Context>, image: &Developed) -> Vec<u16> {
    match image {
        Developed::Texture(t) => (gpu.as_ref().unwrap())
            .read_viewport_rows(t, 0, t.height())
            .unwrap()
            .as_chunks::<2>()
            .0
            .iter()
            .map(|b| u16::from_le_bytes(*b))
            .collect(),
        Developed::Halves(h) => h.pixels.iter().map(|p| p.to_bits()).collect(),
        Developed::Reduced { .. } => panic!("not at rest"),
    }
}

/// Every edit here in turn on one open frame, each with a held drag
/// before it, a leave and a return, and undos: what the window is given is, to
/// the bit, what a frame opened at that edit gives it, and what is before
/// the film is made again exactly where it changed.
#[test]
fn a_session_under_a_film_shows_what_a_fresh_open_does() {
    use greycard_edit::retouch::{Method, Patch};
    let what = "a session under a film";
    let Some(mut open) = Open::new(what) else {
        return;
    };
    let mut fresh = Open::new(what).expect("as the first");
    // One frame, so the steps alone tell the edits apart; a small one,
    // as it is printed some two hundred times.
    open.input = Input::Raw(Arc::new(aberrated_frame(W / 2, H / 2)));
    fresh.input = open.input.clone();
    let start = || {
        let mut edit = printed(0.2);
        edit.detail.clarity = 0.3;
        edit
    };
    type Change = fn(&mut Edit);
    // Whether the scene the film prints is another one.
    let changes: [(&str, bool, Change); 30] = [
        ("Exposure", false, |e| e.light.exposure = 0.7),
        ("Contrast", false, |e| e.light.tone.contrast = 0.4),
        ("Highlights", false, |e| e.light.tone.highlights = -0.6),
        ("the film's Exposure", false, |e| e.film.exposure = 0.5),
        ("the film's filter", false, |e| {
            e.film.filter = greycard_edit::LensFilter::Red
        }),
        ("the film's grain", false, |e| e.film.grain_amount = 0.4),
        ("the color of the film's grain", false, |e| {
            e.film.grain_color_amount = Some(0.2)
        }),
        ("the film's halation", false, |e| {
            e.film.halation_amount = 0.5
        }),
        ("the film's format", false, |e| {
            e.film.format = greycard_edit::FilmFormat::SixSix
        }),
        ("a vignette", false, |e| e.vignette.amount = -0.5),
        ("the crop", false, |e| {
            e.geometry.crop = Some(greycard_edit::geometry::Crop::of([0.1, 0.1, 0.7, 0.7]))
        }),
        ("the output sharpen", false, |e| {
            e.output_sharpen.enabled = !e.output_sharpen.enabled
        }),
        ("White balance", true, |e| {
            e.white_balance = greycard_edit::WhiteBalance::Custom {
                temperature: 4000.0,
                tint: 0.1,
            }
        }),
        ("Noise", true, |e| {
            e.noise.profiled = true;
            e.noise.strength = 0.4;
        }),
        ("the demosaic", true, |e| {
            e.demosaic = greycard_edit::Demosaic::Bilinear
        }),
        ("the lens's CA", true, |e| e.lens.ca_red = 0.5),
        ("the lens's distortion", true, |e| e.lens.manual = 0.3),
        ("a heal", true, |e| {
            e.retouch.patches.push(Patch {
                id: 1,
                method: Method::Heal,
                points: vec![[0.4, 0.4]],
                radius: 0.05,
                source: Some([0.2, 0.1]),
                ..Default::default()
            })
        }),
        ("Clarity", true, |e| e.detail.clarity = 0.6),
        ("Texture", true, |e| e.detail.texture = 0.5),
        ("Structure", true, |e| e.detail.structure = 0.5),
        ("Dehaze", true, |e| e.detail.dehaze = 0.4),
        ("the sharpen's threshold", true, |e| {
            e.sharpen.auto_threshold = false;
            e.sharpen.threshold = 0.4;
        }),
        ("the sharpen's radius", true, |e| e.sharpen.radius = 1.1),
        ("the sharpen's iterations", true, |e| {
            e.sharpen.iterations = 17
        }),
        ("the sharpen off", true, |e| e.sharpen.enabled = false),
        ("a Bloom", true, |e| {
            e.effects.bloom.enabled = true;
            e.effects.bloom.amount = 0.6;
        }),
        ("a mask's Clarity", true, |e| {
            let mut a = range_mask();
            a.look.detail.clarity = 0.5;
            e.adjustments.push(a);
        }),
        ("a mask's Sharpen", true, |e| {
            let mut a = range_mask();
            a.look.detail.sharpen = 0.7;
            e.adjustments.push(a);
        }),
        ("a refined mask", true, |e| {
            let mut a = range_mask();
            a.mask.refine = 0.5;
            a.look.light.exposure = -0.5;
            e.adjustments.push(a);
        }),
    ];
    let scene = |o: &Open| {
        let kept = &o.base.as_ref().unwrap().kept;
        kept.picture(Keep::Developed).cloned()
    };
    // What the window is given of `edit` by a session and by a fresh
    // open of it.
    let check = |open: &mut Open, fresh: &mut Open, what: &str, edit: &Edit| {
        let moved = open.at_rest(edit);
        fresh.base = None;
        let alone = fresh.at_rest(edit);
        assert!(
            bits(&open.gpu, &moved) == bits(&fresh.gpu, &alone),
            "{what}: the picture"
        );
        let (a, b) = (open.base.as_ref().unwrap(), fresh.base.as_ref().unwrap());
        assert_eq!(a.guide, b.guide, "{what}: the guide");
        assert!(a.planes == b.planes, "{what}: the masks' bands");
        assert_eq!(a.meta.source, b.meta.source, "{what}: the print");
        assert_eq!(a.left_out, b.left_out, "{what}");
        assert_eq!(scene(open).is_some(), edit.film.acts(), "{what}: the scene");
    };
    check(&mut open, &mut fresh, "the open", &start());
    for (what, another, change) in &changes {
        let before = scene(&open).expect("kept");
        let mut edit = start();
        change(&mut edit);
        // One that cannot be made reduced leaves the frame as it was too.
        let _ = open.try_held(&edit, 2, &NoHold);
        check(&mut open, &mut fresh, what, &edit);
        let after = scene(&open).expect("kept");
        assert_eq!(!Arc::ptr_eq(&before, &after), *another, "{what}");
        // The Exposure on top of it, then undone together.
        edit.light.exposure -= 0.4;
        check(&mut open, &mut fresh, what, &edit);
        // A Bloom's threshold is set at the stops the scene is shown at.
        let alone = Arc::ptr_eq(&after, &scene(&open).unwrap());
        assert_eq!(alone, *what != "a Bloom", "{what}");
        check(&mut open, &mut fresh, "undone", &start());
    }
    // Every change that leaves the last, one upon another.
    let mut edit = start();
    for (what, _, change) in changes.iter().filter(|(what, ..)| *what != "the crop") {
        change(&mut edit);
        check(&mut open, &mut fresh, what, &edit);
    }
    // The film off and on again, and the frame left and come back to.
    let mut off = edit.clone();
    off.film.enabled = false;
    check(&mut open, &mut fresh, "the film off", &off);
    check(&mut open, &mut fresh, "the film on", &edit);
    open.base.as_mut().unwrap().kept.shelve();
    assert!(scene(&open).is_none(), "a frame left keeps none of it");
    check(&mut open, &mut fresh, "come back to", &edit);
    // Another frame's picture is never taken for this one's, though its
    // steps are the same.
    let other = Input::Raw(Arc::new(aberrated_frame(W / 2, H / 2 - 20)));
    (open.input, fresh.input) = (other.clone(), other);
    let facts = open.input.walked().facts(0);
    open.base.as_mut().unwrap().facts = facts;
    check(&mut open, &mut fresh, "another frame", &edit);
}

/// Where the card has no room for the print the CPU makes it, whole, and
/// the frame holds the print and not the scene as well, as the memory
/// policy counts it; a save has the print in memory.
#[test]
fn a_print_the_card_has_no_room_for_is_held_alone() {
    let Some(mut open) = Open::new("a print the card is short for") else {
        return;
    };
    open.full(&printed(0.2));
    let base = open.base.as_ref().unwrap();
    assert!(base.printed.is_none() && base.kept.holds(Keep::Developed));
    let (w, h) = open.input.walked().facts(0).full();
    (open.gpu.as_ref().unwrap()).film_short_of_memory(w, h);
    let edit = printed(0.6);
    let Developed::Halves(sent) = open.at_rest(&edit) else {
        panic!("the CPU's print");
    };
    assert!(open.gpu.is_some(), "the card is kept for the rest");
    let base = open.base.as_ref().unwrap();
    assert!(!base.kept.holds(Keep::Developed), "one or the other");
    assert!(Arc::ptr_eq(base.printed.as_ref().unwrap(), &sent));
    let mut alone = Open::new("as the first").expect("as the first");
    alone.gpu = None;
    let Developed::Halves(whole) = alone.at_rest(&edit) else {
        panic!("the CPU's print");
    };
    // The colors: the CPU's sharpen says its blend in the alpha.
    let colors = |i: &usize| i % 4 != 3;
    let apart = (0..sent.pixels.len())
        .filter(colors)
        .map(|i| f64::from((sent.pixels[i].to_f32() - whole.pixels[i].to_f32()).abs()))
        .sum::<f64>()
        / sent.pixels.len() as f64;
    assert!(apart < 1e-3, "{apart} from the reference");
}

/// Seen at 1:1 or at fit, a move of the Exposure from a picture at rest is
/// the print alone too: nothing is sharpened again for the part on
/// screen, so no settle follows, and the picture is the one at rest.
#[test]
fn a_print_from_the_kept_picture_needs_no_settle_at_any_zoom() {
    let what = "a print seen close";
    let Some(mut open) = Open::new(what) else {
        return;
    };
    let mut alone = Open::new(what).expect("as the first");
    let at = |exposure: f32| {
        let mut edit = printed(exposure);
        edit.sharpen.iterations = 20;
        edit
    };
    open.full(&at(0.2));
    let kept = &open.base.as_ref().unwrap().kept;
    let scene = kept.picture(Keep::Developed).expect("kept").clone();
    let views = [([0.3, 0.3, 0.6, 0.6], 1.0), ([0.0, 0.0, 1.0, 1.0], 0.25)];
    for (i, (rect, zoom)) in views.into_iter().enumerate() {
        // Quick enough for a drag to print the whole frame.
        let ctx = open.gpu.as_ref().unwrap();
        ctx.note_film_seconds_per_megapixel(0.01);
        let edit = at(0.5 + 0.2 * i as f32);
        let mut round = Round::first_seen(Some(Seen { rect, zoom }));
        let (outcome, _) = develop_round(
            &open.input,
            &edit,
            0,
            1,
            &mut open.base,
            &mut open.ai,
            (None, None),
            &mut open.gpu,
            &(Arc::new(|_| {}) as Deliver),
            &mut round,
            &NoHold,
        );
        assert!(round.quick.is_none(), "at {zoom}: at rest already");
        let Outcome::Developed { image, .. } = outcome else {
            panic!("a picture");
        };
        let kept = &open.base.as_ref().unwrap().kept;
        assert!(Arc::ptr_eq(&scene, kept.picture(Keep::Developed).unwrap()));
        let whole = alone.at_rest(&edit);
        assert!(bits(&open.gpu, &image) == bits(&alone.gpu, &whole));
    }
}

/// What a whole print at rest costs under a film where only the Exposure
/// moved, and where Clarity did, on a made frame of `GREYCARD_PRINT_SIZE`
/// (`6000x4000`) and the made pack.
#[test]
#[ignore = "a measurement"]
fn a_print_at_rest_measured() {
    let size = std::env::var("GREYCARD_PRINT_SIZE").unwrap_or("6000x4000".into());
    let (w, h) = size.split_once('x').unwrap();
    let mut open = Open::new("a print at rest measured").expect("a GPU to measure on");
    open.input = Input::Raw(Arc::new(aberrated_frame(
        w.parse().unwrap(),
        h.parse().unwrap(),
    )));
    let from = |exposure: f32, clarity: f32| {
        let mut edit = printed(exposure);
        edit.detail.clarity = clarity;
        edit
    };
    for i in 0..3 {
        open.full(&from(0.1 * i as f32, 0.2));
    }
    for name in ["Exposure", "Clarity"] {
        let mut least = (f64::MAX, Vec::new());
        for i in 0..5 {
            let v = 0.25 + 0.05 * i as f32;
            let edit = if name == "Exposure" {
                from(v, 0.2)
            } else {
                from(0.2, v)
            };
            let _ = crate::film::tests::take_laps();
            let t = Instant::now();
            open.at_rest(&edit);
            let took = t.elapsed().as_secs_f64() * 1e3;
            if took < least.0 {
                least = (took, crate::film::tests::take_laps());
            }
        }
        let laps: Vec<String> = (least.1.iter())
            .map(|(n, s)| format!("{n} {:.1}", s * 1e3))
            .collect();
        println!(
            "{size}, {name} at rest: {:.0} ms; {}",
            least.0,
            laps.join(", ")
        );
    }
}

/// A held print takes the masks' light and the vignette's as the whole
/// print does: a mask over the whole picture is the picture's own
/// Exposure there, one over half of it leaves the other half, and the
/// develop after the drag is the one without it.
#[test]
fn a_held_print_takes_the_masks_light() {
    let Some(mut open) = Open::new("a held print under a mask's light") else {
        return;
    };
    let mut plain = Open::new("as the first").expect("as the first");
    let masked = |exposure: f32, from: [f32; 2], to: [f32; 2]| {
        let mut edit = printed(exposure);
        edit.film.grain = false;
        edit.film.halation = false;
        let mut a = range_mask();
        a.mask.components[0].shape = greycard_edit::mask::Shape::Linear {
            from,
            to,
            curvature: 0.0,
        };
        a.look = Default::default();
        a.look.light.exposure = -1.0;
        edit.adjustments = vec![a];
        assert!(may_reduce_held(&edit) && edit.film_light().is_some());
        edit
    };
    let bare = |exposure: f32| Edit {
        adjustments: Vec::new(),
        ..masked(exposure, [0.0, 8.0], [0.0, 9.0])
    };
    let off = |a: &WorkingImage, b: &WorkingImage, columns: std::ops::Range<usize>| {
        assert_eq!((a.width, a.height), (b.width, b.height));
        (0..a.height)
            .flat_map(|y| columns.clone().map(move |x| (x, y)))
            .map(|(x, y)| (a.pixel(x, y)[1] - b.pixel(x, y)[1]).abs())
            .fold(0.0f32, f32::max)
    };
    let whole = |v| masked(v, [0.0, 8.0], [0.0, 9.0]);
    let left = |v| masked(v, [0.5, 0.0], [0.52, 0.0]);
    for factor in [2u32, 3] {
        open.full(&bare(0.2));
        let (own, _) = open.held(&bare(-0.2), factor);
        let (unlit, _) = open.held(&bare(0.8), factor);
        open.full(&whole(0.2));
        let (got, _) = open.held(&whole(0.8), factor);
        let w = got.width;
        assert!(off(&own, &unlit, 0..w) > 0.02, "a stop prints darker");
        let d = off(&got, &own, 0..w);
        assert!(d < 2e-3, "by {factor}: {d}");
        open.full(&left(0.2));
        let (half, _) = open.held(&left(0.8), factor);
        assert!(off(&half, &own, 0..w * 2 / 5) < 2e-3);
        assert!(off(&half, &unlit, w * 3 / 5..w) < 2e-3);
    }
    plain.full(&left(0.2));
    assert!(same(&open.full(&left(0.7)), &plain.full(&left(0.7))));
}

/// What Auto reads under a held print is the scene from before the
/// masks' light, as under the whole one.
#[test]
fn a_held_print_keeps_the_scene_before_the_masks_light() {
    let Some(mut open) = Open::new("what Auto reads under a held print") else {
        return;
    };
    let bare = printed(0.2);
    let mut masked = bare.clone();
    let mut a = range_mask();
    a.mask.components[0].shape = greycard_edit::mask::Shape::Linear {
        from: [0.0, 8.0],
        to: [0.0, 9.0],
        curvature: 0.0,
    };
    a.look = Default::default();
    a.look.light.exposure = -1.35;
    masked.adjustments = vec![a];
    assert!(may_reduce_held(&masked) && masked.film_light().is_some());
    let mut read = |edit: &Edit| {
        open.full(edit);
        let Held::Made(outcome) = open.try_held(edit, 2, &NoHold) else {
            panic!("a held print");
        };
        let Outcome::Developed { guide, .. } = *outcome else {
            panic!("a picture");
        };
        guide.before_film.clone().expect("the scene printed")
    };
    assert!(read(&masked) == read(&bare));
}

/// A picture of a frame `full` as the viewport draws it at `zoom`, its
/// green: `im` whole or reduced by a whole factor, read by bilinear taps,
/// as many a side as a view pixel covers of the whole frame's, four at
/// most (the shader's `footprint_mean`).
fn viewed(im: &WorkingImage, full: (usize, usize), zoom: f32) -> Vec<f32> {
    let k = full.0.div_ceil(im.width) as f32;
    let taps = (1.0 / zoom).ceil().clamp(1.0, 4.0) as usize;
    let size = |v: usize| (v as f32 * zoom) as usize;
    let place = |v: usize, t: usize, view: usize, whole: usize| {
        let at = v as f32 + (t as f32 + 0.5) / taps as f32 - view as f32 / 2.0;
        (at / zoom + whole as f32 / 2.0) / k - 0.5
    };
    let read = |x: f32, y: f32| {
        let at = |x: f32, y: f32| {
            let side = |v: f32, n: usize| (v.max(0.0) as usize).min(n - 1);
            im.pixel(side(x, im.width), side(y, im.height))[1]
        };
        let (l, t) = (x.floor(), y.floor());
        let (fx, fy) = (x - l, y - t);
        (at(l, t) * (1.0 - fx) + at(l + 1.0, t) * fx) * (1.0 - fy)
            + (at(l, t + 1.0) * (1.0 - fx) + at(l + 1.0, t + 1.0) * fx) * fy
    };
    let (w, h) = (size(full.0), size(full.1));
    (0..w * h)
        .map(|i| {
            let sum: f32 = (0..taps * taps)
                .map(|t| {
                    read(
                        place(i % w, t % taps, w, full.0),
                        place(i / w, t / taps, h, full.1),
                    )
                })
                .sum();
            sum / (taps * taps) as f32
        })
        .collect()
}

/// From a held print to the whole one the grain is as strong all along:
/// the window shows the held one until the whole one lands, and never
/// the quick print between them, whose grain is weaker. That one is
/// still what a round makes where the held print is not the edit's.
#[test]
fn the_grain_is_as_strong_from_the_held_print_to_the_whole() {
    held_grain_is_as_strong(greycard_edit::FilmFormat::Mm35);
}

/// On larger film too, whose crystals are smaller against a pixel.
#[test]
fn a_larger_format_s_grain_is_as_strong_from_the_held_print_to_the_whole() {
    use greycard_edit::FilmFormat;
    for format in [FilmFormat::SixSeven, FilmFormat::FourFive] {
        held_grain_is_as_strong(format);
    }
}

fn held_grain_is_as_strong(format: greycard_edit::FilmFormat) {
    const FULL: (usize, usize) = (1200, 800);
    let seen = Seen {
        rect: [0.0, 0.0, 1.0, 1.0],
        zoom: 0.45,
    };
    let factor = held_factor(seen.zoom).unwrap();
    /// What a round made, by name, and how it shows at the view.
    type Shown = (&'static str, Vec<f32>);
    // Each round's, with the grain and without.
    let shown = |grain: bool, last: f32| -> Option<Vec<Shown>> {
        let mut open = Open::new("the grain past a held print")?;
        open.input = Input::Raw(Arc::new(aberrated_frame(FULL.0, FULL.1)));
        let at = |v: f32| {
            let mut edit = printed(v);
            edit.film.grain = grain;
            edit.film.format = format;
            edit
        };
        open.full(&at(0.2));
        // Too slow for a whole print in a drag, as this device may not be.
        (open.gpu.as_ref().unwrap()).note_film_seconds_per_megapixel(10.0);
        let mut all = vec![("held", open.held(&at(last), factor).0)];
        let up = print_up(open.held.as_ref(), &at(0.8), 0, Some(seen));
        assert_eq!(up, last == 0.8, "of the edit's own value alone");
        let mut round = Round::first_seen((!up).then_some(seen));
        loop {
            open.generation += 1;
            let (outcome, _) = develop_round(
                &open.input,
                &at(0.8),
                0,
                open.generation,
                &mut open.base,
                &mut open.ai,
                (None, None),
                &mut open.gpu,
                &(Arc::new(|_| {}) as Deliver),
                &mut round,
                &NoHold,
            );
            let Outcome::Developed { image, .. } = outcome else {
                panic!("a develop");
            };
            let image = match image {
                Developed::Texture(t) => read_viewport(open.gpu.as_ref().unwrap(), &t),
                // The quick print is the CPU's.
                Developed::Halves(h) => {
                    let rgb = |p: &[half::f16; 4]| [p[0], p[1], p[2]].map(half::f16::to_f32);
                    let data = h.pixels.as_chunks().0.iter().flat_map(rgb).collect();
                    WorkingImage::from_data(h.width as usize, h.height as usize, data).unwrap()
                }
                Developed::Reduced { .. } => panic!("not a held slider's"),
            };
            if round.quick.is_none() {
                all.push(("whole", image));
                break;
            }
            all.push(("quick", image));
            round = Round::settle();
        }
        let view =
            |(what, image): &(&'static str, WorkingImage)| (*what, viewed(image, FULL, seen.zoom));
        Some(all.iter().map(view).collect())
    };
    let strengths = |last: f32| -> Option<Vec<(&'static str, f64)>> {
        let (with, without) = (shown(true, last)?, shown(false, last)?);
        let rms = |(a, b): (&Shown, &Shown)| {
            assert_eq!(a.0, b.0);
            let off: Vec<f64> = (a.1.iter().zip(&b.1))
                .map(|(a, b)| f64::from(a - b))
                .collect();
            let n = off.len() as f64;
            let mean = off.iter().sum::<f64>() / n;
            let square = off.iter().map(|v| (v - mean).powi(2)).sum::<f64>() / n;
            (a.0, square.sqrt())
        };
        let all: Vec<_> = with.iter().zip(&without).map(rms).collect();
        let whole = all.last()?.1;
        assert!(whole > 1e-4, "a grain to measure: {whole}");
        Some(all.into_iter().map(|(what, s)| (what, s / whole)).collect())
    };
    let Some(after) = strengths(0.8) else {
        return;
    };
    let order: Vec<_> = after.iter().map(|(what, _)| *what).collect();
    assert_eq!(order, ["held", "whole"], "nothing between them");
    println!("{}: {after:?}", format.name());
    assert!((0.88..1.12).contains(&after[0].1), "{after:?}");
    // A drag whose last move was never printed.
    let older = strengths(0.7).expect("as the first");
    let order: Vec<_> = older.iter().map(|(what, _)| *what).collect();
    assert_eq!(order, ["held", "quick", "whole"]);
    assert!(older[1].1 < 0.8, "{older:?}");
}

/// The held print stands for the whole one only of its own edit, at its
/// own turn, under a film, and on a view that shows it no larger than it
/// is.
#[test]
fn a_held_print_is_up_for_its_own_edit_and_view() {
    let Some(mut open) = Open::new("a held print left up") else {
        return;
    };
    let seen = |zoom: f32| {
        Some(Seen {
            rect: [0.0, 0.0, 1.0, 1.0],
            zoom,
        })
    };
    let edit = printed(0.8);
    open.full(&printed(0.2));
    assert!(!print_up(None, &edit, 0, seen(0.4)));
    open.held(&edit, 2);
    let held = open.held.as_ref();
    assert!(print_up(held, &edit, 0, seen(0.4)));
    assert!(print_up(held, &edit, 0, seen(0.5)));
    assert!(!print_up(held, &edit, 0, seen(1.0)), "magnified");
    assert!(!print_up(held, &edit, 0, None), "no view told of");
    assert!(!print_up(held, &edit, 1, seen(0.4)), "another turn");
    assert!(!print_up(held, &printed(0.7), 0, seen(0.4)));
    let clarity = detail(0.4, 0.0);
    open.full(&start());
    open.held(&clarity, 2);
    assert!(!print_up(open.held.as_ref(), &clarity, 0, seen(0.4)));
}

/// What has no picture kept to start from, or reads the whole one, is
/// developed in full, and nothing of a drag is kept for it.
#[test]
fn what_cannot_be_reduced_is_developed_in_full() {
    let Some(mut open) = Open::new("what is not reduced") else {
        return;
    };
    let cannot = |open: &mut Open, edit: &Edit, what: &str| {
        let came = open.try_held(edit, 2, &NoHold);
        assert!(matches!(came, Held::Cannot(_)), "{what}");
        assert!(open.held.is_none(), "{what}: nothing kept");
    };
    cannot(&mut open, &detail(0.3, 0.0), "no develop yet");
    open.full(&start());
    let base = open.base.as_ref().unwrap().kept.picture(Keep::Base);
    let base = base.expect("kept").clone();

    let mut warmer = detail(0.3, 0.0);
    warmer.white_balance = greycard_edit::WhiteBalance::Custom {
        temperature: 3200.0,
        tint: 0.0,
    };
    cannot(&mut open, &warmer, "another base to make");
    let mut masked = detail(0.3, 0.0);
    masked.adjustments.push(range_mask());
    assert!(!may_reduce_held(&masked));
    cannot(&mut open, &masked, "a range mask's picture");
    let mut quiet = start();
    quiet.adjustments.push(range_mask());
    assert!(!quiet.samples_before_detail(), "it reads the developed one");
    cannot(
        &mut open,
        &quiet,
        "a range mask with the Detail section idle",
    );
    quiet.adjustments[0].enabled = false;
    cannot(&mut open, &quiet, "switched off, which can still be shown");
    let mut banded = detail(0.3, 0.0);
    banded.adjustments.push(range_mask());
    banded.adjustments[0].mask.components[0].shape = greycard_edit::mask::Shape::Radial {
        center: Default::default(),
        radius: Default::default(),
        angle: 0.0,
        feather: 0.5,
    };
    banded.adjustments[0].look.detail.structure = 0.5;
    assert!(banded.detail_wants().structure && !banded.detail_wants().sample);
    cannot(&mut open, &banded, "a mask's own Structure, its band");
    assert!(may_reduce_held(&detail(0.3, 0.0)));

    let now = open.base.as_ref().unwrap().kept.picture(Keep::Base);
    assert!(Arc::ptr_eq(&base, now.unwrap()), "no base made by any");
    open.base.as_mut().unwrap().filling = true;
    cannot(&mut open, &detail(0.3, 0.0), "fills still to make");
    open.base.as_mut().unwrap().filling = false;
    open.held(&detail(0.3, 0.0), 2);
    open.gpu = None;
    cannot(&mut open, &detail(0.3, 0.0), "no device");
}

/// An adjustment whose mask reads the picture.
fn range_mask() -> greycard_edit::Adjustment {
    use greycard_edit::mask::{Component, Shape};
    greycard_edit::Adjustment {
        mask: greycard_edit::Mask {
            components: vec![Component {
                shape: Shape::Luminance {
                    low: 0.2,
                    high: 0.8,
                    low_feather: 0.05,
                    high_feather: 0.05,
                },
                ..Default::default()
            }],
            ..Default::default()
        },
        ..Default::default()
    }
}

/// The release's develop in the slot: the reduced one gives way, and
/// says nothing.
#[test]
fn a_held_develop_gives_way_to_a_newer_one() {
    struct Asked;
    impl Hold for Asked {
        fn give_way(&self, _: &Stage) -> bool {
            true
        }
        fn give_way_inside(&self, _: &Stage) -> bool {
            true
        }
    }
    let Some(mut open) = Open::new("a held develop giving way") else {
        return;
    };
    open.full(&start());
    let came = open.try_held(&detail(0.3, 0.0), 2, &Asked);
    assert!(matches!(came, Held::GaveWay));
}

/// The held list is the viewport's to the picture the Detail section
/// starts from, so it starts from what the viewport's walk kept; past
/// it, that picture reduced, and no sharpen.
#[test]
fn the_held_list_is_the_viewport_s_to_the_detail_section() {
    let mut edit = detail(0.5, 0.5);
    edit.lens_blur.enabled = true;
    edit.lens_blur.amount = 50.0;
    let facts = Input::Raw(Arc::new(aberrated_frame(64, 48)))
        .walked()
        .facts(0);
    let whole = stages(&edit, &Purpose::Viewport, &facts, None);
    let held = stages(&edit, &Purpose::Held(2), &facts, None);
    let at = held
        .steps
        .iter()
        .position(|s| *s == Step::Op(Stage::ReduceHeld(2)));
    let at = at.expect("reduced");
    assert_eq!(held.steps[..at], whole.steps[..at]);
    assert_eq!(held.steps[at + 1], Step::Keep(Keep::Held));
    assert!(matches!(
        whole.steps[at..].iter().find(|s| matches!(s, Step::Op(_))),
        Some(Step::Op(Stage::LocalContrast(_)))
    ));
    assert!(whole.ops().any(|s| matches!(s, Stage::Sharpen(..))));
    assert!(!held.ops().any(|s| matches!(s, Stage::Sharpen(..))));
}

/// A device that computes the reduced picture wrongly is given, at fit,
/// the list a view at 1:1 is, with nothing reduced; every other device
/// is given the reduced one at fit, as `held_factor` and
/// `may_reduce_held` have it, and the viewport's anywhere else.
#[test]
fn a_device_not_trusted_with_the_reduce_walks_the_list_of_one_to_one() {
    let facts = Input::Raw(Arc::new(aberrated_frame(64, 48)))
        .walked()
        .facts(0);
    let list = |edit: &Edit, fit: Option<f32>, reduces: bool| {
        stages(edit, &held_purpose(edit, fit, reduces), &facts, None).steps
    };
    let reduced =
        |steps: &[Step]| (steps.iter()).any(|s| matches!(s, Step::Op(Stage::ReduceHeld(_))));
    let mut all = detail(0.5, 0.4);
    all.detail.texture = 0.3;
    all.detail.structure = 0.6;
    for edit in [detail(0.5, 0.0), detail(0.0, 0.5), all] {
        let whole = stages(&edit, &Purpose::Viewport, &facts, None).steps;
        assert_eq!(list(&edit, None, true), whole, "at 1:1");
        for (zoom, factor) in [(0.5, 2), (0.378, 2), (0.3, 3), (0.196, 5)] {
            let off = list(&edit, Some(zoom), false);
            assert!(!reduced(&off));
            assert_eq!(off, whole, "in full at {zoom}");
            let on = list(&edit, Some(zoom), true);
            assert!(reduced(&on));
            let held = stages(&edit, &Purpose::Held(factor), &facts, None).steps;
            assert_eq!(on, held, "reduced at {zoom}");
        }
        assert_eq!(list(&edit, Some(0.6), true), whole, "too large a view");
    }
    let mut masked = detail(0.3, 0.0);
    masked.adjustments.push(range_mask());
    assert_eq!(held_purpose(&masked, Some(0.3), true), Purpose::Viewport);
}

/// The factor never takes the picture under the size it is shown at: a
/// 24 MP frame at fit, landscape and portrait, and a 102 MP one, in a
/// window 1813 by 962 points at 2x with the panels open; a view at half
/// size, and one just over.
#[test]
fn the_factor_is_the_largest_the_view_does_not_magnify() {
    for (zoom, factor) in [
        (2286.0 / 6048.0, Some(2)),
        (1492.0 / 4032.0, Some(2)),
        (1492.0 / 6048.0, Some(4)),
        (1492.0 / 8736.0, Some(5)),
        (0.5, Some(2)),
        (0.51, None),
        (1.0, None),
        (0.0, None),
        (f32::NAN, None),
    ] {
        assert_eq!(held_factor(zoom), factor, "at {zoom}");
        if let Some(k) = factor {
            assert!(zoom * k as f32 <= 1.001, "magnified at {zoom}");
        }
    }
}

/// On the raws of `GREYCARD_SAMPLES`, at the fit of a window 1920 by
/// 1080 points at 2x, the side panels open: how long a held move takes
/// against the develop in full at the same view (its first round, the
/// capture sharpen seen at fit), each to the card having run it. Built
/// optimized for the times, and run on a machine at rest.
#[test]
#[ignore = "needs GREYCARD_SAMPLES; a measurement"]
fn a_held_picture_measured() {
    let dir = std::env::var_os("GREYCARD_SAMPLES").expect("GREYCARD_SAMPLES names a folder");
    let mut raws: Vec<PathBuf> = std::fs::read_dir(dir)
        .unwrap()
        .flatten()
        .map(|e| e.path())
        .filter(|p| greycard_core::decode::is_raw_path(p))
        .collect();
    raws.sort();
    for path in raws {
        let mut open = Open::new("a held picture measured").expect("a GPU to measure on");
        open.input = timed_open(&path).unwrap().0;
        let (w, h) = open.input.walked().facts(0).full();
        let zoom = (2444.0 / w as f32).min(2052.0 / h as f32);
        let factor = held_factor(zoom).expect("reduced at fit");
        println!("{}: {w}x{h}, k {factor}", path.display());
        open.full(&start());
        type Move = fn(&mut Edit, f32);
        let sliders: [(&str, Move); 4] = [
            ("Texture", |e, v| e.detail.texture = v),
            ("Clarity", |e, v| e.detail.clarity = v),
            ("Structure", |e, v| e.detail.structure = v),
            ("Dehaze", |e, v| e.detail.dehaze = v),
        ];
        for (name, set) in sliders {
            let at = |v: f32| {
                let mut edit = start();
                set(&mut edit, v);
                edit
            };
            let run = |open: &Open| {
                let device = open.gpu.as_ref().unwrap().device();
                let _ = device.poll(greycard_gpu::wgpu::PollType::wait_indefinitely());
            };
            let ms = |t: Instant| t.elapsed().as_secs_f64() * 1e3;
            let median = |mut v: Vec<f64>| {
                v.sort_by(f64::total_cmp);
                v[v.len() / 2]
            };
            let mut full = Vec::new();
            for i in 0..7 {
                open.generation += 1;
                let t = Instant::now();
                let mut round = Round::first_seen(Some(Seen {
                    rect: [0.0, 0.0, 1.0, 1.0],
                    zoom,
                }));
                let (outcome, _) = develop_round(
                    &open.input,
                    &at(0.2 + 0.05 * i as f32),
                    0,
                    open.generation,
                    &mut open.base,
                    &mut open.ai,
                    (None, None),
                    &mut open.gpu,
                    &(Arc::new(|_| {}) as Deliver),
                    &mut round,
                    &NoHold,
                );
                run(&open);
                assert!(matches!(outcome, Outcome::Developed { .. }));
                full.push(ms(t));
            }
            // As the engine's loop lets go of it: each drag reduces its own.
            open.held = None;
            let mut held = Vec::new();
            for i in 0..8 {
                let t = Instant::now();
                let came = open.try_held(&at(0.2 + 0.05 * i as f32), factor, &NoHold);
                run(&open);
                assert!(matches!(came, Held::Made(_)));
                held.push(ms(t));
            }
            let first = held.remove(0);
            println!(
                "  {name}: full {:.0} ms, held {:.0} ms, the drag's first {first:.0} ms",
                median(full),
                median(held)
            );
        }
    }
}

/// On the raws of `GREYCARD_SAMPLES` and the film pack in
/// `GREYCARD_FILM_DATA`: what a held move costs under a film, one that
/// moves what the print is made by (the Exposure) and one from before it
/// (Clarity), and the whole print at rest, each with where the film's own
/// time went, on a negative and on a slide. At the fit of a small
/// window, of one 1920 by 1080 points at 2x, and of one 5000 pixels
/// wide, where a factor reduces it. Built optimized for the times.
#[test]
#[ignore = "needs GREYCARD_SAMPLES and GREYCARD_FILM_DATA; a measurement"]
fn a_held_print_measured() {
    let dir = std::env::var_os("GREYCARD_SAMPLES").expect("GREYCARD_SAMPLES names a folder");
    let mut raws: Vec<PathBuf> = std::fs::read_dir(dir)
        .unwrap()
        .flatten()
        .map(|e| e.path())
        .filter(|p| greycard_core::decode::is_raw_path(p))
        .collect();
    raws.sort();
    let pack = crate::film::tests::real_pack();
    let slide = greycard_film::Pack::films(&pack)
        .find(|p| p.is_slide())
        .map(|p| p.id.clone())
        .expect("a slide in the pack");
    let ms = |t: Instant| t.elapsed().as_secs_f64() * 1e3;
    let median = |v: &[f64]| {
        let mut v = v.to_vec();
        v.sort_by(f64::total_cmp);
        v[v.len() / 2]
    };
    // The median of each part over the moves, in the order of the first.
    let parts = |laps: &[Vec<(&'static str, f64)>]| {
        let of = |i: usize| -> Vec<f64> { laps.iter().map(|l| l[i].1 * 1e3).collect() };
        (0..laps[0].len())
            .map(|i| format!("{} {:.1}", laps[0][i].0, median(&of(i))))
            .collect::<Vec<_>>()
            .join(", ")
    };
    crate::film::with_read(Some(Some(pack.clone())), || {
        for path in &raws {
            for negative in [crate::film::DEFAULT_NEGATIVE, &slide] {
                let mut open = Open::new("a held print measured").expect("a GPU to measure on");
                open.input = timed_open(path).unwrap().0;
                let (w, h) = open.input.walked().facts(0).full();
                println!("{}: {w}x{h}, {negative}", path.display());
                let from = |exposure: f32, clarity: f32| {
                    let mut edit = start();
                    edit.light.exposure = exposure;
                    edit.detail.clarity = clarity;
                    edit.film.enabled = true;
                    edit.film.negative = negative.into();
                    edit.film.paper = crate::film::default_paper(&pack, negative).unwrap();
                    edit
                };
                for i in 0..3 {
                    let t = Instant::now();
                    open.full(&from(0.2 + 0.1 * i as f32, 0.2));
                    let took = ms(t);
                    let laps = crate::film::tests::take_laps();
                    println!("  at rest: {took:.0} ms; {}", parts(&[laps]));
                }
                for (vw, vh) in [(1230.0, 1210.0), (2444.0, 2052.0), (5000.0, 3100.0)] {
                    let zoom = f32::min(vw / w as f32, vh / h as f32);
                    let Some(factor) = held_factor(zoom) else {
                        println!("  {vw}x{vh}: developed in full");
                        continue;
                    };
                    for name in ["Exposure", "Clarity"] {
                        open.full(&from(0.2, 0.2));
                        let _ = crate::film::tests::take_laps();
                        let (mut took, mut laps) = (Vec::new(), Vec::new());
                        for i in 0..8 {
                            let v = 0.25 + 0.05 * i as f32;
                            let edit = match name {
                                "Exposure" => from(v, 0.2),
                                _ => from(0.2, v),
                            };
                            let t = Instant::now();
                            let came = open.try_held(&edit, factor, &NoHold);
                            took.push(ms(t));
                            assert!(matches!(came, Held::Made(_)));
                            laps.push(crate::film::tests::take_laps());
                        }
                        println!(
                            "  {vw}x{vh}, k {factor}, {name} held: {:.0} ms, the first {:.0}; {}",
                            median(&took[1..]),
                            took[0],
                            parts(&laps[1..])
                        );
                    }
                }
            }
        }
    });
}
