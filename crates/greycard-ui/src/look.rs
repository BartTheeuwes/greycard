//! Thumbnail display choices the filmstrip and the grid have in common. Each
//! keeps its own preference (`strip_look` and `grid_look` in `settings.json`)
//! and its own geometry ([`strip::Look`](crate::strip::Look),
//! [`grid::Look`](crate::grid::Look)).

/// Where a thumbnail shows its rating and flag: on the line below the
/// picture, as a badge on the picture's corner, or not at all. A view with no
/// line below the picture (the filmstrip's edge-to-edge layout) draws `Below`
/// as `Photo`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize)]
#[serde(rename_all = "lowercase")]
pub enum RatingsAndFlagsDisplay {
    #[default]
    Below,
    Photo,
    Hidden,
}

impl RatingsAndFlagsDisplay {
    pub const ALL: [RatingsAndFlagsDisplay; 3] = [
        RatingsAndFlagsDisplay::Below,
        RatingsAndFlagsDisplay::Photo,
        RatingsAndFlagsDisplay::Hidden,
    ];

    /// Serialized name in `settings.json`.
    pub const fn name(self) -> &'static str {
        match self {
            RatingsAndFlagsDisplay::Below => "below",
            RatingsAndFlagsDisplay::Photo => "photo",
            RatingsAndFlagsDisplay::Hidden => "hidden",
        }
    }

    /// Parse a serialized placement name, returning `None` for unknown values.
    pub fn named(name: &str) -> Option<RatingsAndFlagsDisplay> {
        RatingsAndFlagsDisplay::ALL
            .into_iter()
            .find(|r| r.name() == name)
    }
}
