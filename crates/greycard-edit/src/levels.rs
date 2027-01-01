//! The feature levels a file's write floor is raised to (§724): what a
//! later build writes into a state at schema [`VERSION`] that an earlier
//! build would drop on a write, or would read and show as another
//! picture.
//!
//! The rules:
//!
//! - Levels are handed out here, one for each such field, in order from
//!   [`VERSION`] + 1, and never reused, never renumbered: a build that
//!   knows level `n` knows every level up to it, and a file at `n`
//!   holds nothing past it.
//! - A file's write floor is the highest level any state it writes
//!   holds, or [`VERSION`] when none does ([`write_floor`]). Only what
//!   is written counts: a line nobody developed writes no state, and
//!   its start, which the reader makes, raises nothing.
//! - An older build opens a file whose write floor passes its own
//!   [`KNOWN`] read-only: it shows the picture as it would without the
//!   field, and never writes over the field.
//! - A [`VERSION`] bump is for a migration or a changed default, not for
//!   a field these levels can carry; it must skip past [`KNOWN`], so a
//!   file at one of these levels is never taken for a state's schema.

use crate::{Edit, Sidecar, VERSION};

/// The file level a position in the meta holds ([`FILE_LEVELS`]): a
/// named number, since other open work claims levels too and the
/// number is settled at landing.
pub const POSITION_LEVEL: u32 = 23;

/// A level: its number, the field it is for, and whether an edit holds
/// that field away from what an earlier build reads it as.
pub struct Level {
    pub level: u32,
    pub name: &'static str,
    pub holds: fn(&Edit) -> bool,
}

/// The Negative section's level. An edit with the section on and
/// converting holds it, even at the section's defaults: a build that
/// does not know the section would read the frame as a positive and
/// drop the section on a write. A slide holds nothing: Slide adds no
/// stage, so an older build shows the identical picture.
pub const NEGATIVE_LEVEL: u32 = 24;

/// The level of a linear gradient's curvature.
pub const CURVATURE_LEVEL: u32 = 31;

/// The level of the perspective's strength: a named number, settled at
/// landing.
pub const PERSPECTIVE_STRENGTH_LEVEL: u32 = 34;

/// The levels of the film's halation and grain amounts: named numbers,
/// settled at landing.
pub const FILM_HALATION_LEVEL: u32 = 35;
pub const FILM_GRAIN_LEVEL: u32 = 36;

/// The file level a line's noted start holds ([`FILE_LEVELS`]): a named
/// number, settled at landing.
pub const START_LEVEL: u32 = 37;

/// The level of the fill of what a crop past the picture's edge leaves
/// empty: a named number, settled at landing.
pub const FILL_EDGE_LEVEL: u32 = 38;

/// The level of a Fill frame shape: a named number, settled at landing.
pub const FILL_FRAME_LEVEL: u32 = 39;

/// The level of a saved Quick Brush association and its settings: a
/// named number, settled at landing.
pub const QUICK_BRUSH_LEVEL: u32 = 40;

/// The level of a harmony that links the grading's wheels: a named
/// number, settled at landing.
pub const HARMONY_LEVEL: u32 = 41;

/// The level of a film format other than 35 mm: a named number, settled
/// at landing.
pub const FILM_FORMAT_LEVEL: u32 = 45;

/// The level of an anamorphic desqueeze: a named number, settled at
/// landing.
pub const DESQUEEZE_LEVEL: u32 = 47;

/// The level of a film's grain with its color split from its brightness:
/// a named number, settled at landing.
pub const GRAIN_COLOR_LEVEL: u32 = 49;

/// The file level of a frame's creator and rights ([`FILE_LEVELS`]): a
/// named number, settled at landing.
pub const CREDIT_LEVEL: u32 = 42;

/// The level of fine edges on a Subject, a Background, or an Object: a
/// named number, settled at landing.
pub const FINE_EDGES_LEVEL: u32 = 43;

/// The file level of the creator's phone and address and of the data
/// mining, in the same credit ([`FILE_LEVELS`]): a named number, settled
/// at landing.
pub const CONTACT_LEVEL: u32 = 46;

/// Every level, in order.
pub const LEVELS: &[Level] = &[
    // 2026-11-27: a grain's Roughness away from its default. A build at
    // 10 reads the grain as the default's and would drop the field.
    Level {
        level: 11,
        name: "grain.roughness",
        holds: |e| e.grain.roughness != crate::grain::ROUGHNESS,
    },
    // 2026-11-29: a Depth shape in a mask, switched off or not. A build
    // at 11 reads it as its `Unknown` and would drop it from the mask.
    Level {
        level: 12,
        name: "Shape::Depth",
        holds: |e| {
            e.adjustments
                .iter()
                .flat_map(|a| &a.mask.components)
                .any(|c| c.shape.is_depth())
        },
    },
    // 2026-11-30: the lift a frame's capture gives its edit (a Fujifilm
    // DR200 or DR400 frame's stops). A build at 12 reads the edit
    // without it, draws the frame that much dark, and would drop it.
    Level {
        level: 13,
        name: "lift",
        holds: |e| e.lift.is_some(),
    },
    // 2026-12-02: a look named in a folder of the look directory
    // (`portraits/warm`, §790). A build at 13 refuses a name with a `/`
    // and renders the frame without its look, saying so only in the
    // log. A look at the top of the directory holds nothing, so every
    // file written before keeps its floor.
    Level {
        level: 14,
        name: "look_lut.lut in a folder",
        holds: |e| crate::look::folder_part(e.look_lut.lut.name()).is_some(),
    },
    // 2026-12-02: a stretch of one axis beside the perspective's tilts.
    // A build at 14 draws the frame unstretched, its crop over another
    // part of the picture, and would drop the field.
    Level {
        level: 15,
        name: "geometry.stretch",
        holds: |e| e.geometry.stretch != 0.0,
    },
    // 2026-12-02: a shear beside it, read and dropped the same way.
    Level {
        level: 16,
        name: "geometry.shear",
        holds: |e| e.geometry.shear != 0.0,
    },
    // 2026-12-03: the file's own render, on or off (`Edit::own_render`,
    // a phone's DNG). A build at 16 draws the frame without it and
    // would drop it.
    Level {
        level: 17,
        name: "own_render",
        holds: |e| e.own_render.is_some(),
    },
    // 2026-12-03: a crop let past the picture's edge. A build at 17
    // reads the crop as held on the picture, shows the largest that
    // fits where it does not, and would drop the switch.
    Level {
        level: 18,
        name: "geometry.past_edge",
        holds: |e| e.geometry.past_edge,
    },
    // 2026-12-11: the effects (Bloom, Halation, Diffusion) with an
    // Amount over zero, on or off. A build at 18 draws the frame without
    // them and would drop them. With every Amount at zero they hold no
    // level, though they are written: what a build at 18 drops of them
    // shows nowhere.
    Level {
        level: 19,
        name: "effects",
        holds: |e| e.effects.has_amount(),
    },
    // 2026-12-12: the lens blur away from its default with an Amount
    // over zero, on or off. A build at 19 draws the frame without it
    // and would drop it. At no Amount it holds no level, though it is
    // written: what a build at 19 drops of it shows nowhere.
    Level {
        level: 20,
        name: "lens_blur",
        holds: |e| !e.lens_blur.is_default() && e.lens_blur.has_amount(),
    },
    // 2026-12-13: the film simulation away from its default, on or off.
    // A build at 20 draws the frame without it and would drop it, the
    // recorded stocks and exposure base with it, which a later switch-on
    // would then match again under that build's defaults.
    Level {
        level: 21,
        name: "film",
        holds: |e| !e.film.is_default(),
    },
    // 2026-12-13: the hot pixel repair off or aggressive. A build at 21
    // runs the normal repair, which is another picture on a frame with
    // defects, and would drop the choice.
    Level {
        level: 22,
        name: "hot_pixels",
        holds: |e| !e.hot_pixels.is_normal(),
    },
    // The Negative section, on and converting: a build without it
    // reads the frame as a positive and would drop the section on
    // a write, so the level is held whenever the section is on,
    // even at its defaults. A section off, even with a base kept
    // for when it goes back on, holds nothing: the picture is the
    // positive either way. A slide holds nothing either: Slide
    // adds no stage, so the list is the off list step for step and
    // an older build shows the identical picture — the level test
    // is "would an older build show a different picture", and for
    // a slide the answer is no.
    Level {
        level: NEGATIVE_LEVEL,
        name: "negative",
        holds: |e| {
            e.negative.enabled
                && !matches!(e.negative.film_type.known(), crate::NegativeKind::Slide)
        },
    },
    // 2026-12-15: the Mimizan demosaic chosen. An earlier build reads the
    // name as its default (`newer_loose`), develops the frame with
    // Markesteijn on X-Trans or AMaZE+VNG4 on Bayer, and would write
    // the default over it. 23 is the meta's position (`POSITION_LEVEL`).
    Level {
        level: 25,
        name: "Demosaic::Mimizan",
        holds: |e| e.demosaic == crate::Demosaic::Mimizan,
    },
    // 2026-12-16: a vignette's center off the frame's middle. An earlier
    // build draws the vignette about the middle and would drop it.
    Level {
        level: 26,
        name: "vignette.center",
        holds: |e| e.vignette.center != crate::vignette::MIDDLE,
    },
    // 2026-12-16: a lift under zero, which a DNG's own
    // `BaselineExposure` under its body's number gives a new edit of it
    // (`baseline::file_lift`). A build at 26 reads the lift as none,
    // draws the frame that much bright, and would drop it.
    Level {
        level: 27,
        name: "lift under zero",
        holds: |e| e.lift.is_some_and(|l| l < 0.0),
    },
    // 2026-12-16: a look named with its section switched off. A build at
    // 27 draws the frame through the look and would drop the switch.
    // With no look named it holds no level: there is nothing to draw.
    Level {
        level: 28,
        name: "look_lut.enabled",
        holds: |e| !e.look_lut.enabled && !e.look_lut.lut.is_none(),
    },
    // 2026-12-16: a mode picked for the lateral aberration. An
    // earlier build runs what the mode holds back, the aberration
    // measured on the mosaic, and would drop the choice.
    Level {
        level: 29,
        name: "Lens::ca_mode",
        holds: |e| e.lens.ca_mode.is_some(),
    },
    // 2026-12-17: the file's own `ProfileToneCurve` on a DNG with no
    // gain table map (`Edit::own_tone_curve`). A build at 29 draws the
    // frame without it and would drop it.
    Level {
        level: 30,
        name: "own_tone_curve",
        holds: |e| e.own_tone_curve,
    },
    // 2026-12-18: a linear gradient bent, in a mask switched off or not.
    // A build before it draws the gradient straight and would drop the
    // curvature. A straight one holds nothing.
    Level {
        level: CURVATURE_LEVEL,
        name: "Shape::Linear.curvature",
        holds: |e| {
            e.adjustments
                .iter()
                .flat_map(|a| &a.mask.components)
                .any(|c| c.shape.is_curved())
        },
    },
    // 2026-12-18: a filter in front of the film's lens, the film on or
    // off. A build at 28 reads the edit without it, prints the frame
    // unfiltered, and would drop it.
    Level {
        level: 32,
        name: "film.filter",
        holds: |e| e.film.filter != crate::LensFilter::None,
    },
    // 2026-12-18: a demosaic blended with bilinear (Markesteijn's or
    // Mimizan's) stored, chosen or carried by a sync. An earlier build
    // reads the name as its default (`newer_loose`), develops an
    // X-Trans frame with Markesteijn alone, and would write the default
    // over it. Its default resolving to the blend stores nothing, and
    // holds nothing.
    Level {
        level: 33,
        name: "Demosaic, blended with bilinear",
        holds: |e| {
            matches!(
                e.demosaic,
                crate::Demosaic::Markesteijn3Bilinear | crate::Demosaic::MimizanBilinear
            )
        },
    },
    // 2026-12-20: the perspective's strength below full. A build at 33
    // takes the whole keystone out, its crop over another part of the
    // picture, and would drop the field.
    Level {
        level: PERSPECTIVE_STRENGTH_LEVEL,
        name: "geometry.strength",
        holds: |e| e.geometry.strength != crate::geometry::FULL_STRENGTH,
    },
    // 2026-12-23: the film's halation at an amount other than none or
    // its own, the film on or off. A build at 34 prints it at its own
    // and would drop the number. None and its own are the switch's,
    // which it reads, and hold nothing.
    Level {
        level: FILM_HALATION_LEVEL,
        name: "film.halation_amount",
        holds: |e| e.film.halation_amount != crate::film::FULL,
    },
    // 2026-12-23: the film's grain, likewise.
    Level {
        level: FILM_GRAIN_LEVEL,
        name: "film.grain_amount",
        holds: |e| e.film.grain_amount != crate::film::FULL,
    },
    // 2026-12-25: what a frame let past the picture's edge leaves empty
    // filled. A build at 37 shows it black and would drop the field.
    Level {
        level: FILL_EDGE_LEVEL,
        name: "geometry.fill_edge",
        holds: |e| e.geometry.fill_edge,
    },
    // 2026-12-24: a Fill frame shape in a mask, switched off or not. A
    // build at 38 reads it as its `Unknown` and would drop it from the
    // mask.
    Level {
        level: FILL_FRAME_LEVEL,
        name: "Shape::FillFrame",
        holds: |e| {
            e.adjustments
                .iter()
                .flat_map(|a| &a.mask.components)
                .any(|c| matches!(c.shape, crate::mask::Shape::FillFrame {}))
        },
    },
    // 2026-12-26: a Quick Brush's association with its mask, and its
    // settings. A build before it reads the mask as an ordinary one and
    // would drop them.
    Level {
        level: QUICK_BRUSH_LEVEL,
        name: "adjustments.masking_brush",
        holds: |e| e.adjustments.iter().any(|a| a.quick_brush.is_some()),
    },
    // 2026-12-21: a rule that links the grading's wheels, the picture's
    // or a mask's, the section or the mask switched off or not. An
    // earlier build reads the edit without it and shows the same
    // picture, since the hues are stored, but would drop the link on a
    // write. Off holds nothing.
    Level {
        level: HARMONY_LEVEL,
        name: "grading.harmony",
        holds: |e| {
            e.grading.harmony.is_some()
                || e.adjustments
                    .iter()
                    .any(|a| a.look.grading.harmony.is_some())
        },
    },
    // 2026-12-28: a Subject, a Background, or an Object with fine edges,
    // the shape switched off or not. A build at 42 leaves the edge as it
    // was before there was a choice, and would drop it.
    Level {
        level: FINE_EDGES_LEVEL,
        name: "Shape::{Subject, Background, Object}.fine",
        holds: |e| {
            use crate::mask::Shape::{Background, Object, Subject};
            e.adjustments
                .iter()
                .flat_map(|a| &a.mask.components)
                .any(|c| {
                    matches!(
                        c.shape,
                        Subject { fine: true }
                            | Background { fine: true }
                            | Object { fine: true, .. }
                    )
                })
        },
    },
    // 2026-12-28: a film format other than 35 mm, the film on or off. An
    // earlier build prints the frame as 35 mm and would drop it. 35 mm
    // is what it reads, and holds nothing. 44 is promised (`PROMISED`,
    // in the tests).
    Level {
        level: FILM_FORMAT_LEVEL,
        name: "film.format",
        holds: |e| e.film.format != crate::FilmFormat::Mm35,
    },
    // 2026-12-29: an anamorphic lens's squeeze undone. An earlier build
    // shows the frame squeezed, its crop at another shape, and would
    // drop the field.
    Level {
        level: DESQUEEZE_LEVEL,
        name: "geometry.desqueeze",
        holds: |e| e.geometry.desqueeze != 1.0,
    },
    // 2026-12-30: the film's grain with its color at an amount of its
    // own, the film on or off, and the two alike too: a build before it
    // would drop the split on a write, and lays the color at the
    // brightness's amount. 48 is promised (`PROMISED`, in the tests).
    Level {
        level: GRAIN_COLOR_LEVEL,
        name: "film.grain_color_amount",
        holds: |e| e.film.grain_color_amount.is_some(),
    },
];

/// A level a field outside every state holds: the meta, a line's
/// records, anything else a sidecar writes beside its states. The same
/// numbers as [`LEVELS`]: a field added from now on takes the next one,
/// in either table. Every such field is in the file census
/// (`sidecar/census.rs`), which gives it this level or says why an
/// older build may drop it.
pub struct FileLevel {
    pub level: u32,
    pub name: &'static str,
    pub holds: fn(&Sidecar) -> bool,
}

/// Every file level, in order.
pub const FILE_LEVELS: &[FileLevel] = &[
    // 0.14.0: the location's four words (`Meta::sublocation`, `city`,
    // `state`, `country`) and the times they were set at. A build at 10
    // (0.13) reads the meta without them and drops them on its next
    // save. They landed before the first level (11), so every build
    // that knows 11 knows them, and they share it.
    FileLevel {
        level: 11,
        name: "meta location",
        holds: |s| {
            let (m, t) = (&s.meta, &s.meta_at);
            [&m.sublocation, &m.city, &m.state, &m.country]
                .iter()
                .any(|w| !w.is_empty())
                || [&t.sublocation, &t.city, &t.state, &t.country]
                    .iter()
                    .any(|set| !set.is_unset())
        },
    },
    // 2026-12-14: where the frame was taken (`Meta::position`), a
    // place or withheld, and the time it was set at. A build at 22
    // reads the meta without it and would drop it on its next save.
    FileLevel {
        level: POSITION_LEVEL,
        name: "meta position",
        holds: |s| s.meta.position.is_some() || !s.meta_at.position.is_unset(),
    },
    // 2026-12-23: the state a line started at, where a default preset
    // made it (`Line::start_id`). A build at 36 reads the line without
    // it, would take the start for a develop, and would drop it on its
    // next save. A frame started with no default preset holds none.
    FileLevel {
        level: START_LEVEL,
        name: "line start",
        holds: |s| s.lines().any(|l| l.recorded && l.start_id.is_some()),
    },
    // 2026-12-27: who made the frame and its rights (`Meta::credit`),
    // and the time they were set at. A build at 41 reads the meta
    // without them and would drop them on its next save.
    FileLevel {
        level: CREDIT_LEVEL,
        name: "meta credit",
        holds: |s| !s.meta.credit.is_empty() || !s.meta_at.credit.is_unset(),
    },
    // 2026-12-29: the creator's phone and address, and whether the frame
    // may be used for data mining, in the same credit. A build at 45
    // reads the credit without them and would drop them on its next save.
    FileLevel {
        level: CONTACT_LEVEL,
        name: "meta credit contact",
        holds: |s| s.meta.credit.holds_contact_level(),
    },
];

/// The highest level this build reads and writes under: the last of
/// either table, or [`VERSION`] when both are empty.
pub const KNOWN: u32 = {
    let mut known = VERSION;
    let mut i = 0;
    while i < LEVELS.len() {
        if LEVELS[i].level > known {
            known = LEVELS[i].level;
        }
        i += 1;
    }
    let mut i = 0;
    while i < FILE_LEVELS.len() {
        if FILE_LEVELS[i].level > known {
            known = FILE_LEVELS[i].level;
        }
        i += 1;
    }
    known
};

/// The write floor `s`'s fields outside its states raise it to: the
/// highest file level it holds, else [`VERSION`].
pub fn file_floor(s: &Sidecar) -> u32 {
    FILE_LEVELS
        .iter()
        .filter(|l| (l.holds)(s))
        .map(|l| l.level)
        .fold(VERSION, u32::max)
}

/// The write floor of a file whose written states are `edits`: the
/// highest level any of them holds, else [`VERSION`].
pub fn write_floor<'a>(edits: impl IntoIterator<Item = &'a Edit>) -> u32 {
    let mut floor = VERSION;
    for e in edits {
        for l in LEVELS.iter().rev() {
            if l.level <= floor {
                break;
            }
            if (l.holds)(e) {
                floor = l.level;
                break;
            }
        }
        if floor == KNOWN {
            break;
        }
    }
    floor
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Levels promised to pull requests not yet merged, which a later
    /// level landed ahead of. This build would take a file at one for
    /// its own, so a release waits for them or gives them up; each
    /// leaves this list as it lands.
    const PROMISED: &[u32] = &[44, 48];

    /// The levels run strictly up from the schema's next, by one, so
    /// none is ever skipped, but for those promised, or given twice, and
    /// the highest is known.
    #[test]
    fn the_levels_run_up_from_the_schema_s_next() {
        // A file level shares a state level only where the field landed
        // before that level was handed out: said here, one by one.
        const SHARED: &[(u32, &str)] = &[(11, "meta location")];
        let states: Vec<u32> = LEVELS.iter().map(|l| l.level).collect();
        let files: Vec<u32> = FILE_LEVELS.iter().map(|l| l.level).collect();
        for table in [&states, &files] {
            assert!(table.windows(2).all(|w| w[0] < w[1]), "{table:?}");
        }
        for l in FILE_LEVELS {
            assert!(
                !states.contains(&l.level) || SHARED.contains(&(l.level, l.name)),
                "{}: level {} is a state's; a file field takes the next one",
                l.name,
                l.level
            );
        }
        let mut all: Vec<u32> = states.iter().chain(&files).copied().collect();
        all.sort_unstable();
        all.dedup();
        let want: Vec<u32> = (VERSION + 1..=KNOWN)
            .filter(|l| !PROMISED.contains(l))
            .collect();
        assert_eq!(all, want, "none skipped, the highest known");
        assert_eq!(write_floor(&[Edit::default()]), VERSION);
        let mut rough = Edit::default();
        rough.grain.roughness = 0.8;
        assert_eq!(write_floor([&Edit::default(), &rough]), 11);
        assert!((LEVELS[0].holds)(&rough));
    }

    /// Effects with an Amount over zero hold level 19, switched off or
    /// not; an inert radius with every Amount at zero holds none, so an
    /// older build still writes the file.
    #[test]
    fn effects_with_an_amount_hold_level_19_on_or_off() {
        let mut edit = Edit::default();
        edit.effects.bloom.radius = 0.01;
        edit.effects.halation.hue = 10.0;
        assert_eq!(write_floor([&edit]), VERSION);
        edit.effects.diffusion.amount = 0.2;
        assert_eq!(write_floor([&edit]), 19);
        assert!((LEVELS[8].holds)(&edit));
        edit.effects.diffusion.enabled = false;
        assert_eq!(write_floor([&edit]), 19);
    }

    #[test]
    fn a_quick_brush_association_holds_its_level() {
        let mut edit = Edit::default();
        edit.adjustments.push(crate::Adjustment::default());
        assert_eq!(write_floor([&edit]), VERSION);
        edit.adjustments[0].quick_brush = Some(crate::brush::QuickBrush::default());
        assert_eq!(write_floor([&edit]), QUICK_BRUSH_LEVEL);
    }

    /// A lens blur away from its default with an Amount holds level 20,
    /// switched off or not; one at no Amount, or at its default (off),
    /// holds none.
    #[test]
    fn a_lens_blur_holds_level_20_on_or_off() {
        let mut edit = Edit::default();
        edit.lens_blur.amount = 0.0;
        edit.lens_blur.range = 0.3;
        assert_eq!(write_floor([&edit]), VERSION);
        edit.lens_blur = Default::default();
        assert_eq!(write_floor([&edit]), VERSION);
        edit.lens_blur.enabled = true;
        assert_eq!(write_floor([&edit]), 20);
        assert!((LEVELS[9].holds)(&edit));
        edit.lens_blur.boost = 0.9;
        edit.lens_blur.enabled = false;
        assert_eq!(write_floor([&edit]), 20);
    }

    /// A film away from its default holds level 21, switched off or
    /// not; at its default (off) it holds none.
    #[test]
    fn a_film_holds_level_21_on_or_off() {
        let mut edit = Edit::default();
        assert_eq!(write_floor([&edit]), VERSION);
        edit.film.enabled = true;
        assert_eq!(write_floor([&edit]), 21);
        assert!((LEVELS[10].holds)(&edit));
        edit.film.negative = "kodak_portra_400".into();
        edit.film.enabled = false;
        assert_eq!(write_floor([&edit]), 21);
        edit.film = Default::default();
        assert_eq!(write_floor([&edit]), VERSION);
    }

    /// The Mimizan demosaic holds level 25 and either blended with
    /// bilinear 33; every other choice holds none, and a film beside
    /// Mimizan still 25.
    #[test]
    fn the_later_demosaics_hold_their_levels() {
        let mut edit = Edit::default();
        for d in crate::Demosaic::ALL {
            edit.demosaic = *d;
            let want = match d {
                crate::Demosaic::Mimizan => 25,
                crate::Demosaic::Markesteijn3Bilinear | crate::Demosaic::MimizanBilinear => 33,
                _ => VERSION,
            };
            assert_eq!(write_floor([&edit]), want, "{d:?}");
        }
        edit.demosaic = crate::Demosaic::Mimizan;
        edit.film.enabled = true;
        assert_eq!(write_floor([&edit]), 25);
    }

    /// A vignette's center off the middle holds level 26; a vignette in
    /// the middle holds none.
    #[test]
    fn a_moved_vignette_center_holds_level_26() {
        let mut edit = Edit::default();
        edit.vignette.amount = -1.0;
        assert_eq!(write_floor([&edit]), VERSION);
        edit.vignette.center = [0.5, 0.25];
        assert_eq!(write_floor([&edit]), 26);
    }

    /// A look switched off holds level 28, at any strength; one on, or
    /// the switch off with no look named, holds none.
    #[test]
    fn a_look_switched_off_holds_level_28() {
        let mut edit = Edit::default();
        edit.look_lut.enabled = false;
        assert_eq!(write_floor([&edit]), VERSION);
        edit.look_lut.lut = crate::look::LutChoice::Named("warm".into());
        assert_eq!(write_floor([&edit]), 28);
        edit.look_lut.strength = 0.0;
        assert_eq!(write_floor([&edit]), 28);
        edit.look_lut.enabled = true;
        assert_eq!(write_floor([&edit]), VERSION);
    }

    /// A filter in front of the film's lens holds level 32, the film on
    /// or off; none holds nothing of it, and a film beside it only 21.
    #[test]
    fn a_film_filter_holds_level_32_on_or_off() {
        let mut edit = Edit::default();
        edit.film.enabled = true;
        assert_eq!(write_floor([&edit]), 21);
        for &f in crate::LensFilter::ALL {
            edit.film.filter = f;
            let want = if f == crate::LensFilter::None { 21 } else { 32 };
            assert_eq!(write_floor([&edit]), want, "{f:?}");
        }
        edit.film.filter = crate::LensFilter::Red;
        edit.film.enabled = false;
        assert_eq!(write_floor([&edit]), 32);
        let level = LEVELS.iter().find(|l| l.level == 32).unwrap();
        assert!((level.holds)(&edit));
    }

    /// A film format other than 35 mm holds its level, the film on or
    /// off; 35 mm holds nothing of it, and a film beside it only 21.
    #[test]
    fn a_film_format_holds_its_level() {
        for enabled in [true, false] {
            for &format in crate::FilmFormat::ALL {
                let mut edit = Edit::default();
                edit.film.enabled = enabled;
                edit.film.negative = "kodak_portra_400".into();
                edit.film.format = format;
                let want = if format == crate::FilmFormat::Mm35 {
                    21
                } else {
                    FILM_FORMAT_LEVEL
                };
                assert_eq!(write_floor([&edit]), want, "{format:?}");
            }
        }
    }

    /// A film's halation or grain at an amount of its own holds its
    /// level, the film on or off; at none and at the film's own it holds
    /// nothing, as the switches before them.
    #[test]
    fn a_film_amount_holds_its_level_but_at_none_and_full() {
        type Set = fn(&mut crate::Film, f32);
        let each: [(Set, u32); 2] = [
            (crate::Film::set_halation, FILM_HALATION_LEVEL),
            (crate::Film::set_grain, FILM_GRAIN_LEVEL),
        ];
        for (set, level) in each {
            for enabled in [true, false] {
                for (amount, want) in [
                    (0.0, 21),
                    (0.01, level),
                    (0.5, level),
                    (1.0, 21),
                    (2.0, level),
                ] {
                    let mut edit = Edit::default();
                    edit.film.enabled = enabled;
                    edit.film.negative = "kodak_portra_400".into();
                    set(&mut edit.film, amount);
                    assert_eq!(write_floor([&edit]), want, "{amount} at {level}");
                }
            }
        }
    }

    /// The grain's color split off holds its level at any amount, the
    /// film on or off, and none once it is not split.
    #[test]
    fn a_split_grain_holds_its_level() {
        for enabled in [true, false] {
            let mut edit = Edit::default();
            edit.film.enabled = enabled;
            edit.film.negative = "kodak_portra_400".into();
            for amount in [0.0, 0.5, 1.0, 2.0] {
                edit.film.set_grain_color(Some(amount));
                assert_eq!(write_floor([&edit]), GRAIN_COLOR_LEVEL, "{amount}");
            }
            edit.film.set_grain_color(None);
            assert_eq!(write_floor([&edit]), 21);
        }
    }

    /// An edit with a Depth shape, switched off or not, holds level 12,
    /// and with a Roughness besides still 12; one without holds less.
    #[test]
    fn a_depth_shape_holds_level_12() {
        use crate::mask::{Component, Shape};
        let mut edit = Edit::default();
        let mut a = crate::Adjustment::default();
        a.mask.components.push(Component {
            shape: Shape::DEPTH,
            enabled: false,
            ..Default::default()
        });
        edit.adjustments.push(a);
        assert_eq!(write_floor([&edit]), 12);
        assert!((LEVELS[1].holds)(&edit));
        edit.grain.roughness = 0.8;
        assert_eq!(write_floor([&edit]), 12);
        edit.adjustments.clear();
        assert_eq!(write_floor([&edit]), 11);
    }

    /// An edit with a frame's lift holds level 13, with a Depth shape
    /// besides still 13; one without, less.
    #[test]
    fn a_lift_holds_level_13() {
        let mut edit = Edit {
            lift: Some(2.0),
            ..Edit::default()
        };
        assert_eq!(write_floor([&edit]), 13);
        assert!((LEVELS[2].holds)(&edit));
        edit.grain.roughness = 0.8;
        assert_eq!(write_floor([&Edit::default(), &edit]), 13);
        edit.lift = None;
        assert_eq!(write_floor([&edit]), 11);
    }

    /// An edit with a lift under zero (a DNG's own `BaselineExposure`
    /// under its body's number) holds level 27; one over zero holds
    /// only 13, and one with none, nothing of either.
    #[test]
    fn a_lift_under_zero_holds_level_27() {
        let mut edit = Edit {
            lift: Some(-0.36),
            ..Edit::default()
        };
        assert_eq!(write_floor([&edit]), 27);
        let level = LEVELS.iter().find(|l| l.level == 27).unwrap();
        assert!((level.holds)(&edit));
        edit.lift = Some(0.64);
        assert!(!(level.holds)(&edit));
        assert_eq!(write_floor([&edit]), 13);
        edit.lift = None;
        assert!(!(level.holds)(&edit));
        assert_eq!(write_floor([&edit]), VERSION);
    }

    /// An edit naming a look in a folder holds level 14, at any
    /// strength, and with a lift besides still 14; one naming a look at
    /// the top of the directory, or none, holds nothing of it.
    #[test]
    fn a_look_in_a_folder_holds_level_14() {
        use crate::look::LutChoice;
        let mut edit = Edit::default();
        edit.look_lut.lut = LutChoice::Named("portraits/warm".into());
        assert_eq!(write_floor([&edit]), 14);
        assert!((LEVELS[3].holds)(&edit));
        edit.look_lut.strength = 0.0;
        assert_eq!(write_floor([&edit]), 14);
        edit.lift = Some(1.0);
        assert_eq!(write_floor([&Edit::default(), &edit]), 14);
        edit.lift = None;
        for top in ["warm", "Neon.agx", "none"] {
            edit.look_lut.lut = LutChoice::from_name(top);
            assert_eq!(write_floor([&edit]), VERSION, "{top}");
        }
    }

    /// A stretch holds level 15 and a shear 16, each alone and the two
    /// together; a frame with only its tilts holds neither.
    /// The file's own render, on or off, holds level 17; an edit of a
    /// frame that carries none, or a DCP's tone curve, holds nothing.
    #[test]
    fn the_files_own_render_holds_level_17() {
        let mut edit = Edit {
            own_render: Some(true),
            ..Edit::default()
        };
        assert_eq!(write_floor([&edit]), 17);
        edit.own_render = Some(false);
        assert_eq!(write_floor([&edit]), 17);
        edit.own_render = None;
        edit.camera.tone_curve = true;
        edit.camera.profile = crate::camera::ProfileChoice::Named("Natural".into());
        assert!(write_floor([&edit]) < 17);
    }

    /// An embedded DNG's own tone curve (without a gain table map) holds
    /// level 30 and counts as a develop.
    #[test]
    fn the_files_own_tone_curve_holds_level_30() {
        let mut edit = Edit {
            own_tone_curve: true,
            ..Edit::default()
        };
        assert_eq!(write_floor([&edit]), 30);
        assert!(!edit.develops_as(&Edit::default()));
        edit.own_tone_curve = false;
        assert!(write_floor([&edit]) < 30);
    }

    #[test]
    fn a_stretch_holds_level_15_and_a_shear_16() {
        let mut edit = Edit::default();
        edit.geometry.vertical = 10.0;
        assert_eq!(write_floor([&edit]), VERSION);
        edit.geometry.stretch = -8.0;
        assert_eq!(write_floor([&edit]), 15);
        assert!((LEVELS[4].holds)(&edit) && !(LEVELS[5].holds)(&edit));
        edit.geometry.shear = 2.0;
        assert_eq!(write_floor([&Edit::default(), &edit]), 16);
        edit.geometry.stretch = 0.0;
        assert_eq!(write_floor([&edit]), 16);
        assert!(!(LEVELS[4].holds)(&edit) && (LEVELS[5].holds)(&edit));
    }

    /// A perspective's strength below full holds its level, with tilts
    /// or without; at full it holds nothing.
    #[test]
    fn a_perspective_strength_holds_its_level() {
        let mut edit = Edit::default();
        edit.geometry.vertical = 10.0;
        assert_eq!(write_floor([&edit]), VERSION);
        edit.geometry.strength = 60.0;
        assert_eq!(write_floor([&edit]), PERSPECTIVE_STRENGTH_LEVEL);
        edit.geometry.vertical = 0.0;
        assert_eq!(write_floor([&edit]), PERSPECTIVE_STRENGTH_LEVEL);
        edit.geometry.strength = crate::geometry::FULL_STRENGTH;
        assert_eq!(write_floor([&edit]), VERSION);
        const {
            assert!(
                KNOWN >= PERSPECTIVE_STRENGTH_LEVEL,
                "this build knows the level"
            )
        };
    }

    /// A desqueeze holds its level; none holds nothing, and is not
    /// written.
    #[test]
    fn a_desqueeze_holds_its_level() {
        let mut edit = Edit::default();
        assert_eq!(write_floor([&edit]), VERSION);
        assert!(!serde_json::to_string(&edit).unwrap().contains("desqueeze"));
        edit.geometry.desqueeze = 1.33;
        assert_eq!(write_floor([&edit]), DESQUEEZE_LEVEL);
        let json = serde_json::to_string(&edit).unwrap();
        assert!(json.contains("\"desqueeze\":1.33"), "{json}");
        let back: Edit = serde_json::from_str(&json).unwrap();
        assert_eq!(back.geometry, edit.geometry);
    }

    /// A harmony over the grading's wheels holds its level, the
    /// picture's or a mask's, switched off or not; Off holds nothing,
    /// whatever the wheels' hues.
    #[test]
    fn a_harmony_holds_its_level() {
        use crate::grading::Range;
        use crate::harmony::Rule;
        let mut edit = Edit::default();
        edit.grading.shadows.hue = 210.0;
        edit.grading.shadows.saturation = 0.4;
        edit.adjustments.push(crate::Adjustment::default());
        assert_eq!(write_floor([&edit]), VERSION);
        edit.grading.harmonize(Some(Rule::Triad), Range::Shadows);
        assert_eq!(write_floor([&edit]), HARMONY_LEVEL);
        edit.grading.enabled = false;
        assert_eq!(write_floor([&edit]), HARMONY_LEVEL);
        edit.grading.harmonize(None, Range::Shadows);
        assert_eq!(write_floor([&edit]), VERSION);
        let mask = &mut edit.adjustments[0];
        mask.look
            .grading
            .harmonize(Some(Rule::Complementary), Range::Midtones);
        mask.enabled = false;
        assert_eq!(write_floor([&Edit::default(), &edit]), HARMONY_LEVEL);
        edit.adjustments[0]
            .look
            .grading
            .harmonize(None, Range::Midtones);
        assert_eq!(write_floor([&edit]), VERSION);
        const { assert!(KNOWN >= HARMONY_LEVEL, "this build knows the level") };
    }

    /// A position in the meta, a place or withheld, holds its file
    /// level, and a position's time alone (one set and cleared) too; no
    /// state holds it, and a meta without one holds nothing.
    #[test]
    fn a_position_holds_its_file_level() {
        let mut s = Sidecar::default();
        assert_eq!(file_floor(&s), VERSION);
        s.meta.position = Some(crate::meta::Place::Withheld);
        assert_eq!(file_floor(&s), POSITION_LEVEL);
        s.meta.position = crate::meta::Position::new(1.0, 2.0, None).map(crate::meta::Place::At);
        assert_eq!(file_floor(&s), POSITION_LEVEL);
        assert_eq!(write_floor([&Edit::default()]), VERSION);
        const { assert!(KNOWN >= POSITION_LEVEL, "this build knows the level") };
    }

    /// A credit holds its file level, and its time alone (one set and
    /// cleared) too; a frame that says none is written as before.
    #[test]
    fn a_credit_holds_its_file_level() {
        let mut s = Sidecar::default();
        assert_eq!(file_floor(&s), VERSION);
        assert!(!s.to_json().contains("credit"));
        s.meta.credit.copyright = "© A".into();
        assert_eq!(file_floor(&s), CREDIT_LEVEL);
        s.meta.credit = crate::meta::Credit::default();
        assert_eq!(file_floor(&s), VERSION);
        s.meta_at.credit.at = 5;
        assert_eq!(file_floor(&s), CREDIT_LEVEL);
        const { assert!(KNOWN >= CREDIT_LEVEL, "this build knows the level") };
    }

    /// Each of the creator's phone, their address, and the data mining
    /// holds a level of its own; the rest of the credit does not hold it.
    #[test]
    fn a_contact_or_data_mining_holds_its_file_level() {
        let sets: [fn(&mut crate::meta::Credit) -> &mut String; 7] = [
            |c| &mut c.phone,
            |c| &mut c.address,
            |c| &mut c.contact_city,
            |c| &mut c.contact_region,
            |c| &mut c.contact_postcode,
            |c| &mut c.contact_country,
            |c| &mut c.data_mining,
        ];
        for (i, field) in sets.into_iter().enumerate() {
            let mut s = Sidecar::default();
            s.meta.credit.email = "a@example.com".into();
            assert_eq!(file_floor(&s), CREDIT_LEVEL, "{i}");
            *field(&mut s.meta.credit) = "A".into();
            assert_eq!(file_floor(&s), CONTACT_LEVEL, "{i}");
        }
        const { assert!(KNOWN >= CONTACT_LEVEL, "this build knows the level") };
    }

    /// An edit whose crop may pass the picture's edge holds level 18,
    /// with a crop or without; one held on the picture holds nothing
    /// of it, whatever its crop.
    #[test]
    fn a_crop_past_the_edge_holds_level_18() {
        let mut edit = Edit::default();
        edit.geometry.past_edge = true;
        assert_eq!(write_floor([&edit]), 18);
        assert!((LEVELS[7].holds)(&edit));
        edit.lift = Some(1.0);
        assert_eq!(write_floor([&Edit::default(), &edit]), 18);
        edit.geometry.past_edge = false;
        edit.geometry.angle = 5.0;
        edit.geometry.crop = Some(crate::geometry::Crop::of([0.1, 0.1, 0.5, 0.5]));
        assert_eq!(write_floor([&edit]), 13);
    }

    /// The fill of the corners holds its level, with the crop let past
    /// the edge or held on the picture; off, it holds nothing.
    #[test]
    fn a_fill_of_the_corners_holds_its_level() {
        let mut edit = Edit::default();
        edit.geometry.past_edge = true;
        assert_eq!(write_floor([&edit]), 18);
        edit.geometry.fill_edge = true;
        assert_eq!(write_floor([&edit]), FILL_EDGE_LEVEL);
        edit.geometry.past_edge = false;
        assert_eq!(write_floor([&edit]), FILL_EDGE_LEVEL);
        edit.geometry.fill_edge = false;
        assert_eq!(write_floor([&edit]), VERSION);
        const { assert!(KNOWN >= FILL_EDGE_LEVEL, "this build knows the level") };
    }

    /// A curved linear gradient holds the curvature's level, switched
    /// off or not and bent either way; a straight one holds none.
    #[test]
    fn a_curved_linear_holds_its_level_and_a_straight_one_none() {
        let mut edit = Edit::default();
        edit.adjustments.push(crate::Adjustment {
            mask: crate::mask::Mask {
                components: vec![crate::mask::Component::default()],
                ..Default::default()
            },
            ..Default::default()
        });
        assert_eq!(write_floor([&edit]), VERSION);
        for bent in [0.5, -0.01] {
            for enabled in [true, false] {
                let c = &mut edit.adjustments[0].mask.components[0];
                c.enabled = enabled;
                c.shape = crate::mask::Shape::Linear {
                    from: [0.5, 0.2],
                    to: [0.5, 0.4],
                    curvature: bent,
                };
                assert_eq!(write_floor([&edit]), CURVATURE_LEVEL);
            }
        }
    }

    /// A Fill frame shape holds its level, switched off or not: an
    /// earlier build would drop it from the mask.
    #[test]
    fn a_fill_frame_holds_its_level_on_or_off() {
        let mut edit = Edit::default();
        edit.adjustments.push(crate::Adjustment::default());
        assert_eq!(write_floor([&edit]), VERSION);
        let shapes = &mut edit.adjustments[0].mask.components;
        shapes.push(crate::mask::Component {
            shape: crate::mask::Shape::of_kind("Fill frame"),
            ..Default::default()
        });
        for enabled in [true, false] {
            edit.adjustments[0].mask.components[0].enabled = enabled;
            assert_eq!(write_floor([&edit]), FILL_FRAME_LEVEL);
        }
    }

    /// A Subject, a Background, or an Object with fine edges holds its
    /// level, switched off or not, and the plain one none.
    #[test]
    fn fine_edges_hold_their_level() {
        use crate::mask::Shape;
        let mut edit = Edit::default();
        edit.adjustments.push(crate::Adjustment::default());
        for (fine, level) in [(false, VERSION), (true, FINE_EDGES_LEVEL)] {
            let object = Shape::Object {
                picks: Vec::new(),
                boxes: Vec::new(),
                fine,
            };
            for shape in [Shape::Subject { fine }, Shape::Background { fine }, object] {
                for enabled in [true, false] {
                    edit.adjustments[0].mask.components = vec![crate::mask::Component {
                        shape: shape.clone(),
                        enabled,
                        ..Default::default()
                    }];
                    assert_eq!(write_floor([&edit]), level, "{shape:?}");
                }
            }
        }
    }

    /// An edit with the Negative section on holds its level, even
    /// at the section's defaults: an older build would show the
    /// negative as a negative. Off, it holds nothing, even with a
    /// base kept for when it goes back on. A slide on holds nothing
    /// either: Slide adds no stage, so an older build shows the
    /// identical picture.
    #[test]
    fn a_negative_on_holds_its_level_and_a_negative_off_holds_none() {
        let mut edit = Edit {
            negative: crate::Negative::on(crate::NegativeKind::ColorNegative),
            ..Default::default()
        };
        assert_eq!(write_floor([&edit]), NEGATIVE_LEVEL);
        assert!((LEVELS
            .iter()
            .find(|l| l.name == "negative")
            .unwrap()
            .holds)(&edit));
        edit.negative.base = [0.72, 0.41, 0.26];
        edit.negative.base_source = crate::BaseSource::Sampled;
        assert_eq!(write_floor([&edit]), NEGATIVE_LEVEL);
        edit.negative.enabled = false;
        assert_eq!(write_floor([&edit]), VERSION);
        assert!(!(LEVELS
            .iter()
            .find(|l| l.name == "negative")
            .unwrap()
            .holds)(&edit));
    }

    /// A slide with the section on holds nothing, while a black
    /// and white negative on holds the level: the slide's stage
    /// list is the off list step for step, the mono conversion is
    /// not.
    #[test]
    fn a_slide_on_holds_no_level_and_a_mono_negative_on_holds_it() {
        let slide = Edit {
            negative: crate::Negative::on(crate::NegativeKind::Slide),
            ..Default::default()
        };
        assert_eq!(write_floor([&slide]), VERSION);
        assert!(!(LEVELS
            .iter()
            .find(|l| l.name == "negative")
            .unwrap()
            .holds)(&slide));
        let mono = Edit {
            negative: crate::Negative::on(crate::NegativeKind::BlackWhiteNegative),
            ..Default::default()
        };
        assert_eq!(write_floor([&mono]), NEGATIVE_LEVEL);
        assert!((LEVELS
            .iter()
            .find(|l| l.name == "negative")
            .unwrap()
            .holds)(&mono));
    }
}
