use super::*;
use greycard_core::lut::{Encoding, Kind, Primaries};

fn entry(name: &str, title: Option<&str>) -> Entry {
    Entry {
        name: name.into(),
        variant: None,
        path: std::path::PathBuf::new(),
        title: title.map(str::to_string),
        size: 33,
        kind: Kind::Cube3d,
        encoding: Encoding::default(),
        primaries: Primaries::default(),
        comments: Vec::new(),
        place: Place::Own,
    }
}

/// Under a camera profile's own curve only a general table is laid
/// on: one fitted, or made for a curve of ours, is skipped, and its
/// look is the list's to dim.
#[test]
fn only_a_general_table_goes_over_a_profiles_curve() {
    let cube = |comment: &str| {
        let text = format!("{comment}LUT_3D_SIZE 2\n{}", "0 0 0\n".repeat(8));
        let lut = lut::Lut3d::from_cube(&text).unwrap();
        lut::Look::new(std::sync::Arc::new(lut), 1.0).unwrap()
    };
    assert!(over_profile_curve(&cube("")));
    assert!(over_profile_curve(&cube("# a film emulation\n")));
    assert!(!over_profile_curve(&cube("# display_curve: agx\n")));
    assert!(!over_profile_curve(&cube("# display_curve: channels\n")));
    assert!(!over_profile_curve(&cube("# display_curve: filmic\n")));
    let mut fitted_one = entry("R6 Faithful", None);
    fitted_one.comments = vec!["display_curve: agx".into()];
    let looks = vec![fitted_one, entry("Slide", None)];
    let agx = DisplayCurve::Agx;
    assert!(super::fitted(&looks, "R6 Faithful", agx));
    assert!(!super::fitted(&looks, "Slide", agx));
    assert!(!super::fitted(&looks, "none", agx));
}

/// The list dims a look under a profile's curve by the one table the
/// render takes for the edit's curve, not by any of its tables: a
/// look whose own file is general and whose AgX variant is fitted
/// goes over the profile's curve under per channel and not under
/// AgX.
#[test]
fn the_table_for_the_curve_decides_the_dimming() {
    let general = entry("Kodak", None);
    let mut agx = entry("Kodak", None);
    agx.variant = Some(DisplayCurve::Agx);
    agx.comments = vec!["display_curve: agx".into()];
    let looks = vec![general, agx];
    assert!(!super::fitted(&looks, "Kodak", DisplayCurve::Channels));
    assert!(super::fitted(&looks, "Kodak", DisplayCurve::Agx));
}

/// The grouped list with no fitted table to group: the names and
/// labels of its rows, which are all looks.
fn rows(looks: &[Entry], chosen: &str) -> Vec<(String, String)> {
    let open = BTreeMap::new();
    plain(grouped(
        looks,
        Listing {
            chosen,
            camera: "Canon EOS R6m2",
            curve: DisplayCurve::Channels,
            open: &open,
        },
    ))
}

fn plain(rows: Vec<Row>) -> Vec<(String, String)> {
    rows.into_iter()
        .map(|r| match r {
            Row::Look { name, label, .. } => (name, label),
            Row::Heading { .. } => panic!("a heading with nothing fitted"),
        })
        .collect()
}

fn lines(text: &[&str]) -> Vec<String> {
    text.iter().map(|s| s.to_string()).collect()
}

/// A table the match fitted, as its header now reads: the look's
/// own file under per channel, its variant under another curve.
fn fitted(name: &str, curve: DisplayCurve, make: &str, model: &str) -> Entry {
    let camera = greycard_core::raw::camera_name(make, model);
    let mut e = entry(name, Some(&fitted_title(name, &camera, Some(40))));
    e.comments = std::iter::once(FITTED.to_string())
        .chain(
            fitted_declarations(curve, make, model, "Canon Faithful", &camera, 40, 2)
                .into_iter()
                .map(|(k, v)| format!("{k}: {v}")),
        )
        .collect();
    e.variant = (curve != DisplayCurve::Channels).then_some(curve);
    e
}

/// A table the match fitted before the header said anything but
/// that the match wrote it.
fn fitted_before(name: &str, camera: &str) -> Entry {
    let mut e = entry(name, Some(&fitted_title(name, camera, Some(40))));
    e.comments = lines(&["encoding: srgb", "primaries: srgb", FITTED]);
    e
}

/// Which fit wrote a table: what it declares; 1 for a fitted
/// table from before the key; nothing for anyone else's table, or
/// a declaration that is not a number.
#[test]
fn a_table_says_which_fit_wrote_it() {
    let now = fitted(
        "Canon EOS R6m2 Faithful",
        DisplayCurve::Agx,
        "Canon",
        "EOS R6m2",
    );
    assert_eq!(now.fit_version(), Some(2));
    assert_eq!(
        fitted_before("Canon EOS R6m2 Faithful", "Canon EOS R6m2").fit_version(),
        Some(1)
    );
    let mut film = entry("Portra", None);
    film.comments = lines(&["encoding: srgb", "fit: 2"]);
    assert_eq!(film.fit_version(), None);
    let mut odd = fitted_before("Canon EOS R6m2 Faithful", "Canon EOS R6m2");
    odd.comments.push("fit: two".into());
    assert_eq!(odd.fit_version(), None);
}

/// A custom-named look fitted on its own declared body shows its
/// own name, while a borrowed look still names the donor body.
#[test]
fn a_custom_named_fitted_look_shows_its_own_name() {
    let mut own = fitted(
        "fitted/Reggie's Portra",
        DisplayCurve::Channels,
        "Fujifilm",
        "X-H2",
    );
    // `write_look` puts `file_part(name)` in `TITLE`, not the folder.
    own.title = Some(fitted_title("Reggie's Portra", "Fujifilm X-H2", Some(40)));
    assert_eq!(own.label(), "Reggie's Portra");

    let mut borrowed = entry(
        "fitted/Reggie's Portra",
        Some(&fitted_title(
            "Reggie's Portra",
            "Fujifilm X-Pro2",
            Some(40),
        )),
    );
    borrowed.comments = std::iter::once(FITTED.to_string())
        .chain(
            fitted_declarations(
                DisplayCurve::Channels,
                "Fujifilm",
                "X-Pro1",
                "Astia",
                "Fujifilm X-Pro2",
                40,
                2,
            )
            .into_iter()
            .map(|(k, v)| format!("{k}: {v}")),
        )
        .collect();
    assert_eq!(
        borrowed.label(),
        "Reggie's Portra (fitted on Fujifilm X-Pro2, 40 frames)"
    );
}

/// A fitted look renamed since its fit shows its new name, not the
/// title the match wrote under the old one, whether fitted on its
/// own body or borrowed (whose body the picker's note then says);
/// a look never renamed reads as before, and a title the match did
/// not mark as its own is shown whatever it says.
#[test]
fn a_renamed_fitted_look_shows_its_new_name() {
    let r6 = |name: &str| fitted(name, DisplayCurve::Channels, "Canon", "EOS R6m2");
    let mut renamed = r6("Canon EOS R6m2 Faithful");
    renamed.name = "fitted/My Faithful".into();
    assert_eq!(renamed.label(), "My Faithful");
    let mut agx = fitted(
        "Canon EOS R6m2 Faithful",
        DisplayCurve::Agx,
        "Canon",
        "EOS R6m2",
    );
    agx.name = "My Faithful".into();
    assert_eq!(agx.label(), "My Faithful");
    // Never renamed: the name, as before.
    assert_eq!(
        r6("Canon EOS R6m2 Faithful").label(),
        "Canon EOS R6m2 Faithful"
    );

    // Borrowed: the whole title until renamed, then the name.
    let mut borrowed = fitted(
        "Canon EOS R5m2 Faithful",
        DisplayCurve::Channels,
        "Canon",
        "EOS R5m2",
    );
    borrowed.title = Some(fitted_title(
        "Canon EOS R5m2 Faithful",
        "Canon EOS R6m2",
        Some(40),
    ));
    borrowed.comments = std::iter::once(FITTED.to_string())
        .chain(
            fitted_declarations(
                DisplayCurve::Channels,
                "Canon",
                "EOS R5m2",
                "Canon Faithful",
                "Canon EOS R6m2",
                40,
                2,
            )
            .into_iter()
            .map(|(k, v)| format!("{k}: {v}")),
        )
        .collect();
    assert_eq!(
        borrowed.label(),
        "Canon EOS R5m2 Faithful (fitted on Canon EOS R6m2, 40 frames)"
    );
    borrowed.name = "R5 Faithful".into();
    assert_eq!(borrowed.label(), "R5 Faithful");
    assert_eq!(
        borrowed.fitted_note("Canon EOS R5m2").as_deref(),
        Some("fitted on Canon EOS R6m2")
    );

    // A title of the same shape in a table the match did not mark,
    // and any other title, are the table's own.
    let theirs = "Portra 400 (fitted on Canon EOS R6m2, 40 frames)";
    assert_eq!(entry("Portra", Some(theirs)).label(), theirs);
    let mut titled = r6("Canon EOS R6m2 Faithful");
    titled.title = Some("Kodak Portra".into());
    titled.name = "My Faithful".into();
    assert_eq!(titled.label(), "Kodak Portra");
}

/// The Look section's line over Refit: for the chosen look's table
/// under the picture's curve, when an earlier fit wrote it; never
/// for a table of the current fit or a later one, another curve's
/// table, or a table the match did not write.
#[test]
fn an_earlier_fits_table_is_called_stale_under_its_own_curve() {
    let name = "Canon EOS R6m2 Faithful";
    let agx = DisplayCurve::Agx;
    let old = fitted_before(name, "Canon EOS R6m2");
    let new = fitted(name, agx, "Canon", "EOS R6m2");
    let looks = vec![old.clone(), new.clone()];
    // The per-channel table is the old one, the AgX one the new.
    assert!(stale(&looks, name, DisplayCurve::Channels, 2).is_some());
    assert_eq!(stale(&looks, name, agx, 2), None);
    // A later build's tables are not stale to this one.
    assert_eq!(stale(&looks, name, agx, 1), None);
    // No table for the curve: the mismatch line speaks.
    assert_eq!(stale(&[new], name, DisplayCurve::Channels, 2), None);
    let mut film = entry("Portra", None);
    film.comments = lines(&["encoding: srgb"]);
    assert_eq!(stale(&[film], "Portra", DisplayCurve::Channels, 2), None);
}

/// The listing's reading of a file: a stem ending in a curve's
/// word is that look's variant only when its header declares the
/// curve, so a film preset called `Neon.agx` is a look of its own.
#[test]
fn a_variant_is_told_by_its_stem_and_its_header_together() {
    let info = |comments: &[&str]| lut::Info {
        title: None,
        size: 33,
        encoding: Encoding::default(),
        primaries: Primaries::default(),
        kind: Kind::Cube3d,
        comments: lines(comments),
    };
    let agx = entry_of(
        "R6 Faithful.agx",
        PathBuf::new(),
        info(&[FITTED, "display_curve: agx"]),
    );
    assert_eq!(
        (agx.name.as_str(), agx.variant),
        ("R6 Faithful", Some(DisplayCurve::Agx))
    );
    let neon = entry_of("Neon.agx", PathBuf::new(), info(&["made by hand"]));
    assert_eq!((neon.name.as_str(), neon.variant), ("Neon.agx", None));
    let wrong = entry_of(
        "R6 Faithful.agx",
        PathBuf::new(),
        info(&[FITTED, "display_curve: channels"]),
    );
    assert_eq!(wrong.variant, None);
    let own = entry_of("R6 Faithful", PathBuf::new(), info(&[FITTED]));
    assert_eq!((own.name.as_str(), own.variant), ("R6 Faithful", None));
    assert_eq!(
        variant_stem("R6 Faithful", DisplayCurve::Channels),
        "R6 Faithful"
    );
    assert_eq!(
        variant_stem("R6 Faithful", DisplayCurve::Agx),
        "R6 Faithful.agx"
    );
}

/// What a table may be applied under: the curve a fitted one
/// declares; per channel for one fitted before tables declared it,
/// which is what every one of those was fitted under; any for a
/// film preset or someone's `.cube`; the curve declared for a
/// table anyone declares one on, in any of the words the editor
/// shows; none for a curve this build has not got.
#[test]
fn a_table_is_made_for_the_curve_it_was_fitted_under() {
    use DisplayCurve::*;
    let agx = fitted("R6 Faithful", Agx, "Canon", "Canon EOS R6m2");
    assert_eq!(agx.made_for(), MadeFor::Curve(Agx));
    let old = fitted_before("R6 Faithful", "Canon EOS R6m2");
    assert_eq!(old.made_for(), MadeFor::Curve(Channels));
    let preset = entry("Slide Warm", Some("Slide Warm"));
    assert_eq!(preset.made_for(), MadeFor::Any);
    // A title in the match's shape does not make a table fitted:
    // the match's line does.
    let lookalike = entry("x", Some(&fitted_title("x", "Canon EOS R6m2", None)));
    assert_eq!(lookalike.made_for(), MadeFor::Any);
    let mut declared = entry("graded", None);
    for word in ["agx", "AgX", " AGX "] {
        declared.comments = lines(&[&format!("display_curve: {word}")]);
        assert_eq!(declared.made_for(), MadeFor::Curve(Agx), "{word}");
    }
    for word in ["channels", "per channel", "Per channel", "norm"] {
        declared.comments = lines(&[&format!("display_curve: {word}")]);
        assert_eq!(declared.made_for(), MadeFor::Curve(Channels), "{word}");
    }
    let mut future = entry("future", None);
    future.comments = lines(&[FITTED, "display_curve: aces2"]);
    assert_eq!(future.made_for(), MadeFor::Unknown("aces2".into()));
    for c in DisplayCurve::ALL {
        assert!(MadeFor::Any.applies(c));
        assert!(!future.made_for().applies(c));
        assert_eq!(agx.made_for().applies(c), c == Agx);
        assert_eq!(old.made_for().applies(c), c == Channels);
    }
}

/// The gate keeps a look whose table applies under the picture's
/// curve and drops one that does not, and leaves a general table
/// on under both.
#[test]
fn the_gate_drops_a_table_fitted_under_another_curve() {
    use DisplayCurve::*;
    let look = |comments: &[&str]| {
        let mut t = lut::Lut3d::identity(2);
        t.comments = lines(comments);
        Some(lut::Look::new(std::sync::Arc::new(t), 1.0).unwrap())
    };
    let under_agx = [FITTED, "display_curve: agx"];
    assert!(gate(look(&under_agx), Agx).is_some());
    assert!(gate(look(&under_agx), Channels).is_none());
    assert!(gate(look(&[FITTED]), Channels).is_some());
    assert!(gate(look(&[FITTED]), Agx).is_none());
    assert!(gate(look(&["Created by a grading application"]), Agx).is_some());
    assert!(gate(look(&[]), Channels).is_some());
    assert!(gate(None, Agx).is_none());
}

/// One look, a table per curve: the picture takes the one for its
/// curve, the look's own file being the per-channel one; with no
/// table for its curve the look is off, and a general table is on
/// under every curve.
#[test]
fn a_picture_takes_the_looks_table_for_its_curve() {
    use DisplayCurve::*;
    let looks = vec![
        fitted_before("R6 Faithful", "Canon EOS R6m2"),
        fitted("R6 Faithful", Agx, "Canon", "Canon EOS R6m2"),
        fitted_before("R5 Faithful", "Canon EOS R5m2"),
        entry("Slide Warm", None),
    ];
    assert_eq!(
        table_for(&looks, "R6 Faithful", Channels).unwrap().variant,
        None
    );
    assert_eq!(
        table_for(&looks, "R6 Faithful", Agx).unwrap().variant,
        Some(Agx)
    );
    assert!(table_for(&looks, "R5 Faithful", Channels).is_some());
    assert!(table_for(&looks, "R5 Faithful", Agx).is_none());
    assert!(table_for(&looks, "Slide Warm", Agx).is_some());
    assert_eq!(curves_of(&looks, "R6 Faithful"), [Channels, Agx]);
    assert_eq!(curves_of(&looks, "R5 Faithful"), [Channels]);
    assert!(curves_of(&looks, "Slide Warm").is_empty());
    // An AgX table alone is a look too, off under per channel.
    let only = vec![fitted("R7 Faithful", Agx, "Canon", "Canon EOS R7")];
    assert!(table_for(&only, "R7 Faithful", Channels).is_none());
    assert_eq!(curves_of(&only, "R7 Faithful"), [Agx]);
}

/// The header a fit writes reads back as the body, the curve and
/// the fitting body, with no title parsed. A table from before the
/// header names the body its title names only when its name starts
/// with it, so an old borrowed table is not put under its donor:
/// it goes under a known body its name starts with, else nowhere.
#[test]
fn a_fitted_tables_body_comes_from_its_header_then_its_name() {
    let tagged = fitted(
        "Canon EOS R6m2 Faithful",
        DisplayCurve::Agx,
        "Canon",
        "Canon EOS R6m2",
    );
    let mut retitled = tagged.clone();
    retitled.title = Some("My R6".into());
    assert_eq!(retitled.body(&[]).as_deref(), Some("Canon EOS R6m2"));
    assert_eq!(retitled.fitted_on(), Some("Canon EOS R6m2"));
    // Make and model as the raw names them, joined as the panel
    // joins them, the make not said twice.
    let mut split = tagged.clone();
    split.comments = lines(&[FITTED, "make: NIKON CORPORATION", "model: NIKON Z 6_3"]);
    assert_eq!(split.body(&[]).as_deref(), Some("NIKON Z 6_3"));
    split.comments = lines(&[FITTED, "make: FUJIFILM", "model: GFX100S II"]);
    assert_eq!(split.body(&[]).as_deref(), Some("FUJIFILM GFX100S II"));
    let old = fitted_before("Canon EOS R6 Mark II Faithful", "Canon EOS R6 Mark II");
    assert_eq!(old.body(&[]).as_deref(), Some("Canon EOS R6 Mark II"));
    // An old borrowed table: its title names the donor.
    let borrowed = fitted_before("Canon EOS R7 Faithful", "Canon EOS R6 Mark II");
    assert_eq!(borrowed.fitted_on(), Some("Canon EOS R6 Mark II"));
    assert_eq!(borrowed.body(&[]), None);
    let known = [
        "Canon EOS R6 Mark II".to_string(),
        "Canon EOS R7".to_string(),
    ];
    assert_eq!(borrowed.body(&known).as_deref(), Some("Canon EOS R7"));
    // A known body is a whole word of the name, not any prefix.
    let r5 = fitted_before("Canon EOS R5 Mark II Faithful", "Canon EOS R6 Mark II");
    let known = [
        "Canon EOS R5".to_string(),
        "Canon EOS R5 Mark II".to_string(),
    ];
    assert_eq!(r5.body(&known).as_deref(), Some("Canon EOS R5 Mark II"));
    // A known body whose name another body's starts with: the R6
    // is not the R6 Mark III, and an old borrow for the R6 Mark III
    // with no R6 Mark III known goes nowhere.
    let r6iii = fitted_before("Canon EOS R6 Mark III Faithful", "Canon EOS R6 Mark II");
    let known = [
        "Canon EOS R6".to_string(),
        "Canon EOS R6 Mark II".to_string(),
    ];
    assert_eq!(r6iii.body(&known), None);
    let known = [
        "Canon EOS R6".to_string(),
        "Canon EOS R6 Mark III".to_string(),
    ];
    assert_eq!(r6iii.body(&known).as_deref(), Some("Canon EOS R6 Mark III"));
    let r6 = fitted_before("Canon EOS R6 Faithful", "Canon EOS R5");
    assert_eq!(r6.body(&known).as_deref(), Some("Canon EOS R6"));
    let mut unreadable = fitted_before("odd", "x");
    unreadable.title = Some("odd".into());
    assert_eq!(unreadable.body(&known), None);
    assert_eq!(entry("Slide Warm", None).body(&known), None);
    // A borrowed table with a header is for the body it was
    // borrowed for, and says the body it was fitted on.
    let mut borrowed = fitted(
        "Canon EOS R5m2 Faithful",
        DisplayCurve::Agx,
        "Canon",
        "Canon EOS R5m2",
    );
    borrowed.comments.retain(|c| !c.starts_with("fitted_on"));
    borrowed.comments.push("fitted_on: Canon EOS R6m2".into());
    assert_eq!(borrowed.body(&[]).as_deref(), Some("Canon EOS R5m2"));
    assert_eq!(borrowed.fitted_on(), Some("Canon EOS R6m2"));
}

fn shape(rows: &[Row]) -> Vec<String> {
    rows.iter()
        .map(|r| match r {
            Row::Heading {
                label,
                count,
                folded,
                own,
                locked,
                depth,
                ..
            } => format!(
                "{}# {label} {count}{}{}{}",
                "  ".repeat(*depth),
                if *folded { " folded" } else { "" },
                if *own { " own" } else { "" },
                if *locked { " locked" } else { "" }
            ),
            Row::Look {
                name,
                curves,
                off,
                depth,
                ..
            } => format!(
                "{}{name}{}{}",
                "  ".repeat(*depth),
                if curves.is_empty() {
                    String::new()
                } else {
                    format!(" [{curves}]")
                },
                if *off { " off" } else { "" }
            ),
        })
        .collect()
}

fn listing<'a>(
    chosen: &'a str,
    camera: &'a str,
    curve: DisplayCurve,
    open: &'a BTreeMap<String, bool>,
) -> Listing<'a> {
    Listing {
        chosen,
        camera,
        curve,
        open,
    }
}

/// The list by body, one row a look: the open frame's first,
/// marked and open; the others folded with their counts; the
/// general looks in their own group; a look with no table for the
/// picture's curve off in its group, with the curves it has.
#[test]
fn the_list_groups_by_body_with_the_frames_own_first() {
    use DisplayCurve::*;
    let looks = vec![
        fitted("Canon EOS R5m2 Faithful", Agx, "Canon", "Canon EOS R5m2"),
        fitted_before("Canon EOS R6m2 Faithful", "Canon EOS R6m2"),
        fitted("Canon EOS R6m2 Faithful", Agx, "Canon", "Canon EOS R6m2"),
        fitted_before("Canon EOS R6m2 Standard", "Canon EOS R6m2"),
        fitted("FUJIFILM GFX100S II Reala", Agx, "FUJIFILM", "GFX100S II"),
        entry("Slide Warm", None),
    ];
    let none = BTreeMap::new();
    let listed = grouped(&looks, listing("none", "Canon EOS R6m2", Agx, &none));
    assert_eq!(
        shape(&listed),
        [
            "none",
            "# Canon EOS R6m2 2 own",
            "  Canon EOS R6m2 Faithful [per channel · AgX]",
            "  Canon EOS R6m2 Standard [per channel] off",
            "# Canon EOS R5m2 1 folded",
            "# FUJIFILM GFX100S II 1 folded",
            "# General 1",
            "  Slide Warm",
        ]
    );
    // Under per channel the old fit is the one that applies.
    let listed = grouped(&looks, listing("none", "Canon EOS R6m2", Channels, &none));
    assert_eq!(shape(&listed)[3], "  Canon EOS R6m2 Standard [per channel]");
    // A group opened or folded stays so; the group holding the
    // chosen look is open whatever it was set to, and says it is.
    let open: BTreeMap<String, bool> = [
        ("Canon EOS R5m2".to_string(), true),
        (GENERAL.to_string(), false),
        ("FUJIFILM GFX100S II".to_string(), false),
    ]
    .into();
    let listed = grouped(
        &looks,
        listing("FUJIFILM GFX100S II Reala", "Canon EOS R6m2", Agx, &open),
    );
    assert_eq!(
        shape(&listed)[4..],
        [
            "# Canon EOS R5m2 1",
            "  Canon EOS R5m2 Faithful [AgX]",
            "# FUJIFILM GFX100S II 1 locked",
            "  FUJIFILM GFX100S II Reala [AgX]",
            "# General 1 folded",
        ]
    );
    // The R5's group, opened on an R6 frame, is still open on an
    // R5 frame, and is the own group there.
    let listed = grouped(&looks, listing("none", "Canon EOS R5m2", Agx, &open));
    assert_eq!(shape(&listed)[1], "# Canon EOS R5m2 1 own");
    // And the frame's own group folded by the user stays folded.
    let folded: BTreeMap<String, bool> = [("Canon EOS R6m2".to_string(), false)].into();
    let listed = grouped(&looks, listing("none", "Canon EOS R6m2", Agx, &folded));
    assert_eq!(shape(&listed)[1], "# Canon EOS R6m2 2 folded own");
    // No frame open: every body folded, none marked.
    let listed = grouped(&looks, listing("none", "", Agx, &none));
    assert_eq!(
        shape(&listed),
        [
            "none",
            "# Canon EOS R5m2 1 folded",
            "# Canon EOS R6m2 2 folded",
            "# FUJIFILM GFX100S II 1 folded",
            "# General 1",
            "  Slide Warm",
        ]
    );
    // A body with no table of its own: no group for it, the rest
    // as they were.
    let listed = grouped(&looks, listing("none", "Sony ILCE-7M4", Agx, &none));
    assert_eq!(shape(&listed)[1], "# Canon EOS R5m2 1 folded");
    // And a chosen look the directory has not got is last.
    let listed = grouped(&looks, listing("Gone", "Canon EOS R6m2", Agx, &none));
    assert_eq!(shape(&listed).last().unwrap(), "Gone");
}

/// The store as it is in use: old tables, two of them borrowed from
/// another body. On the borrower's frame its table is in its own
/// group; on the donor's it is not counted as the donor's, and
/// with nothing naming its body it goes with the general looks.
#[test]
fn an_old_borrowed_table_is_not_put_under_its_donor() {
    let looks = vec![
        fitted_before("Canon EOS R6 Mark II Faithful", "Canon EOS R6 Mark II"),
        fitted_before("Canon EOS R7 Faithful", "Canon EOS R6 Mark II"),
        fitted_before("Canon EOS R8 Faithful", "Canon EOS R6 Mark II"),
    ];
    let none = BTreeMap::new();
    let on_r7 = grouped(
        &looks,
        listing("none", "Canon EOS R7", DisplayCurve::Channels, &none),
    );
    assert_eq!(
        shape(&on_r7),
        [
            "none",
            "# Canon EOS R7 1 own",
            "  Canon EOS R7 Faithful [per channel]",
            "# Canon EOS R6 Mark II 1 folded",
            "# General 1",
            "  Canon EOS R8 Faithful [per channel]",
        ]
    );
    let on_r6 = grouped(
        &looks,
        listing(
            "none",
            "Canon EOS R6 Mark II",
            DisplayCurve::Channels,
            &none,
        ),
    );
    assert_eq!(shape(&on_r6)[1], "# Canon EOS R6 Mark II 1 own");
    assert_eq!(shape(&on_r6)[3], "# General 2");
}

/// With nothing fitted the list is the plain one it always was.
#[test]
fn with_no_fitted_table_the_list_has_no_headings() {
    let looks = vec![
        entry("slide-warm", Some("Slide Warm")),
        entry("faded", None),
    ];
    let open = BTreeMap::new();
    let listed = grouped(
        &looks,
        listing("none", "Canon EOS R6m2", DisplayCurve::Agx, &open),
    );
    assert_eq!(shape(&listed), ["none", "slide-warm", "faded"]);
}

/// The Look section's line when the chosen look has no table for
/// the picture's curve: what it has, and a refit offered for a
/// fitted look only.
#[test]
fn a_mismatch_says_what_the_look_has() {
    use DisplayCurve::*;
    let mut declared = entry("graded", None);
    declared.comments = lines(&["display_curve: channels"]);
    let mut by_hand = entry("by hand", None);
    by_hand.comments = lines(&["display_curve: per channel"]);
    let looks = vec![
        fitted_before("R6 Faithful", "Canon EOS R6m2"),
        fitted_before("R5 Faithful", "Canon EOS R5m2"),
        fitted("R5 Faithful", Agx, "Canon", "Canon EOS R5m2"),
        entry("Slide Warm", None),
        declared,
        by_hand,
    ];
    let (text, refit) = mismatch(&looks, "R6 Faithful", Agx).unwrap();
    assert!(text.starts_with("No table fitted under AgX"), "{text}");
    assert!(text.ends_with("fitted under per channel."), "{text}");
    assert!(refit);
    assert_eq!(mismatch(&looks, "R6 Faithful", Channels), None);
    assert_eq!(mismatch(&looks, "R5 Faithful", Agx), None);
    assert_eq!(mismatch(&looks, "R5 Faithful", Channels), None);
    assert_eq!(mismatch(&looks, "Slide Warm", Agx), None);
    assert_eq!(mismatch(&looks, "none", Agx), None);
    let (text, refit) = mismatch(&looks, "graded", Agx).unwrap();
    assert_eq!(
        text,
        "Made for per channel, so it is off for this picture under AgX."
    );
    assert!(!refit);
    let (text, _) = mismatch(&looks, "by hand", Agx).unwrap();
    assert!(text.starts_with("Made for per channel"), "{text}");
}

/// The picker lists None first, then the directory, with the
/// table's own name where it has one.
#[test]
fn the_picker_lists_none_first_then_the_directory() {
    let looks = vec![
        entry("slide-warm", Some("Slide Warm")),
        entry("faded", None),
    ];
    let listed = rows(&looks, "none");
    assert_eq!(
        listed,
        vec![
            ("none".to_string(), "None".to_string()),
            ("slide-warm".to_string(), "Slide Warm".to_string()),
            ("faded".to_string(), "faded".to_string()),
        ]
    );
    assert!(warning(&looks, "none").is_empty());
    assert!(warning(&looks, "faded").is_empty());
}

/// A look the edit names and the directory has not got is still a
/// row, still the chosen one, and says so: the panel says what
/// the edit says, and a sidecar or a preset from another machine
/// is how that happens.
#[test]
fn a_look_that_is_not_there_is_listed_and_warned_about() {
    let looks = vec![entry("faded", None)];
    let listed = rows(&looks, "Kodachrome-ish");
    assert_eq!(listed.len(), 3);
    assert_eq!(
        listed[2],
        (
            "Kodachrome-ish".to_string(),
            "Kodachrome-ish (missing)".to_string()
        )
    );
    let warning = warning(&looks, "Kodachrome-ish");
    assert!(warning.contains("not in the look directory"), "{warning}");
    // An empty directory is not an error, only an empty list.
    assert_eq!(rows(&[], "none").len(), 1);
}

/// A fitted look names the body it came from in its title, shows
/// its own name when that says it already, and the picker says
/// "fitted on" only for a frame from another body.
#[test]
fn a_fitted_look_says_its_body_on_another_bodys_frame() {
    let own = entry(
        "Canon EOS R6m2 Faithful",
        Some(&fitted_title(
            "Canon EOS R6m2 Faithful",
            "Canon EOS R6m2",
            Some(40),
        )),
    );
    assert_eq!(own.label(), "Canon EOS R6m2 Faithful");
    assert_eq!(own.fitted_on(), Some("Canon EOS R6m2"));
    assert_eq!(
        parse_fitted(own.title.as_deref().unwrap()),
        Some(("Canon EOS R6m2", Some(40)))
    );
    assert_eq!(own.fitted_note("Canon EOS R6m2"), None);
    assert_eq!(
        own.fitted_note("Canon EOS R5m2").as_deref(),
        Some("fitted on Canon EOS R6m2")
    );
    // A borrowed look's row is its whole title, which names the
    // body already: no note under it saying so again.
    let borrowed = entry(
        "Canon EOS R5m2 Faithful",
        Some(&fitted_title(
            "Canon EOS R5m2 Faithful",
            "Canon EOS R6m2",
            Some(40),
        )),
    );
    assert_eq!(
        borrowed.label(),
        "Canon EOS R5m2 Faithful (fitted on Canon EOS R6m2, 40 frames)"
    );
    assert_eq!(borrowed.fitted_note("Canon EOS R5m2"), None);
    // A title from before the frame count still reads.
    assert_eq!(
        parse_fitted("X Faithful (fitted on Canon EOS R6m2)"),
        Some(("Canon EOS R6m2", None))
    );
    // A body with a comma in its name is not taken for a count.
    assert_eq!(
        parse_fitted("X (fitted on Odd, Cam)"),
        Some(("Odd, Cam", None))
    );
    // A look with no body in its title says nothing anywhere.
    let plain = entry("slide-warm", Some("Slide Warm"));
    assert_eq!(plain.fitted_note("Canon EOS R6m2"), None);
    assert_eq!(entry("faded", None).fitted_note("X"), None);
    assert_eq!(fitted_on("Something (fitted on )"), None);
}

#[test]
fn a_choice_reads_and_writes_as_a_name() {
    assert_eq!(LutChoice::default(), LutChoice::None);
    assert_eq!(LutChoice::None.name(), "none");
    assert_eq!(LutChoice::from_name(""), LutChoice::None);
    assert_eq!(LutChoice::from_name("None"), LutChoice::None);
    assert_eq!(
        LutChoice::from_name(" Slide Warm "),
        LutChoice::Named("Slide Warm".into())
    );
    let json = serde_json::to_string(&LutChoice::Named("Slide Warm".into())).unwrap();
    assert_eq!(json, "\"Slide Warm\"");
    let back: LutChoice = serde_json::from_str(&json).unwrap();
    assert_eq!(back, LutChoice::Named("Slide Warm".into()));
}

/// The default is no look at a full strength, so choosing one from
/// the panel shows it whole, and a sidecar written before the
/// section existed reads as the default.
#[test]
fn the_section_defaults_to_no_look_at_full_strength() {
    let look = LookLut::default();
    assert!(look.lut.is_none());
    assert_eq!(look.strength, 1.0);
    assert!(look.is_off());
    assert!(
        look.look_under(&crate::testing::Unasked, DisplayCurve::Channels)
            .is_none()
    );
    let from_nothing: LookLut = serde_json::from_str("{}").unwrap();
    assert_eq!(from_nothing, LookLut::default());
    // And half of the section written out reads with the rest at
    // its default.
    let half: LookLut = serde_json::from_str("{\"strength\": 0.5}").unwrap();
    assert_eq!(half.strength, 0.5);
    assert!(half.lut.is_none());
}

/// The section arrived with a default, so no schema bump: a
/// sidecar written before it reads unchanged and says no look.
#[test]
fn a_sidecar_without_the_section_reads_as_no_look() {
    let old = r#"{"version": 3, "light": {"exposure": 0.5}}"#;
    let edit = crate::Edit::from_json(old).unwrap();
    assert_eq!(edit.look_lut, LookLut::default());
    assert_eq!(edit.light.exposure, 0.5);
    // A version 1 sidecar, migrated, likewise.
    let ancient = r#"{"light": {"exposure": 0.5}}"#;
    assert_eq!(
        crate::Edit::from_json(ancient).unwrap().look_lut,
        LookLut::default()
    );
}

#[test]
fn the_section_round_trips_in_a_sidecar_under_the_key_look() {
    let edit = crate::Edit {
        look_lut: LookLut {
            enabled: true,
            lut: LutChoice::Named("Slide Warm".into()),
            strength: 0.6,
        },
        ..crate::Edit::default()
    };
    let json = edit.to_json();
    assert!(json.contains("\"look\""), "{json}");
    assert!(json.contains("\"Slide Warm\""), "{json}");
    let back = crate::Edit::from_json(&json).unwrap();
    assert_eq!(back.look_lut, edit.look_lut);
}

/// The switch: off, the look does nothing and keeps its table and
/// strength, through a sidecar too; on, it is not written, so an
/// edit from before it writes the bytes it always wrote.
#[test]
fn switched_off_a_look_does_nothing_and_keeps_its_values() {
    let mut look = LookLut {
        enabled: true,
        lut: LutChoice::Named("Slide".into()),
        strength: 0.6,
    };
    assert_eq!(look.acting(), Some("Slide"));
    assert!(!look.is_off());
    let json = serde_json::to_string(&look).unwrap();
    assert!(!json.contains("enabled"), "{json}");
    assert_eq!(serde_json::from_str::<LookLut>(&json).unwrap(), look);
    look.enabled = false;
    assert_eq!(look.acting(), None);
    assert!(look.is_off());
    assert!(
        look.look_under(&crate::testing::Unasked, DisplayCurve::Channels)
            .is_none(),
        "no table is asked for"
    );
    let json = serde_json::to_string(&look).unwrap();
    assert!(json.contains("\"enabled\":false"), "{json}");
    assert_eq!(serde_json::from_str::<LookLut>(&json).unwrap(), look);
    assert!(look.rename("Slide", "Print"), "a rename reaches it off");
}

/// A film preset is a look and a strength, so a preset carries the
/// section, and carries it without being asked.
#[test]
fn a_preset_carries_the_look() {
    use crate::preset::Section;
    assert!(Section::Look.by_default());
    let from = crate::Edit {
        look_lut: LookLut {
            enabled: true,
            lut: LutChoice::Named("Slide Warm".into()),
            strength: 0.4,
        },
        ..crate::Edit::default()
    };
    let mut onto = crate::Edit::default();
    onto.light.exposure = 1.0;
    Section::Look.copy(&from, &mut onto);
    assert_eq!(onto.look_lut, from.look_lut);
    // And nothing else came with it.
    assert_eq!(onto.light.exposure, 1.0);
    assert!(!Section::Look.same(&from, &crate::Edit::default()));
}

/// A name for a look is a file's name on every system: each refusal
/// says why, and a name all of them take is taken.
#[test]
fn a_look_name_is_a_file_name_on_every_system() {
    let refused = |n: &str| name_refusal(n).unwrap_or_else(|| panic!("{n:?} taken"));
    assert_eq!(refused(""), "A look needs a name.");
    assert!(refused("None").contains("no look"));
    assert!(refused("a/b").contains("on any system"));
    assert!(refused("a:b").contains("Windows or macOS"));
    for c in ['\\', '*', '?', '"', '<', '>', '|'] {
        assert!(refused(&format!("a{c}b")).ends_with("on Windows."), "{c}");
    }
    assert!(refused("a\tb").contains("control character"));
    for c in ['\u{200B}', '\u{200E}', '\u{FEFF}', '\u{AD}', '\u{2066}'] {
        assert!(refused(&format!("Ne{c}on")).contains("invisible"), "{c:?}");
    }
    assert!(refused(".hidden").contains("hidden file"));
    assert!(refused("Neon.").contains("end in a dot"));
    assert!(refused("A..B").contains("two dots"));
    for device in [
        "CON", "nul", "Com1", "LPT9", "aux.film", "COM¹", "lpt³", "CONIN$", "conout$",
    ] {
        assert!(refused(device).contains("device"), "{device}");
    }
    assert!(refused("Neon.agx").contains("AgX table of a look called \"Neon\""));
    assert!(refused("Neon.channels").contains("per channel table"));
    assert!(refused(&"x".repeat(NAME_BYTES + 1)).contains("too long"));
    for fine in [
        "Neon Film",
        "Canon EOS R6 Mark II Faithful",
        "Kodak 400 (warm)",
        "COM0",
        "Console",
        "Neon.v2",
        "Été",
        &"x".repeat(NAME_BYTES),
    ] {
        assert_eq!(name_refusal(fine), None, "{fine}");
        assert!(is_a_name(fine), "{fine}");
    }
}

#[test]
fn a_label_prefers_the_tables_own_name() {
    let mut entry = Entry {
        name: "slide-warm".into(),
        variant: None,
        path: PathBuf::new(),
        title: Some("Slide Warm".into()),
        size: 33,
        kind: Kind::Cube3d,
        encoding: Encoding::default(),
        primaries: Primaries::default(),
        comments: Vec::new(),
        place: Place::Own,
    };
    assert_eq!(entry.label(), "Slide Warm");
    assert_eq!(entry.described(), "3D .cube, 33 nodes");
    entry.title = None;
    assert_eq!(entry.label(), "slide-warm");
    // A table that is not the usual sRGB says so.
    entry.encoding = Encoding::Linear;
    assert_eq!(entry.described(), "3D .cube, 33 nodes, linear in sRGB");
}

/// A look's name may hold folders under the directory, never
/// anything that reaches out of it; the rename sheet still takes a
/// bare name only, a look being renamed in its own folder.
#[test]
fn a_name_may_hold_folders_and_nothing_that_climbs_out() {
    for fine in ["Film/Kodak/Portra 400", "Cobalt Canon R5II/Clear", "Top"] {
        assert!(is_a_name(fine), "{fine}");
    }
    for bad in [
        "",
        "/etc/passwd",
        "../x",
        "Film/../../x",
        "Film//x",
        "Film/./x",
        "Film/",
        "Film\\x",
        "a..b",
    ] {
        assert!(!is_a_name(bad), "{bad}");
    }
    assert!(name_refusal("Film/Portra").is_some());
    assert_eq!(file_part("Film/Kodak/Portra"), "Portra");
    assert_eq!(folder_part("Film/Kodak/Portra"), Some("Film/Kodak"));
    assert_eq!(folder_part("Portra"), None);
    assert_eq!(beside("Film/Kodak/Portra", "Gold"), "Film/Kodak/Gold");
    assert_eq!(beside("Portra", "Gold"), "Gold");
    assert_eq!(entry("Film/slide-warm", None).label(), "slide-warm");
    assert_eq!(entry("Film/slide-warm", Some("Slide")).label(), "Slide");
}

/// A variant is one of a look in the same folder; a file that is
/// nothing but a curve's word is no variant of anything, at the top
/// or in a folder, and neither is a folder's name with a dot in it.
#[test]
fn a_variant_in_a_folder_is_its_looks() {
    let made = |stem: &str| {
        let info = lut::Info {
            title: None,
            size: 2,
            encoding: Encoding::default(),
            primaries: Primaries::default(),
            kind: Kind::Cube3d,
            comments: vec!["display_curve: agx".into()],
        };
        let e = entry_of(stem, PathBuf::new(), info);
        (e.name, e.variant)
    };
    let agx = Some(DisplayCurve::Agx);
    assert_eq!(made("Film/Neon.agx"), ("Film/Neon".into(), agx));
    assert_eq!(made("Film v1.2/Neon.agx"), ("Film v1.2/Neon".into(), agx));
    assert_eq!(made("Film.agx/Neon"), ("Film.agx/Neon".into(), None));
    assert_eq!(made("Film/.agx"), ("Film/.agx".into(), None));
    assert_eq!(made(".agx"), (".agx".into(), None));
}

/// A row costs its own look's tables, not the directory's: five
/// thousand looks at one level are listed in well under a second,
/// in a debug build too.
#[test]
fn a_long_list_is_one_pass() {
    let looks: Vec<Entry> = (0..5_000)
        .map(|i| entry(&format!("Look {i:05}"), None))
        .collect();
    let open = BTreeMap::new();
    let t = std::time::Instant::now();
    let rows = grouped(&looks, listing("none", "", DisplayCurve::Channels, &open));
    assert_eq!(rows.len(), 5_001);
    assert!(t.elapsed() < std::time::Duration::from_secs(2));
}

/// The general looks as the directory's folders hold them: each
/// folder a heading over its own, folded until opened, the folders
/// before the looks of their level; a folder holding the chosen
/// look is open, and every folder over it.
#[test]
fn the_general_looks_follow_the_directorys_folders() {
    use DisplayCurve::*;
    let looks = vec![
        entry("Film/Kodak/Portra", None),
        entry("Film/Kodak/Gold", None),
        entry("Film/Velvia", None),
        entry("Top", None),
    ];
    let none = BTreeMap::new();
    let listed = grouped(&looks, listing("none", "", Channels, &none));
    assert_eq!(shape(&listed), ["none", "# Film 3 folded", "Top"]);
    let open = BTreeMap::from([(folder_key("Film"), true)]);
    let listed = grouped(&looks, listing("none", "", Channels, &open));
    assert_eq!(
        shape(&listed),
        [
            "none",
            "# Film 3",
            "  # Kodak 2 folded",
            "  Film/Velvia",
            "Top"
        ]
    );
    let listed = grouped(&looks, listing("Film/Kodak/Gold", "", Channels, &none));
    assert_eq!(
        shape(&listed),
        [
            "none",
            "# Film 3 locked",
            "  # Kodak 2 locked",
            "    Film/Kodak/Portra",
            "    Film/Kodak/Gold",
            "  Film/Velvia",
            "Top"
        ]
    );
    // A folder's key is its path: Kodak is "/Film/Kodak".
    let heading_keys: Vec<String> = listed
        .iter()
        .filter_map(|r| match r {
            Row::Heading { key, .. } => Some(key.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(heading_keys, ["/Film", "/Film/Kodak"]);
    // Beside a fitted body's group, the folders are under General.
    let mut with_fitted = looks.clone();
    with_fitted.push(fitted(
        "Canon EOS R6m2 Faithful",
        Agx,
        "Canon",
        "Canon EOS R6m2",
    ));
    let listed = grouped(&with_fitted, listing("none", "Canon EOS R6m2", Agx, &none));
    let shown = shape(&listed);
    let general = shown.iter().position(|r| r == "# General 4").unwrap();
    assert_eq!(&shown[general + 1..], ["  # Film 3 folded", "  Top"]);
}
