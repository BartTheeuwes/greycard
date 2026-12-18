//! The film simulation: a negative printed on a paper, ported from
//! spektrafilm (`greycard-film`), in the tone curve's place (notes
//! §878, §905). The stocks are named by the pack's ids, as strings, so
//! a sidecar naming a stock this build's pack lacks still reads,
//! develops without the film, and is written back as it was.
//!
//! The print's brightness counts from a match of mid grey to our
//! display's (`greycard_film::exposure::match_grey`): the match's stops
//! for the pairing are recorded in the edit at its first change
//! ([`Film::base`]), so a later change to the match, its target, or a
//! default never moves an existing edit. Off, and left out of a
//! sidecar, at its default, so every sidecar and develop key written
//! before it is unchanged.

use serde::{Deserialize, Serialize};

/// The Exposure slider's ends, stops.
pub const EXPOSURE: (f32, f32) = (-3.0, 3.0);

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Film {
    /// The section's switch: off by default.
    pub enabled: bool,
    /// The negative's stock id in the pack (`kodak_portra_400`); empty
    /// until the section's first change.
    pub negative: String,
    /// The paper's stock id (`kodak_portra_endura`); empty until the
    /// first change.
    pub paper: String,
    /// The grey match's stops for this pairing, recorded when the
    /// pairing was chosen: what the print exposure counts from. None
    /// only in a file written by hand or a preset, when the develop
    /// matches it itself.
    pub base: Option<f32>,
    /// The user's print exposure on top of the base, stops: over zero
    /// a brighter print.
    pub exposure: f32,
    /// The halation and the scatter in the emulsion.
    pub halation: bool,
    /// The film's grain.
    pub grain: bool,
    /// A colored filter in front of the lens, none by default.
    #[serde(deserialize_with = "crate::meta::newer_loose")]
    pub filter: LensFilter,
}

/// A colored filter in front of the lens, as for black and white film:
/// it changes the film's response to the scene's colors, a neutral grey
/// metered as without it (`greycard_film::lens_filter`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum LensFilter {
    #[default]
    None,
    Yellow,
    Orange,
    Red,
    Green,
    Blue,
}

impl LensFilter {
    pub const ALL: &[LensFilter] = &[
        LensFilter::None,
        LensFilter::Yellow,
        LensFilter::Orange,
        LensFilter::Red,
        LensFilter::Green,
        LensFilter::Blue,
    ];

    /// The name a sidecar writes, and the panel's menu keys.
    pub fn name(self) -> &'static str {
        match self {
            LensFilter::None => "none",
            LensFilter::Yellow => "yellow",
            LensFilter::Orange => "orange",
            LensFilter::Red => "red",
            LensFilter::Green => "green",
            LensFilter::Blue => "blue",
        }
    }

    /// The filter of `name`, none for one this build does not know.
    pub fn from_name(name: &str) -> Self {
        Self::ALL
            .iter()
            .copied()
            .find(|f| f.name() == name)
            .unwrap_or_default()
    }
}

impl Default for Film {
    fn default() -> Self {
        Self {
            enabled: false,
            negative: String::new(),
            paper: String::new(),
            base: None,
            exposure: 0.0,
            halation: true,
            grain: true,
            filter: LensFilter::None,
        }
    }
}

impl Film {
    /// Whether this is the default, which a sidecar leaves out.
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }

    /// Whether it acts: switched on with both stocks named. Whether
    /// this build's pack has them is the develop's to say.
    pub fn acts(&self) -> bool {
        self.enabled && !self.negative.is_empty() && !self.paper.is_empty()
    }

    /// The Exposure held to the slider's ends; zero for one not a
    /// number.
    pub fn exposure_held(&self) -> f32 {
        if self.exposure.is_finite() {
            self.exposure.clamp(EXPOSURE.0, EXPOSURE.1)
        } else {
            0.0
        }
    }

    /// The recorded base, when it is a number.
    pub fn base_held(&self) -> Option<f32> {
        self.base.filter(|b| b.is_finite())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn off_by_default_and_acting_only_with_both_stocks() {
        let mut f = Film::default();
        assert!(f.is_default() && !f.acts());
        f.enabled = true;
        assert!(!f.is_default() && !f.acts());
        f.negative = "kodak_portra_400".into();
        assert!(!f.acts());
        f.paper = "kodak_portra_endura".into();
        assert!(f.acts());
        f.enabled = false;
        assert!(!f.acts());
    }

    #[test]
    fn a_files_numbers_are_held() {
        let f = Film {
            exposure: 9.0,
            base: Some(f32::NAN),
            ..Film::default()
        };
        assert_eq!(f.exposure_held(), EXPOSURE.1);
        assert_eq!(f.base_held(), None);
        let f = Film {
            exposure: f32::NAN,
            ..Film::default()
        };
        assert_eq!(f.exposure_held(), 0.0);
    }

    /// A stock this build has never heard of reads and writes back as
    /// it was: the name is a string, not an enum.
    #[test]
    fn an_unknown_stock_round_trips() {
        let json = r#"{"enabled": true, "negative": "agfa_vista_200", "paper": "made_up", "base": -0.25, "exposure": 0.5}"#;
        let f: Film = serde_json::from_str(json).unwrap();
        assert_eq!(f.negative, "agfa_vista_200");
        assert_eq!(f.paper, "made_up");
        assert_eq!(f.base, Some(-0.25));
        assert!(f.halation && f.grain);
        let back: Film = serde_json::from_str(&serde_json::to_string(&f).unwrap()).unwrap();
        assert_eq!(back, f);
    }

    /// A filter is written by its name and read back; every name is
    /// serde's own; and a name this build does not know is refused in
    /// a file of its own schema, as any enum's.
    #[test]
    fn a_filter_round_trips_by_name() {
        for &filter in LensFilter::ALL {
            let f = Film {
                filter,
                ..Film::default()
            };
            let json = serde_json::to_value(&f).unwrap();
            assert_eq!(json["filter"], filter.name());
            assert_eq!(LensFilter::from_name(filter.name()), filter);
            let back: Film = serde_json::from_value(json).unwrap();
            assert_eq!(back, f);
        }
        let json = r#"{"enabled": true, "filter": "magenta"}"#;
        assert!(serde_json::from_str::<Film>(json).is_err());
        assert_eq!(LensFilter::from_name("magenta"), LensFilter::None);
        // An older file, with no filter, reads as none.
        let f: Film = serde_json::from_str(r#"{"enabled": true}"#).unwrap();
        assert_eq!(f.filter, LensFilter::None);
    }
}
