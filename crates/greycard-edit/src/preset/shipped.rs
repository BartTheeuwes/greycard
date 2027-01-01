//! The presets greycard ships, by group: the list, and nothing else.
//!
//! Each is a `.gcp` file in `presets/<group>/<stem>.gcp` of this crate,
//! put in the user's store once ([`super::Store::seed`]). They are the
//! work of c-s-1 (<https://github.com/c-s-1>), under CC0 1.0;
//! `presets/README.md` says what we changed.
//!
//! To stop shipping one, take its line out. To add one, put its file
//! in its group's folder and add its line. A stem is what the store's
//! record knows a preset by, so it is one preset's across the groups,
//! and is never given to another.

/// A preset this build ships.
#[derive(Debug, Clone, Copy)]
pub struct Shipped {
    /// The group it goes into in the user's store.
    pub group: &'static str,
    /// Its file's stem.
    pub stem: &'static str,
    /// The file.
    pub text: &'static str,
}

macro_rules! shipped {
    ($($group:literal: [$($stem:literal),* $(,)?]),* $(,)?) => {
        &[$($(Shipped {
            group: $group,
            stem: $stem,
            text: include_str!(concat!("../../presets/", $group, "/", $stem, ".gcp")),
        },)*)*]
    };
}

pub const SHIPPED: &[Shipped] = shipped! {
    "Essentials": [
        "bright-and-airy",
        "flat-matte",
        "high-key-clean",
        "low-key-moody",
        "punchy-standard",
        "soft-daylight",
    ],
    "Black and White": [
        "classic-silver",
        "cyanotype",
        "fine-grain-low-contrast",
        "green-filter-mono",
        "infrared-mono",
        "orange-filter-mono",
        "platinum-tone",
        "reportage-push",
        "selenium-tone",
        "sepia",
    ],
    "Film": [
        "cross-processed-negative",
        "expired-negative",
        "high-iso-negative",
        "instant-classic",
        "instant-flash",
        "instant-warm",
        "peel-apart-instant",
        "slide-pushed",
        "slide-vivid",
        "slide-warm",
        "tungsten-balanced",
    ],
    "Portrait": [
        "backlit-flare",
        "backlit-portrait",
        "creamy-portrait",
        "direct-flash-look",
        "editorial-contrast",
        "low-key-studio",
        "warm-portrait",
    ],
    "Landscape": [
        "alpine-crisp",
        "autumn-color",
        "blue-and-yellow-polarizer-blue",
        "blue-and-yellow-polarizer-gold",
        "blue-hour-ambient",
        "clear-day",
        "coastal-blue",
        "fog",
        "golden-hour",
        "harsh-midday",
        "spring-pastel",
        "storm-drama",
        "sunset-glow",
        "winter-grey",
    ],
    "Urban": [
        "afternoon-city-warm",
        "concrete-neutral",
        "gritty-street",
        "rainy-pavement",
        "subway-fluorescent",
    ],
    "Vintage": [
        "eighties-consumer",
        "nostalgia-matte",
        "old-postcard",
        "sun-bleached-print",
    ],
    "Diffusion": [
        "black-mist",
        "golden-mist",
    ],
    "Cinematic": [
        "bleach-bypass",
        "cold-thriller",
        "day-for-night",
        "faded-seventies",
        "indie-muted",
        "neon-night",
        "print-film-warm",
        "silver-noir",
        "split-tone-magenta-cyan",
        "teal-and-orange",
    ],
    "Creative": [
        "dark-fantasy",
        "duotone-amber",
        "duotone-teal",
        "false-color-infrared",
        "high-key-pastel",
        "painterly-soft",
        "plastic-lens",
        "solarized",
        "toy-camera",
    ],
};

/// Earlier releases' texts of the presets in [`SHIPPED`], in their
/// group and under their stem: when a shipped file changes, its old
/// text is kept and listed here. A user's copy still byte for byte one
/// of these was never touched, and the seed writes this build's over
/// it; a copy that differs is the user's.
pub const SUPERSEDED: &[Shipped] = &[];
