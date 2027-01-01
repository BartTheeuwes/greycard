//! The picture on screen while Texture, Clarity, Structure, or Dehaze is
//! held at fit, or, under a film, what the print is made by (the
//! Exposure, the Effects, the film's own sliders): a develop for the
//! screen alone, of the open frame reduced to about the size the window
//! shows it.
//!
//! The list is the viewport's up to the picture the Detail section
//! starts from, that picture reduced, and the rest as the reduced
//! develop has it ([`crate::stages::Purpose::Held`]): the radii follow
//! the picture's size, and the capture sharpen, which is measured on
//! the sensor's own pixels, is left out. A film prints the reduced
//! picture as the whole print is seen at that size
//! ([`crate::film::FilmStage::reduced_by`]). A drag's first develop
//! reduces the picture and keeps it, in a copy of what the frame keeps
//! ([`FrameKept::beside`]); the rest start from it. Under a film the
//! picture it prints is kept too, in memory and on the device, with what
//! prints it, and the print stays on the device: a move runs the film
//! again and only what changed before it.
//!
//! Nothing here is the edit's picture. The open frame's own points are
//! left as they were but for the picture before the sharpen on the
//! device, which a Detail slider that moved has no more use for (a print
//! leaves none there), so the develop the window sends at the release
//! walks as it would have without the drag. And nothing here makes a
//! base: a frame that keeps no picture to start from is developed in
//! full.
//!
//! Under a film the print of a drag's last move stays up until the whole
//! one lands ([`print_up`]). The quick print a window's first round makes
//! elsewhere ([`crate::film::quick`]) would show no more of the picture,
//! and its grain is weaker than either's, so it would go soft and come
//! back.

use std::cell::Cell;

use super::develop::{Round, Walk, develop_with};
use super::*;
use crate::stages::{Stage, Step, Steps};
use crate::walk::{Hold, Place};

/// What came of a held slider's develop.
pub(super) enum Held {
    /// Its picture, to be delivered.
    Made(Box<Outcome>),
    /// It gave way to a newer request.
    GaveWay,
    /// It cannot be made reduced, and why: the develop in full is.
    Cannot(String),
}

/// A held slider's hold: gives way to a newer request, and before any
/// stage ahead of the reduced picture, which the frame was to have kept.
struct FromKept<'a> {
    newer: &'a dyn Hold,
    /// The stage it would have had to make.
    unmade: Cell<Option<&'static str>>,
}

impl Hold for FromKept<'_> {
    fn give_way_at(&self, steps: &Steps, _plan: &[Place], at: usize) -> bool {
        let Step::Op(stage) = &steps.steps[at] else {
            return false;
        };
        if steps.steps[at + 1..]
            .iter()
            .any(|s| matches!(s, Step::Op(Stage::ReduceHeld(_))))
        {
            self.unmade.set(Some(stage.name()));
            return true;
        }
        self.newer.give_way(stage)
    }

    fn give_way_inside(&self, stage: &Stage) -> bool {
        self.newer.give_way_inside(stage)
    }

    /// As a held slider's develop in full ([`super::supersede`]).
    fn budget(&self) -> greycard_gpu::Budget {
        greycard_gpu::Budget::HELD
    }
}

/// Develop `edit` for the screen at `turn` under `generation`, reduced
/// by `factor`, from what `base`, the open frame, keeps. `held` is what
/// the drag's develops keep between them: made here by the first, and
/// for the caller to let go once a develop is asked for that is not one.
#[allow(clippy::too_many_arguments)]
pub(super) fn develop_held(
    input: &Input,
    edit: &Edit,
    (turn, generation, factor): (u8, u64, u32),
    base: Option<&mut FrameKept>,
    held: &mut Option<FrameKept>,
    ai: &mut Ai,
    stores: (
        Option<&greycard_ai::DenoiseCache>,
        Option<&greycard_lens::Database>,
    ),
    gpu: &mut Option<greycard_gpu::Context>,
    deliver: &Deliver,
    newer: &dyn Hold,
) -> Held {
    let cannot = |held: &mut Option<FrameKept>, why: String| {
        *held = None;
        Held::Cannot(why)
    };
    if gpu.is_none() {
        return cannot(held, "there is no device".into());
    }
    if !crate::stages::may_reduce_held(edit) {
        return cannot(held, "a mask reads the whole picture".into());
    }
    let facts = input.walked().facts(turn);
    let Some(base) = base.filter(|b| b.facts_at(turn) == facts && b.turn == turn && !b.filling)
    else {
        return cannot(held, "the frame's own develop is not all in hand".into());
    };
    let first = held.as_ref().is_none_or(|h| h.stamp != base.stamp);
    if first {
        *held = Some(base.beside());
        base.kept.forget_pre_sharpen();
    }
    let frame = held.as_mut().expect("put above");
    let from = FromKept {
        newer,
        unmade: Cell::new(None),
    };
    let mut round = Round::aside();
    let (mut outcome, _) = develop_with(
        input,
        edit,
        turn,
        generation,
        frame,
        ai,
        stores,
        gpu,
        deliver,
        &mut round,
        (Walk::Held(factor, &from), &crate::walk::NoHold),
    );
    if round.gave_way {
        return match from.unmade.get() {
            Some(stage) => cannot(held, format!("the frame keeps nothing past the {stage}")),
            None => Held::GaveWay,
        };
    }
    let full = frame.meta.full;
    let bytes = frame
        .kept
        .picture(crate::stages::Keep::Held)
        .map_or(0, |p| std::mem::size_of_val(&p.data[..]));
    let Outcome::Developed { image, settles, .. } = &mut outcome else {
        let why = match outcome {
            Outcome::Failed { message, .. } => message,
            _ => "no picture came of it".into(),
        };
        return cannot(held, why);
    };
    // With every Detail slider at zero nothing ran on the device, and a
    // run it declined came back too: the picture goes up from here, so
    // the window has a texture whatever was run.
    let texture = match image {
        Developed::Texture(texture) => texture.clone(),
        Developed::Halves(halves) => match gpu.as_ref().and_then(|ctx| put_up(ctx, halves)) {
            Some(texture) => texture,
            None => return cannot(held, "the device has no room for it".into()),
        },
        Developed::Reduced { .. } => unreachable!("made here"),
    };
    if first {
        tracing::debug!(
            "a held slider's picture: {}x{}, the {}x{} develop's reduced by {factor}, {:.0} MB \
             kept while it is held",
            texture.width(),
            texture.height(),
            full.0,
            full.1,
            bytes as f64 / 1e6
        );
    }
    *image = Developed::Reduced { texture, full };
    *settles = true;
    Held::Made(Box::new(outcome))
}

/// Whether the print a held slider's develops left up, `held` what they
/// keep, is the one `edit` asks for at `turn` on the view `seen`: of that
/// very edit, and shown there no larger than it is. The develop in full
/// then has nothing to show before the whole print.
pub(super) fn print_up(
    held: Option<&FrameKept>,
    edit: &Edit,
    turn: u8,
    seen: Option<super::Seen>,
) -> bool {
    let (Some(held), Some(seen)) = (held, seen) else {
        return false;
    };
    let long = |w: usize, h: usize| w.max(h) as f32;
    let (w, h) = held.meta.full;
    let shown = long(w as usize, h as usize) * seen.zoom;
    edit.film.acts()
        && (held.developed_as.as_ref()).is_some_and(|(e, t)| (e, *t) == (edit, turn))
        && (held.kept.picture(crate::stages::Keep::Held))
            .is_some_and(|p| long(p.width, p.height) + 1.0 >= shown)
}

/// `halves` in a viewport's texture of `ctx`; none where the card has no
/// room for one.
fn put_up(ctx: &greycard_gpu::Context, halves: &Halves) -> Option<greycard_gpu::wgpu::Texture> {
    use greycard_gpu::wgpu;
    let (w, h) = (halves.width, halves.height);
    let texture = ctx
        .viewport_texture(w, h)
        .inspect_err(|e| tracing::debug!("a held slider's picture: {e}"))
        .ok()?;
    ctx.queue().write_texture(
        texture.as_image_copy(),
        bytemuck::cast_slice(&halves.pixels),
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(w * 8),
            rows_per_image: Some(h),
        },
        wgpu::Extent3d {
            width: w,
            height: h,
            depth_or_array_layers: 1,
        },
    );
    Some(texture)
}
