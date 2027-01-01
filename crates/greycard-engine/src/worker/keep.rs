//! Keeping the open frame's pictures when its edit is saved.

use super::*;

/// How long the editor is left alone (no develop asked for or ended,
/// no control on the frame moved) before a save of the open frame has
/// its pictures made: the window's own rest before a save, so a save
/// that comes as the editor rests is made when it comes, and one that
/// comes as another slider is taken up waits for that one to rest. The
/// making reads the picture back from the card the window draws on,
/// which on a slow card holds the slider's frames for up to a second.
#[cfg(not(any(test, feature = "testing")))]
pub(super) const QUIET: std::time::Duration = std::time::Duration::from_millis(800);
// Under test, as the prefetch's: longer than a loaded runner's stalls.
#[cfg(any(test, feature = "testing"))]
pub(super) const QUIET: std::time::Duration = std::time::Duration::from_millis(120);

/// Which save in `q` is made now, the first of those due, or else how
/// long until one is (none with no save waiting). A save of the open
/// frame waits for the editor to be [`QUIET`], unless the picture it is
/// read from is about to be replaced or left (a develop or an open
/// waits, or the editor is stopping): then it is taken now, ahead of
/// them, and held for its develop as before. A save of any other frame
/// reads nothing back and is due at once, passing one of the open frame
/// that waits.
pub(super) fn next(
    q: &Queue,
    edited: &crate::edited_pictures::Edited,
) -> Result<usize, Option<std::time::Duration>> {
    if q.keeps.is_empty() {
        return Err(None);
    }
    let wait = if q.stopping || q.develop.is_some() {
        None
    } else {
        QUIET
            .checked_sub(edited.idle_for())
            .filter(|d| !d.is_zero())
    };
    let Some(wait) = wait else {
        return Ok(0);
    };
    q.keeps
        .iter()
        .position(|job| !matches!(job, Job::Keep { frame, .. } if edited.is_open(frame)))
        .ok_or(Some(wait))
}

/// A save of the open frame (`Job::Keep`): its edit's pictures made
/// from the develop the worker holds when that is of this edit, on the
/// keeping thread; a reset edit's taken out of the cache; a frame not
/// open, or `leaving` with no develop of its edit in hand, held as
/// edited and its key read again, so it shows the camera's until a
/// picture of its edit is kept. Answers the save back when its develop
/// is still to land.
pub(super) fn keep_open(
    keep: Keep,
    leaving: bool,
    hand: InHand<'_>,
    ai: &mut Ai,
    edited: &Arc<crate::edited_pictures::Edited>,
    reducer: Option<&crate::reduced::Reducer>,
    deliver: &Deliver,
) -> Option<Keep> {
    let frame = keep.frame.clone();
    let path = frame.path.clone();
    let name = frame.said();
    let said = |frame: Frame| deliver(Outcome::EditedKept { frame });
    let is_edited =
        crate::edited_pictures::is_edited(&path, &keep.edit, keep.start.as_deref(), keep.iso);
    if !is_edited {
        let hash = greycard_library::hash_file(&path).ok();
        if edited.reset(&frame, hash.as_deref()) {
            said(frame);
        }
        return None;
    }
    let left = |edited: &crate::edited_pictures::Edited| {
        edited.note(
            &frame,
            true,
            keep.iso,
            Some(edited.key_of(&path, &keep.edit)),
        );
        said(frame.clone());
    };
    // The develop in hand is the open file's under the edit saved: a
    // version of the open file saved from its own cell is the cell on
    // screen, whose edit the develop is of.
    if hand.opened != Some(path.as_path()) || !edited.cache_on() {
        left(edited);
        return None;
    }
    // What a keep that cannot be made says to the frame's tile, as the
    // reducer's own makings do.
    let failed = |why: crate::reduced::Why| {
        if let Some(r) = reducer {
            r.left(&frame, edited.key_of(&path, &keep.edit), &why);
        }
    };
    let hash = match greycard_library::hash_file(&path) {
        Ok(hash) => hash,
        Err(e) => {
            failed(crate::reduced::Why::Unread(e.to_string()));
            left(edited);
            return None;
        }
    };
    let key = edited.key_of(&path, &keep.edit);
    // Kept already from a develop of the frame (a save that changed
    // nothing of the picture, or a develop of an edit kept before): the
    // cells are asked again only when they were showing something else.
    // The reduced develop's pictures of the key do not count: this
    // develop's take their place.
    if edited.all_kept_by(&hash, key, crate::edited_pictures::EDITED_RECIPE) {
        if edited.settle_key(&frame, &hash, key, keep.iso) {
            said(frame);
        }
        return None;
    }
    // Being made already, from a save or a develop just before: that
    // making says when it is kept, and nothing waits here.
    let marked = edited.mark(&hash, key, crate::edited_pictures::EDITED_RECIPE)?;
    // The develop in hand is of the bytes the file held at its decode. A
    // rewrite in place since (another app's save past the hashed head,
    // the same hash and key) leaves it the old picture: nothing is kept
    // of it, and the reread the rewrite asked for keeps the new one. A
    // rewrite after this look comes after the mark, and its
    // `Edited::content_rewritten` lets this making go unkept.
    if !hand.file.is_some_and(|f| f.path == path && f.unchanged()) {
        tracing::info!("the edit's pictures of {name}: the file changed since its decode; let go");
        drop(marked);
        left(edited);
        return None;
    }
    // The develop in hand of this edit at this turn: the frame's turn is
    // not in the key, but the picture in hand is turned by it, and the
    // making takes it back out.
    let Some(base) = hand.base else {
        if leaving {
            left(edited);
            return None;
        }
        return Some(keep);
    };
    // Its fills are still being made: the pictures wait for the last,
    // as for a develop still to land.
    if base.filling {
        if leaving {
            left(edited);
            return None;
        }
        return Some(keep);
    }
    let lenses = hand.lenses;
    let of_keep = |edit: &Edit, turn: u8| {
        turn == keep.turn
            && crate::stages::same_develop(edit, &keep.edit, &base.facts_at(turn), lenses)
    };
    // On the CPU the window's walk keeps its developed picture; on the
    // device it is the texture on screen. Under a film, on either, it
    // is the print sent to the window ([`developed_picture`]).
    let cpu = base
        .developed_as
        .as_ref()
        .filter(|(edit, turn)| of_keep(edit, *turn))
        .and_then(|_| developed_picture(base))
        .map(|image| (image, base.left_out.clone()));
    // A texture sharpened only as far as the window showed it is not
    // the edit's picture: the save waits for the settle.
    let gpu = hand.shown.filter(|s| !s.quick && of_keep(&s.edit, s.turn));
    let (cpu, gpu) = match (cpu, gpu, hand.gpu) {
        (Some(l), _, _) => (Some(l), None),
        (None, Some(s), Some(ctx)) => (None, Some((s, ctx))),
        _ => {
            if leaving {
                left(edited);
                return None;
            }
            return Some(keep);
        }
    };
    // A picture without something its edit asks for (a learned model
    // not downloaded or failed, a look not in the directory) is not the
    // edit's, and would be kept under the edit's key for good: none is
    // kept, and the frame shows the camera's until one can be.
    let (rasters, mut left_out) = learned_masks(&keep.edit, Some(&*base), ai);
    left_out.extend(
        cpu.as_ref()
            .map(|(_, l)| l)
            .or(gpu.map(|(s, _)| &s.left_out))
            .into_iter()
            .flatten()
            .cloned(),
    );
    if !left_out.is_empty() {
        for why in keep_lines(&left_out) {
            tracing::info!("the edit's pictures of {name}: not kept, {why}");
        }
        failed(why_left(ai, &keep, left_out));
        left(edited);
        return None;
    }
    // Every mask could be made, but the film printed before one was: its
    // light is not in the print, which the window has made again as the
    // mask is answered. The pictures wait for that one.
    if base.film_waits {
        if leaving {
            left(edited);
            return None;
        }
        return Some(keep);
    }
    let camera = base.facts_at(keep.turn).camera();
    // The corners past the picture's edge are filled after the develop:
    // the pictures wait for them, as for its fills.
    let source = cpu.as_ref().map_or_else(
        || gpu.map_or((0, 0), |(s, _)| (s.texture.width(), s.texture.height())),
        |(developed, _)| developed.size(),
    );
    let edges = match edges_for(base, &keep.edit.geometry, source, camera) {
        Some(Ok(edges)) => edges,
        Some(Err(why)) => {
            tracing::info!(
                "the edit's pictures of {name}: not kept, {}",
                corners_words(&why)
            );
            failed(why_no_corners(&why, ai.runtime_off()));
            left(edited);
            return None;
        }
        None if leaving => {
            left(edited);
            return None;
        }
        None => return Some(keep),
    };
    let factor = |source: (u32, u32)| {
        crate::edited_pictures::factor_for(source, &keep.edit.geometry, camera)
    };
    let (developed, source, factor, read_back) = match (cpu, gpu) {
        (Some((developed, _)), _) => {
            let source = developed.size();
            (developed, source, factor(source), None)
        }
        (None, Some((s, ctx))) => {
            let source = (s.texture.width(), s.texture.height());
            let k = factor(source);
            let started = Instant::now();
            match crate::edited_pictures::read_back_reduced(ctx, &s.texture, k) {
                Ok(reduced) => (
                    crate::edited_pictures::Developed::Reduced(reduced),
                    source,
                    k,
                    Some(started.elapsed().as_secs_f64()),
                ),
                Err(e) => {
                    tracing::warn!("the edit's pictures of {name}: the read back failed: {e}");
                    left(edited);
                    return None;
                }
            }
        }
        (None, None) => unreachable!("one picture or the other, matched above"),
    };
    // The refined masks' picture, made here when the edit refines and
    // none is kept: a Refine edge moved is saved without a develop, and
    // its ask for the picture may not have run yet.
    let picture = super::masks::picture_for(base, &keep.edit);
    let job = crate::edited_pictures::Keeping {
        frame,
        hash,
        key,
        developed,
        factor,
        read_back,
        iso: keep.iso,
        marked,
        finish: crate::edited_pictures::Finish {
            turn: keep.turn,
            source,
            full: source,
            rasters,
            clip_level: base.meta.clip_level,
            guide: Some(super::masks::guide_with(base, picture)),
            kind: base.meta.source,
            white: base.white_shift(),
            detail: greycard_render::detail::DetailPlanes::with_sample(
                // A print has the masks' Detail in it already.
                base.planes_for(&keep.edit)
                    .filter(|_| !base.meta.source.is_film()),
                keep.edit
                    .samples_before_detail()
                    .then(|| base.patched_picture()),
                base.meta.clip_level,
            ),
            edit: keep.edit,
            camera,
            edges,
            own_curve: base.meta.own_curve.clone(),
        },
    };
    let (on, deliver) = (edited.clone(), deliver.clone());
    edited.keep_later(Box::new(move || {
        crate::edited_pictures::keep(&on, job, |frame| deliver(Outcome::EditedKept { frame }))
    }));
    None
}

/// What the corners of a picture of `source` pixels under `geometry` are
/// filled with, from what the last develop's were (`Job::Edges`): nothing
/// for a picture that leaves none empty, or whose are written black (the
/// fill off, or its edge too far off), and why for one that was refused.
/// None while they are still to be made.
fn edges_for(
    base: &FrameKept,
    geometry: &greycard_edit::Geometry,
    source: (u32, u32),
    camera: Option<greycard_edit::geometry::Crop>,
) -> Option<Result<Option<Arc<greycard_render::edges::Edges>>, crate::ai::NoFill>> {
    let (w, h) = (source.0 as usize, source.1 as usize);
    let Ok(Some(reach)) = greycard_render::edges::Reach::of(geometry, w, h, camera) else {
        return Some(Ok(None));
    };
    match &base.edges {
        Some((at, Ok(made))) if *at == reach => Some(Ok(Some(made.clone()))),
        Some((at, Err(why))) if *at == reach => Some(Err(why.clone())),
        _ => None,
    }
}

/// The picture of the last develop in memory that a save's pictures
/// are made of: the film's print where the develop ended at one
/// ([`FrameKept::printed`]), and none where it printed and that is not
/// held (a drag's quick print); else the developed picture a walk on
/// the CPU keeps. Under a film that keep is the scene before the
/// print, there so a move of the film walks again from it, and never
/// the edit's picture.
pub(super) fn developed_picture(base: &FrameKept) -> Option<crate::edited_pictures::Developed> {
    if base.meta.source.is_film() {
        return base
            .printed
            .clone()
            .map(crate::edited_pictures::Developed::Halves);
    }
    base.kept
        .picture(crate::stages::Keep::Developed)
        .cloned()
        .map(crate::edited_pictures::Developed::Full)
}

/// What a refusal of the corners is said as.
fn corners_words(why: &crate::ai::NoFill) -> String {
    format!("the corners: {}", crate::ai::no_edges_words(why))
}

/// What the tile of a frame whose corners were refused says, as
/// [`why_left`] has it: LaMa not downloaded, or no ONNX Runtime to run
/// it (`runtime_off`), leaves it unmarked.
pub(super) fn why_no_corners(why: &crate::ai::NoFill, runtime_off: bool) -> crate::reduced::Why {
    use crate::reduced::Why;
    let words = vec![corners_words(why)];
    if runtime_off || matches!(why, crate::ai::NoFill::Missing(_)) {
        Why::NoModel(words)
    } else {
        Why::Without(words)
    }
}

/// What the tile of a frame whose keep left `left_out` out says: a
/// model not downloaded or a person not picked yet leaves the camera's
/// picture unmarked, as the reducer's makings do; anything else (a look
/// not in the directory, a model that failed) is the warning.
fn why_left(ai: &mut Ai, keep: &Keep, left_out: Vec<String>) -> crate::reduced::Why {
    use crate::reduced::Why;
    let by_design = left_out.iter().all(|w| w.contains(crate::ai::PART_ASKS))
        || matches!(
            crate::reduced::masks_ready(ai, &keep.frame.path, &keep.edit, keep.turn),
            Err(Why::NoModel(_))
        ) && super::masks::look_left_out(&keep.edit).is_none();
    if by_design {
        Why::NoModel(left_out)
    } else {
        Why::Without(left_out)
    }
}

/// What a keep's log says of `left_out`: each item once, and the People
/// masks with no person picked once between them, however many shapes
/// ask.
fn keep_lines(left_out: &[String]) -> Vec<&str> {
    let mut lines = Vec::new();
    let mut asked = false;
    for why in left_out {
        if why.contains(crate::ai::PART_ASKS) {
            if !asked {
                lines.push(crate::ai::PART_ASKS);
            }
            asked = true;
        } else if !lines.contains(&why.as_str()) {
            lines.push(why.as_str());
        }
    }
    lines
}

#[cfg(test)]
mod keep_line_tests {
    use super::keep_lines;
    use crate::ai::PART_ASKS;

    /// A People mask with no person picked is said once a keep, however
    /// many of its shapes ask; anything else left out is said as it is.
    #[test]
    fn a_people_mask_asking_is_said_once() {
        let left_out = vec![
            format!("Lips 1's Lips shape: {PART_ASKS}; its mask written empty"),
            "the look Film".to_string(),
            format!("Eyes 1's Iris shape: {PART_ASKS}; its mask written empty"),
            format!("Skin 1's Skin shape: {PART_ASKS}; its mask written empty"),
        ];
        assert_eq!(keep_lines(&left_out), vec![PART_ASKS, "the look Film"]);
        assert!(keep_lines(&[]).is_empty());
    }
}
