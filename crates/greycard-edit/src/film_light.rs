//! The light a film takes with the scene's own exposure: what the masks
//! and a vignette in the scene change of the light itself, and the
//! masks' Detail, which is worked out on the scene.
//!
//! What stands for light goes on before the tonemapper. The display
//! curves are the finish's, which puts it on first; a film prints before
//! the finish, so its light is put on the picture before it, as a filter
//! over part of the lens or a darker lens corner is, and the finish over
//! the print leaves it out.

use crate::{Adjustment, Detail, Edit, Geometry, Light, LocalWhite, Look, MAX_MASKS, Vignette};

/// The masks' and the vignette's light under a film. Compared by `==` to
/// tell whether a film has to be printed again ([`Edit::film_light`]),
/// so it holds nothing the film does not read.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct FilmLight {
    /// The masks that change the scene, in order: their shapes, their
    /// Opacity, their Exposure, white balance, and Detail but for its
    /// Output sharpen, and nothing else of their looks.
    pub masks: Vec<Adjustment>,
    /// The Exposure the masks among them that read the picture read it
    /// at ([`Light::effective`]); zero where none does.
    pub exposure: f32,
    /// The vignette, in the scene, with the geometry its frame is cut
    /// by; none where it does nothing or is on the picture as shown.
    pub vignette: Option<(Vignette, Geometry)>,
}

/// Whether `a`'s mask reads the picture, its shapes or its Refine edge.
fn reads(a: &Adjustment) -> bool {
    a.mask.reads_picture() || a.mask.refine > 0.0
}

/// Whether `a` does anything.
fn acts(a: &Adjustment) -> bool {
    a.enabled && a.strength() > 0.0 && !a.mask.is_empty()
}

/// What of a mask's Detail `d` is put on the scene: all but the Output
/// sharpen, which is of the finished picture. `sharpened` is whether the
/// picture has a capture sharpen, without which a mask's Sharpen under
/// zero has nothing to take off.
fn detail_of(d: &Detail, sharpened: bool) -> Detail {
    if !d.enabled {
        return Detail::default();
    }
    Detail {
        texture: number(d.texture),
        clarity: number(d.clarity),
        structure: number(d.structure),
        dehaze: number(d.dehaze),
        sharpen: if sharpened {
            number(d.sharpen)
        } else {
            number(d.sharpen).max(0.0)
        },
        ..Detail::default()
    }
}

/// `v`, or none of it where it is not a number, or the light would
/// never compare equal to itself.
fn number(v: f32) -> f32 {
    if v.is_finite() { v } else { 0.0 }
}

/// What of `a` goes on before the film: the mask with its Exposure,
/// white balance, and Detail alone, or none where it has none of them
/// or does nothing.
fn light_of(a: &Adjustment, sharpened: bool) -> Option<Adjustment> {
    let exposure = number(a.look.light.effective().exposure);
    let detail = detail_of(&a.look.detail, sharpened);
    let white = match a.look.white_balance {
        on @ (LocalWhite::Absolute { .. } | LocalWhite::Relative { .. }) => on,
        _ => LocalWhite::Off,
    };
    let lit = exposure != 0.0 || white != LocalWhite::Off || detail != Detail::default();
    (acts(a) && lit).then(|| Adjustment {
        id: a.id,
        mask: a.mask.clone(),
        opacity: a.strength(),
        look: Look {
            light: Light {
                exposure,
                ..Light::default()
            },
            white_balance: white,
            detail,
            ..Look::default()
        },
        ..Adjustment::default()
    })
}

impl Edit {
    /// The masks' and the vignette's light a film takes before it
    /// prints ([`FilmLight`]); none while the film does not act, or
    /// where nothing of the kind is on.
    pub fn film_light(&self) -> Option<FilmLight> {
        if !self.film.acts() {
            return None;
        }
        let masks: Vec<Adjustment> = self
            .adjustments
            .iter()
            .take(MAX_MASKS)
            .filter_map(|a| light_of(a, self.sharpen.enabled))
            .collect();
        let vignette = (!self.vignette.is_off() && !self.vignette.on_display())
            .then(|| (self.vignette, self.geometry.clone()));
        let exposure = if masks.iter().any(reads) {
            self.light.effective().exposure
        } else {
            0.0
        };
        (!masks.is_empty() || vignette.is_some()).then_some(FilmLight {
            masks,
            exposure,
            vignette,
        })
    }

    /// Whether this edit's print is one [`crate::key::FILM_LIGHT`]
    /// versions: its film takes a mask's or the vignette's light, or a
    /// mask over it reads the picture.
    pub(crate) fn film_reads_masks(&self) -> bool {
        self.film.acts()
            && (self.film_light().is_some()
                || self
                    .adjustments
                    .iter()
                    .take(MAX_MASKS)
                    .any(|a| acts(a) && reads(a)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{mask, vignette};

    fn masked() -> Edit {
        let mut edit = Edit::default();
        edit.adjustments.push(Adjustment {
            id: 1,
            mask: mask::Mask {
                components: vec![mask::Component::default()],
                ..Default::default()
            },
            ..Default::default()
        });
        edit
    }

    /// A film takes the masks' Exposure, white balance, and Detail and a
    /// vignette in the scene, and nothing else of them: a move of
    /// anything else leaves its light as it was.
    #[test]
    fn a_film_takes_the_masks_light_and_nothing_else_of_them() {
        let mut edit = masked();
        edit.adjustments[0].look.light.exposure = -1.35;
        edit.vignette.enabled = true;
        edit.vignette.amount = -1.0;
        assert_eq!(edit.film_light(), None, "no film");
        edit.film.enabled = true;
        edit.film.negative = "n".into();
        edit.film.paper = "p".into();
        let light = edit.film_light().expect("a mask's exposure is light");
        assert_eq!(light.masks.len(), 1);
        assert!(light.vignette.is_some());

        // Neither the tone sliders, the name, nor the picture's own
        // Exposure, which the film has already.
        let mut same = edit.clone();
        same.adjustments[0].look.light.tone.shadows = 1.0;
        same.adjustments[0].look.detail.output_sharpen = 1.0;
        same.adjustments[0].name = "Sky".into();
        same.light.exposure = 1.0;
        assert_eq!(same.film_light(), Some(light.clone()));
        // A range mask reads the picture at it.
        same.adjustments[0].mask.components[0].shape = mask::Shape::LUMINANCE;
        assert_eq!(same.film_light().unwrap().exposure, 1.0);

        for change in [
            |e: &mut Edit| e.adjustments[0].look.light.exposure = -1.0,
            |e: &mut Edit| e.adjustments[0].opacity = 0.5,
            |e: &mut Edit| e.adjustments[0].mask.invert = true,
            |e: &mut Edit| {
                e.adjustments[0].look.white_balance = LocalWhite::Relative {
                    mired: 20.0,
                    tint: 0.0,
                }
            },
            |e: &mut Edit| e.adjustments[0].look.detail.dehaze = 0.5,
            |e: &mut Edit| e.adjustments[0].look.detail.sharpen = -0.5,
            |e: &mut Edit| e.vignette.amount = -0.5,
            |e: &mut Edit| e.geometry.angle = 2.0,
        ] {
            let mut moved = edit.clone();
            change(&mut moved);
            assert_ne!(moved.film_light(), Some(light.clone()));
        }

        // Off, at nothing, or on the picture as shown, there is none.
        edit.vignette.place = vignette::Place::Display;
        assert_eq!(edit.film_light().unwrap().vignette, None);
        for off in [
            |e: &mut Edit| e.adjustments[0].enabled = false,
            |e: &mut Edit| e.adjustments[0].opacity = 0.0,
            |e: &mut Edit| e.adjustments[0].look.light.enabled = false,
            |e: &mut Edit| e.adjustments[0].look.light.exposure = f32::NAN,
        ] {
            let mut none = edit.clone();
            off(&mut none);
            assert_eq!(none.film_light(), None);
        }
    }

    /// A mask's Detail alone is a film's to take: not with its section
    /// off, nor its Output sharpen, nor a Sharpen under zero where the
    /// picture has none to take off.
    #[test]
    fn a_masks_detail_is_the_films() {
        let mut edit = masked();
        edit.film.enabled = true;
        edit.film.negative = "n".into();
        edit.film.paper = "p".into();
        let with = |change: &dyn Fn(&mut Edit)| {
            let mut e = edit.clone();
            change(&mut e);
            e.film_light()
        };
        assert_eq!(with(&|_| {}), None);
        for on in [
            |d: &mut Detail| d.texture = 0.5,
            |d: &mut Detail| d.clarity = 0.5,
            |d: &mut Detail| d.structure = 0.5,
            |d: &mut Detail| d.dehaze = 0.5,
            |d: &mut Detail| d.sharpen = 0.5,
        ] {
            assert!(with(&|e| on(&mut e.adjustments[0].look.detail)).is_some());
            let off = with(&|e| {
                on(&mut e.adjustments[0].look.detail);
                e.adjustments[0].look.detail.enabled = false;
            });
            assert_eq!(off, None);
        }
        assert_eq!(
            with(&|e| e.adjustments[0].look.detail.output_sharpen = 1.0),
            None
        );
        assert_eq!(
            with(&|e| e.adjustments[0].look.detail.dehaze = f32::NAN),
            None
        );
        let softened = |sharpened: bool| {
            with(&|e| {
                e.sharpen.enabled = sharpened;
                e.adjustments[0].look.detail.sharpen = -0.5;
            })
        };
        assert!(softened(true).is_some());
        assert_eq!(softened(false), None);
    }

    /// The light's version is in the key of an edit whose film takes
    /// some, or whose masks over the print read the picture, and moves
    /// no other film's.
    #[test]
    fn only_a_film_with_such_light_is_keyed_by_it() {
        let mut edit = masked();
        edit.film.enabled = true;
        edit.film.negative = "n".into();
        edit.film.paper = "p".into();
        edit.adjustments[0].look.light.tone.shadows = 1.0;
        assert!(!edit.film_reads_masks());
        let mut ranged = edit.clone();
        ranged.adjustments[0].mask.components[0].shape = mask::Shape::LUMINANCE;
        assert!(ranged.film_reads_masks());
        let mut lit = edit.clone();
        lit.adjustments[0].look.light.exposure = 1.0;
        assert!(lit.film_reads_masks());
        lit.film.enabled = false;
        assert!(!lit.film_reads_masks());
    }
}
