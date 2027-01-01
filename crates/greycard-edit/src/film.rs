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
/// The ends of the Halation and Grain sliders, a share of the film's
/// own.
pub const AMOUNT: (f32, f32) = (0.0, 2.0);
/// The amount the film's own halation and grain are at: the sliders'
/// default, and what a file with no amount has.
pub const FULL: f32 = 1.0;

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
    /// The halation and the scatter in the emulsion, on or off. Read
    /// with its amount ([`Film::halation_held`]) and written with it
    /// ([`Film::set_halation`]).
    pub halation: bool,
    /// The film's grain, on or off, likewise ([`Film::grain_held`],
    /// [`Film::set_grain`]).
    pub grain: bool,
    /// How much of the film's halation, 1 its own: beside the switch and
    /// not in its place, so an older greycard still reads the state.
    /// Left out at 1, so a file from before it is unchanged.
    #[serde(skip_serializing_if = "at_full")]
    pub halation_amount: f32,
    /// How much of the film's grain, likewise.
    #[serde(skip_serializing_if = "at_full")]
    pub grain_amount: f32,
    /// How much of the color of the film's grain, where it is split from
    /// its brightness, the switch and the amount above then the
    /// brightness's; none, one amount for both. Read with
    /// [`Film::grain_color_held`] and written with
    /// [`Film::set_grain_color`]. Left out at none, so a file from
    /// before it is unchanged.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub grain_color_amount: Option<f32>,
    /// A colored filter in front of the lens, none by default.
    #[serde(deserialize_with = "crate::meta::newer_loose")]
    pub filter: LensFilter,
    /// The size of film the picture is taken as, 35 mm by default. Left
    /// out there, so a file from before it is unchanged.
    #[serde(
        skip_serializing_if = "FilmFormat::is_default",
        deserialize_with = "crate::meta::newer_loose"
    )]
    pub format: FilmFormat,
}

fn at_full(amount: &f32) -> bool {
    *amount == FULL
}

/// An amount as it acts: none where its switch is off or the panel's
/// whole percents show 0, held to the slider's ends, and the film's own
/// for one not a number.
fn held(on: bool, amount: f32) -> f32 {
    match (on, amount.is_finite()) {
        (false, _) => 0.0,
        (true, true) if (amount * 100.0).round() <= 0.0 => 0.0,
        (true, true) => amount.clamp(AMOUNT.0, AMOUNT.1),
        (true, false) => FULL,
    }
}

/// The switch and the number an amount is written as: none is the
/// switch off with the number at its default, so 0 and 1 are written as
/// the switch alone was.
fn written(amount: f32) -> (bool, f32) {
    if held(true, amount) > 0.0 {
        (true, held(true, amount))
    } else {
        (false, FULL)
    }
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

/// The size of film the picture is taken as: its long edge is the
/// picture's, whatever the picture's shape. The grain, the halation, and
/// what else is sized on the film cover less of the picture on a larger
/// one. The long edges are the engine's (`greycard_engine::film`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum FilmFormat {
    #[default]
    #[serde(rename = "35mm")]
    Mm35,
    /// 6 × 6 on 120 film; 6 × 4.5 has the same long edge.
    #[serde(rename = "6x6")]
    SixSix,
    #[serde(rename = "6x7")]
    SixSeven,
    #[serde(rename = "6x9")]
    SixNine,
    /// Sheet film, inches.
    #[serde(rename = "4x5")]
    FourFive,
    #[serde(rename = "8x10")]
    EightTen,
}

impl FilmFormat {
    /// Every format, smallest first.
    pub const ALL: &[FilmFormat] = &[
        FilmFormat::Mm35,
        FilmFormat::SixSix,
        FilmFormat::SixSeven,
        FilmFormat::SixNine,
        FilmFormat::FourFive,
        FilmFormat::EightTen,
    ];

    /// The name a sidecar writes, and the panel's menu keys.
    pub fn name(self) -> &'static str {
        match self {
            FilmFormat::Mm35 => "35mm",
            FilmFormat::SixSix => "6x6",
            FilmFormat::SixSeven => "6x7",
            FilmFormat::SixNine => "6x9",
            FilmFormat::FourFive => "4x5",
            FilmFormat::EightTen => "8x10",
        }
    }

    /// What the history calls it: the panel's own menu words.
    pub fn words(self) -> &'static str {
        match self {
            FilmFormat::Mm35 => "35 mm",
            FilmFormat::SixSix => "120 (6 × 6)",
            FilmFormat::SixSeven => "120 (6 × 7)",
            FilmFormat::SixNine => "120 (6 × 9)",
            FilmFormat::FourFive => "4 × 5",
            FilmFormat::EightTen => "8 × 10",
        }
    }

    /// The format of `name`, 35 mm for one this build does not know.
    pub fn from_name(name: &str) -> Self {
        Self::ALL
            .iter()
            .copied()
            .find(|f| f.name() == name)
            .unwrap_or_default()
    }

    fn is_default(&self) -> bool {
        *self == Self::default()
    }
}

/// Whether a film's grain has any of its brightness, and any of its
/// color ([`Film::grain_laid`]). A print of one color shows the first
/// alone.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct GrainLaid {
    pub brightness: bool,
    pub color: bool,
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
            halation_amount: FULL,
            grain_amount: FULL,
            grain_color_amount: None,
            filter: LensFilter::None,
            format: FilmFormat::Mm35,
        }
    }
}

impl Film {
    /// Whether this is the default, which a sidecar leaves out.
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }

    /// Whether a film was ever chosen: the first switch-on names the
    /// stocks and settles the format with them, so from there no format
    /// written means 35 mm. Before it, the format is still the picture's
    /// size to pick (`greycard_engine::film::format_for`).
    pub fn chosen(&self) -> bool {
        !self.negative.is_empty()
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

    /// The halation's amount as it acts, 0 to 2: 1 the film's own, 0
    /// none, the scatter with it.
    pub fn halation_held(&self) -> f32 {
        held(self.halation, self.halation_amount)
    }

    /// The grain's amount as it acts, likewise: its brightness's alone
    /// where the two are split.
    pub fn grain_held(&self) -> f32 {
        held(self.grain, self.grain_amount)
    }

    /// The amount of the grain's color as it acts, where it is split
    /// from the brightness's. It has no switch: 0 is none of it.
    pub fn grain_color_held(&self) -> Option<f32> {
        self.grain_color_amount.map(|a| held(true, a))
    }

    /// What the film lays of its grain.
    pub fn grain_laid(&self) -> GrainLaid {
        let brightness = self.grain_held() > 0.0;
        GrainLaid {
            brightness,
            color: self.grain_color_held().map_or(brightness, |c| c > 0.0),
        }
    }

    /// Set the halation's amount, in the one form each has: 0 the
    /// switch off.
    pub fn set_halation(&mut self, amount: f32) {
        (self.halation, self.halation_amount) = written(amount);
    }

    /// Set the grain's amount, likewise.
    pub fn set_grain(&mut self, amount: f32) {
        (self.grain, self.grain_amount) = written(amount);
    }

    /// Set the amount of the grain's color, split from its brightness's,
    /// or none for the one amount.
    pub fn set_grain_color(&mut self, amount: Option<f32>) {
        self.grain_color_amount = amount.map(|a| held(true, a));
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

    /// The switches of a file from before the amounts read as 0 and 1,
    /// and those two are written as the switch alone, to the byte; any
    /// other amount is a number beside it.
    #[test]
    fn the_amounts_at_none_and_full_are_the_switches() {
        for (halation, grain) in [(true, true), (true, false), (false, true), (false, false)] {
            let old = format!(
                r#"{{"enabled":true,"negative":"a","paper":"b","base":null,"exposure":0.0,"halation":{halation},"grain":{grain},"filter":"none"}}"#
            );
            let f: Film = serde_json::from_str(&old).unwrap();
            assert_eq!(f.halation_held(), if halation { 1.0 } else { 0.0 });
            assert_eq!(f.grain_held(), if grain { 1.0 } else { 0.0 });
            assert_eq!(serde_json::to_string(&f).unwrap(), old);
            let mut set = f.clone();
            set.set_halation(1.5);
            set.set_grain(0.25);
            assert_eq!((set.halation_held(), set.grain_held()), (1.5, 0.25));
            let json = serde_json::to_value(&set).unwrap();
            assert_eq!(json["halation"], true);
            assert_eq!(json["halation_amount"], 1.5);
            assert_eq!(json["grain"], true);
            assert_eq!(json["grain_amount"], 0.25);
            assert_eq!(serde_json::from_value::<Film>(json).unwrap(), set);
            set.set_halation(f.halation_held());
            set.set_grain(f.grain_held());
            assert_eq!(set, f, "one form for each amount");
        }
    }

    /// The grain's color split off is a number of its own, 0 among
    /// them, beside the brightness's in its own form; not split is
    /// left out, and a file from before it reads so.
    #[test]
    fn the_grains_color_is_written_only_where_it_is_split() {
        let old = r#"{"enabled":true,"negative":"a","paper":"b","base":null,"exposure":0.0,"halation":true,"grain":true,"filter":"none"}"#;
        let f: Film = serde_json::from_str(old).unwrap();
        assert_eq!(f.grain_color_held(), None);
        for (amount, want) in [
            (0.0, 0.0),
            (0.004, 0.0),
            (0.5, 0.5),
            (1.0, 1.0),
            (9.0, 2.0),
            (f32::NAN, 1.0),
        ] {
            let mut set = f.clone();
            set.set_grain_color(Some(amount));
            assert_eq!(set.grain_color_held(), Some(want), "{amount}");
            let json = serde_json::to_value(&set).unwrap();
            assert_eq!(json["grain_color_amount"], want);
            assert_eq!(serde_json::from_value::<Film>(json).unwrap(), set);
            // The brightness's is as it was, and moves alone.
            assert_eq!(set.grain_held(), 1.0);
            set.set_grain(0.0);
            assert_eq!(set.grain_color_held(), Some(want));
            let laid = GrainLaid {
                brightness: false,
                color: want > 0.0,
            };
            assert_eq!(set.grain_laid(), laid, "{amount}");
            set.set_grain(1.0);
            set.set_grain_color(None);
            assert_eq!(serde_json::to_string(&set).unwrap(), old);
        }
        let mut one = f;
        for (amount, laid) in [(0.5, true), (0.0, false)] {
            one.set_grain(amount);
            let both = GrainLaid {
                brightness: laid,
                color: laid,
            };
            assert_eq!(one.grain_laid(), both);
        }
    }

    /// A hand-written amount is held to the slider's ends; one under a
    /// switch that is off acts as none; and none under a switch that is
    /// on is none too, as is one the panel shows as 0%.
    #[test]
    fn a_files_amounts_are_held() {
        let film = |halation, halation_amount| Film {
            halation,
            halation_amount,
            grain: halation,
            grain_amount: halation_amount,
            ..Film::default()
        };
        for (on, amount, want) in [
            (true, 9.0, 2.0),
            (true, -1.0, 0.0),
            (true, 0.0, 0.0),
            (true, 0.003, 0.0),
            (true, 0.0049, 0.0),
            (true, 0.006, 0.006),
            (true, f32::NAN, 1.0),
            (false, 1.5, 0.0),
        ] {
            let f = film(on, amount);
            assert_eq!(f.halation_held(), want, "{on} {amount}");
            assert_eq!(f.grain_held(), want, "{on} {amount}");
        }
        let mut f = Film::default();
        f.set_halation(f32::NAN);
        f.set_grain(7.0);
        assert_eq!((f.halation_held(), f.grain_held()), (1.0, 2.0));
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

    /// A format is written by its name and read back; 35 mm is left out,
    /// so a film from before the formats reads as it and is written back
    /// to the byte; and a name this build does not know is refused in a
    /// file of its own schema, as a filter's.
    #[test]
    fn a_format_round_trips_by_name_and_35_mm_is_left_out() {
        for &format in FilmFormat::ALL {
            let f = Film {
                format,
                ..Film::default()
            };
            let json = serde_json::to_value(&f).unwrap();
            if format == FilmFormat::Mm35 {
                assert!(json.get("format").is_none(), "{json}");
            } else {
                assert_eq!(json["format"], format.name());
            }
            assert_eq!(FilmFormat::from_name(format.name()), format);
            assert_eq!(serde_json::from_value::<Film>(json).unwrap(), f);
        }
        let old = r#"{"enabled":true,"negative":"a","paper":"b","base":null,"exposure":0.0,"halation":true,"grain":true,"filter":"none"}"#;
        let f: Film = serde_json::from_str(old).unwrap();
        assert_eq!(f.format, FilmFormat::Mm35);
        assert_eq!(serde_json::to_string(&f).unwrap(), old);
        assert!(serde_json::from_str::<Film>(r#"{"format": "110"}"#).is_err());
        assert_eq!(FilmFormat::from_name("110"), FilmFormat::Mm35);
        let newer: Film =
            crate::meta::reading_newer(true, || serde_json::from_str(r#"{"format": "110"}"#))
                .unwrap();
        assert_eq!(newer.format, FilmFormat::Mm35);
    }
}
