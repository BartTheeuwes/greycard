//! The grains the tests measure: today's, as the export draws it; a
//! reference field with no flaw, or with one put in on purpose so a
//! measurement can be seen to catch it; and the published grain of
//! Zhang et al., and the Film section's, spektrafilm's, read the same way.

mod analytic;
pub mod film;
mod noise;
mod reference;
mod today;

pub use analytic::Analytic;
pub use film::FilmGrain;
pub use reference::{Flaw, Reference};
pub use today::Today;

/// The encoded standard deviation at a full Amount at the tone's peak:
/// about today's at mid grey.
const PEAK_SD: f32 = 0.03;
