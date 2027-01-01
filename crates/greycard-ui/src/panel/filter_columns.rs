//! The Library filter's Metadata columns: which facets the
//! columns show, and each column's values with their counts. They set
//! the one filter the rest of the window has; nothing here keeps a
//! filter of its own.

use std::collections::BTreeMap;
use std::rc::Rc;

use slint::{ComponentHandle, Model, ModelRc, SharedString, VecModel};

use crate::filter::{self, Facet};
use crate::{App, FacetChip, FacetRow, FilterState, Shared, State, tr};

/// The columns a new window shows, left to right.
pub(crate) const FIRST: [Facet; 4] = [Facet::Date, Facet::Camera, Facet::Lens, Facet::Keyword];

/// The most columns the bar takes.
pub(crate) const MOST: usize = 6;

/// The columns kept in the settings, by facet field: a field this
/// build does not know is passed over, and none known is the first
/// four.
pub(crate) fn columns_from(fields: &[String]) -> Vec<Facet> {
    let mut columns: Vec<Facet> = fields
        .iter()
        .filter_map(|f| Facet::from_field(f))
        .take(MOST)
        .collect();
    if columns.is_empty() {
        columns = FIRST.to_vec();
    }
    columns
}

/// A column's values: All first (its key empty, on while nothing in
/// the column is), then each value with its count, from the facet's
/// row of chips for a facet that has them, or the folder's values for
/// ISO and the focal length, a value on while the range holds it.
pub(crate) fn column(st: &State, facet: Facet, rows: &[FacetRow], total: usize) -> FacetRow {
    let code = filter::facet_slot(facet) as i32;
    let mut chips: Vec<FacetChip> = Vec::new();
    let tree = facet == Facet::Date;
    if tree {
        chips.extend(date_chips(st));
    } else if filter::ranged(facet).is_some() {
        chips.extend(ranged_chips(st, facet));
    } else if let Some(row) = rows.iter().find(|r| r.code == code) {
        chips.extend(row.chips.iter());
    }
    // A pick or a value held out that no frame left holds is still
    // shown, at 0, since a click on it is how it is undone.
    if tree || filter::ranged(facet).is_some() {
        let chosen = st.views.filter.chosen(facet);
        let held_out = st.views.filter.held_out(facet);
        let mut added = false;
        for value in chosen.iter().chain(held_out) {
            if !chips.iter().any(|c| c.key.as_str() == value.as_str()) {
                let text = if tree {
                    match value.len() {
                        7 => month_name(value),
                        10 => day_words(value),
                        _ => value.clone(),
                    }
                } else {
                    filter::facet_chip_text(facet, value)
                };
                chips.push(FacetChip {
                    text: text.into(),
                    key: value.as_str().into(),
                    count: 0,
                    on: chosen.contains(value),
                    out: held_out.contains(value),
                    ..Default::default()
                });
                added = true;
            }
        }
        if added && filter::ranged(facet).is_some() {
            chips.sort_by(|a, b| {
                let ka = a.key.as_str().parse::<f64>().unwrap_or(f64::INFINITY);
                let kb = b.key.as_str().parse::<f64>().unwrap_or(f64::INFINITY);
                ka.total_cmp(&kb)
            });
        }
    }
    let any = chips.iter().any(|c| c.on || c.out);
    chips.insert(
        0,
        FacetChip {
            // A Metadata column's first row: every value of the column
            text: tr!("All").into(),
            key: SharedString::new(),
            count: total as i32,
            on: !any,
            ..Default::default()
        },
    );
    FacetRow {
        name: crate::i18n::text(filter::facet_caption(facet)).into(),
        code,
        chips: ModelRc::new(VecModel::from(chips)),
        tree,
        inert: false,
    }
}

/// A year's months, each with its count and its days' counts.
type Months<'a> = BTreeMap<&'a str, (usize, Vec<(&'a str, usize)>)>;

/// The Date column's rows: each year, and under a year shown open its
/// months, and under a month shown open its days, each with its count
/// and on while it is picked. Newest first, as Lightroom lists them. A
/// year or a month with a pick under it is shown open, so the pick is
/// in sight.
fn date_chips(st: &State) -> Vec<FacetChip> {
    let counts = crate::library::narrowed_values(st, Facet::Date);
    if counts.is_empty() {
        return Vec::new();
    }
    let chosen = st.views.filter.chosen(Facet::Date);
    let held_out = st.views.filter.held_out(Facet::Date);
    let open = |key: &str| {
        st.views.date_open.contains(key)
            || chosen
                .iter()
                .chain(held_out)
                .any(|c| c.len() > key.len() && c.starts_with(key))
    };
    // Year, then month, then day, each with its count.
    let mut tree: BTreeMap<&str, (usize, Months)> = BTreeMap::new();
    for c in &counts {
        let day = c.value.as_str();
        let (Some(year), Some(month)) = (day.get(..4), day.get(..7)) else {
            continue;
        };
        if day.len() < 10 {
            continue;
        }
        let y = tree.entry(year).or_default();
        y.0 += c.count;
        let m = y.1.entry(month).or_default();
        m.0 += c.count;
        m.1.push((day, c.count));
    }
    let row = |key: &str, text: String, count: usize, depth: i32, expandable: bool| FacetChip {
        text: text.into(),
        key: key.into(),
        count: count as i32,
        on: chosen.iter().any(|c| c == key),
        out: held_out.iter().any(|c| c == key),
        depth,
        expandable,
        expanded: expandable && open(key),
    };
    let mut chips = Vec::new();
    for (year, (n, months)) in tree.iter().rev() {
        chips.push(row(year, (*year).to_string(), *n, 0, true));
        if !open(year) {
            continue;
        }
        for (month, (n, days)) in months.iter().rev() {
            chips.push(row(month, month_name(month), *n, 1, true));
            if !open(month) {
                continue;
            }
            let mut days = days.clone();
            days.sort_unstable_by(|a, b| b.0.cmp(a.0));
            for (day, n) in days {
                chips.push(row(day, day_words(day), n, 2, false));
            }
        }
    }
    chips
}

/// "April" for "2026-04".
fn month_name(month: &str) -> String {
    let n: usize = month.get(5..7).and_then(|m| m.parse().ok()).unwrap_or(0);
    match n {
        1 => tr!("January"),
        2 => tr!("February"),
        3 => tr!("March"),
        4 => tr!("April"),
        5 => tr!("May"),
        6 => tr!("June"),
        7 => tr!("July"),
        8 => tr!("August"),
        9 => tr!("September"),
        10 => tr!("October"),
        11 => tr!("November"),
        12 => tr!("December"),
        _ => month.to_string(),
    }
}

/// "25 · Saturday" for "2026-04-25".
fn day_words(day: &str) -> String {
    use chrono::Datelike;
    let Ok(date) = chrono::NaiveDate::parse_from_str(day, "%Y-%m-%d") else {
        return day.to_string();
    };
    let weekday = match date.weekday() {
        chrono::Weekday::Mon => tr!("Monday"),
        chrono::Weekday::Tue => tr!("Tuesday"),
        chrono::Weekday::Wed => tr!("Wednesday"),
        chrono::Weekday::Thu => tr!("Thursday"),
        chrono::Weekday::Fri => tr!("Friday"),
        chrono::Weekday::Sat => tr!("Saturday"),
        chrono::Weekday::Sun => tr!("Sunday"),
    };
    // The Date column's day row: the day of the month, and its weekday
    tr!("{day} · {weekday}", day = date.day(), weekday = weekday)
}

/// A ranged facet's values as a column lists them, in order, each on
/// while the filter's range on the field holds it.
fn ranged_chips(st: &State, facet: Facet) -> Vec<FacetChip> {
    let Some(field) = filter::ranged(facet) else {
        return Vec::new();
    };
    let counts = crate::library::narrowed_values(st, facet);
    if counts.is_empty() {
        return Vec::new();
    }
    let mut sorted: Vec<(f64, &greycard_library::FacetCount)> = counts
        .iter()
        .filter_map(|c| c.value.parse::<f64>().ok().map(|v| (v, c)))
        .collect();
    sorted.sort_by(|a, b| a.0.total_cmp(&b.0));
    let numbers: Vec<f64> = sorted.iter().map(|(v, _)| *v).collect();
    let (low, high, on) = filter::range_ends(&st.views.filter.text, field, &numbers);
    let chosen = st.views.filter.chosen(facet);
    let held_out = st.views.filter.held_out(facet);
    sorted
        .iter()
        .enumerate()
        .map(|(i, (_, c))| FacetChip {
            text: filter::facet_chip_text(facet, &c.label).into(),
            key: c.value.as_str().into(),
            count: c.count as i32,
            on: (on && (low..=high).contains(&i)) || chosen.contains(&c.value),
            out: held_out.contains(&c.value),
            ..Default::default()
        })
        .collect()
}

/// The text after a click on value `key` of a ranged facet's column:
/// that value alone, or with Shift the range stretched to take it in;
/// the value already alone, a plain click takes the range off.
pub(crate) fn ranged_click(st: &State, facet: Facet, key: &str, shift: bool) -> String {
    let text = &st.views.filter.text;
    let chips = ranged_chips(st, facet);
    let Some(at) = chips.iter().position(|c| c.key == key) else {
        return text.clone();
    };
    let on: Vec<usize> = (chips.iter().enumerate())
        .filter(|(_, c)| c.on)
        .map(|(i, _)| i)
        .collect();
    if shift && let (Some(&first), Some(&last)) = (on.first(), on.last()) {
        let (low, high) = (first.min(at), last.max(at));
        return filter::with_span(text, facet, &chips[low].key, &chips[high].key);
    }
    if on == [at] {
        return filter::without_range(text, facet);
    }
    filter::with_span(text, facet, key, key)
}

/// Whether the filter asks anything of the Attribute section's parts:
/// the stars, a flag or a label.
fn attribute_in_force(f: &filter::Filter) -> bool {
    f.stars != filter::Stars::default()
        || !f.flags.is_empty()
        || !f.not_flags.is_empty()
        || !f.labels.is_empty()
        || !f.not_labels.is_empty()
        // The Type menu, which shares the File type chips.
        || !f.kind_choice().is_empty()
}

/// Whether it asks anything of a facet the Metadata columns hold: any
/// facet, or a range typed or set.
fn metadata_in_force(st: &State) -> bool {
    let f = &st.views.filter;
    let facets = Facet::ALL
        .iter()
        .any(|x| !f.chosen(*x).is_empty() || !f.held_out(*x).is_empty());
    facets
        || filter::RANGED
            .iter()
            .any(|(_, field)| filter::range_ends(&f.text, *field, &[]).2)
}

/// The columns counted as the Metadata section comes on screen; with
/// the state borrowed (a dialog's loop inside a callback that holds
/// it), on the next turn.
fn metadata_came(weak: slint::Weak<App>, state: Rc<Shared>) {
    let Some(app) = weak.upgrade() else { return };
    let Ok(st) = state.try_borrow() else {
        slint::Timer::single_shot(std::time::Duration::ZERO, move || {
            metadata_came(weak, state)
        });
        return;
    };
    if shown(&app) {
        crate::panel::cull::show_filter(&st, &app);
    }
}

#[cfg(test)]
thread_local! {
    /// How many times the Metadata columns were counted, for the tests.
    pub(crate) static COLUMN_PASSES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Whether the Metadata section is open in Library's toolbar, in the
/// set the view shows (the grid's, or the Loupe's and Compare's).
pub(crate) fn shown(app: &App) -> bool {
    app.get_filter_metadata_shown()
}

/// The columns on the window: their rows, and the facets a column's
/// menu offers.
pub(crate) fn show(st: &State, app: &App, rows: &[FacetRow], total: usize) {
    #[cfg(test)]
    COLUMN_PASSES.with(|n| n.set(n.get() + 1));
    if (st.views.filter_columns.iter()).any(|f| crate::library::NARROWED.contains(f)) {
        crate::library::want_narrowed(st, Some(app));
    }
    let columns: Vec<FacetRow> = (st.views.filter_columns.iter())
        .map(|f| column(st, *f, rows, total))
        .collect();
    let store = app.global::<FilterState>();
    keep_columns_in_place(store.get_columns(), |m| store.set_columns(m), columns);
    let kinds: Vec<FacetRow> = Facet::ALL
        .iter()
        .map(|f| FacetRow {
            name: crate::i18n::text(filter::facet_caption(*f)).into(),
            code: filter::facet_slot(*f) as i32,
            chips: ModelRc::default(),
            tree: false,
            inert: false,
        })
        .collect();
    keep(store.get_facet_kinds(), |m| store.set_facet_kinds(m), kinds);
}

/// The columns of the facets the index counts shown again with the
/// narrowed counts just landed, the keyword's and the kind's left as
/// they are: theirs are counted in hand, and nothing here has changed
/// them. The note under the tabs too, which says nothing of the EXIF
/// until the folder's first counts are in.
pub(crate) fn show_narrowed(st: &State, app: &App) {
    let store = app.global::<FilterState>();
    let now = store.get_columns();
    if now.row_count() != st.views.filter_columns.len() {
        return;
    }
    let total = store.get_total().max(0) as usize;
    let rows = crate::library::narrowed_rows(st);
    let columns: Vec<FacetRow> = (st.views.filter_columns.iter().enumerate())
        .filter_map(|(i, f)| {
            if crate::library::NARROWED.contains(f) {
                Some(column(st, *f, &rows, total))
            } else {
                now.row_data(i)
            }
        })
        .collect();
    keep_columns_in_place(now, |m| store.set_columns(m), columns);
    // With no EXIF rows, whether the keyword or the kind has one says
    // whether the folder has nothing to count.
    // Theirs as last shown, where that still stands: counted again only
    // where it does not.
    let in_hand = || match st.views.narrowed.borrow().in_hand_rows() {
        Some(any) => any,
        None => crate::library::facet_rows(st).iter().any(|r| !r.inert),
    };
    let any = rows.iter().any(|r| !r.inert) || crate::library::narrowed_waiting(st) || in_hand();
    let note = crate::library::facet_note(st, any);
    store.set_facet_note(note.into());
}

/// Which sections ask something, and the saved filters' dropdown:
/// said whether or not the columns are up.
pub(crate) fn show_in_force(st: &State, app: &App) {
    let store = app.global::<FilterState>();
    store.set_text_in_force(!st.views.filter.text.trim().is_empty());
    store.set_attribute_in_force(attribute_in_force(&st.views.filter));
    store.set_metadata_in_force(metadata_in_force(st));
    crate::panel::filter_presets::show(st, app);
}

/// The columns shown again as the filter stands: after a nested row is
/// opened or shut, which changes no count.
fn reshow(st: &State, app: &App) {
    let rows = crate::library::facet_rows(st);
    show(
        st,
        app,
        &rows,
        app.global::<FilterState>().get_total().max(0) as usize,
    );
    show_in_force(st, app);
}

/// `rows` into the window's list `now` in place where it is one this
/// put there, so a column scrolled down stays where it was as a pass
/// over the folder counts again.
fn keep<T: Clone + PartialEq + 'static>(
    now: ModelRc<T>,
    set: impl FnOnce(ModelRc<T>),
    rows: Vec<T>,
) {
    match now.as_any().downcast_ref::<VecModel<T>>() {
        Some(model) if model.row_count() == rows.len() => {
            for (i, row) in rows.into_iter().enumerate() {
                if model.row_data(i).as_ref() != Some(&row) {
                    model.set_row_data(i, row);
                }
            }
        }
        _ => set(ModelRc::new(VecModel::from(rows))),
    }
}

/// [`keep`] for the columns, one level down: a column that is the same
/// column has its values updated in its own model rather than a new
/// one, since a row's model is compared by identity and a new one at
/// every word of an index pass would make the column's list again,
/// its scroll and the value under the pointer lost.
fn keep_columns_in_place(
    now: ModelRc<FacetRow>,
    set: impl FnOnce(ModelRc<FacetRow>),
    rows: Vec<FacetRow>,
) {
    match now.as_any().downcast_ref::<VecModel<FacetRow>>() {
        Some(model) if model.row_count() == rows.len() => {
            for (i, row) in rows.into_iter().enumerate() {
                let Some(old) = model.row_data(i) else {
                    continue;
                };
                if (&old.name, old.code, old.tree) == (&row.name, row.code, row.tree) {
                    let chips: Vec<FacetChip> = row.chips.iter().collect();
                    keep(
                        old.chips.clone(),
                        |m| {
                            model.set_row_data(
                                i,
                                FacetRow {
                                    chips: m,
                                    ..old.clone()
                                },
                            )
                        },
                        chips,
                    );
                } else {
                    model.set_row_data(i, row);
                }
            }
        }
        _ => set(ModelRc::new(VecModel::from(rows))),
    }
}

/// Which of the sections, Text, Attribute, and Metadata, the names kept
/// in the settings open. A name we do not know, a later build's, is
/// passed over; none is all shut.
pub(crate) fn tabs_from(kept: &[String]) -> (bool, bool, bool) {
    (
        kept.iter().any(|t| t == "text"),
        kept.iter().any(|t| t == "attribute"),
        kept.iter().any(|t| t == "metadata"),
    )
}

/// The names kept in the settings for the sections open, in the
/// toggles' order, so the same sections read back the same whichever
/// was opened first.
fn tabs_named(text: bool, attribute: bool, metadata: bool) -> Vec<String> {
    [
        (text, "text"),
        (attribute, "attribute"),
        (metadata, "metadata"),
    ]
    .into_iter()
    .filter(|(open, _)| *open)
    .map(|(_, name)| name.to_string())
    .collect()
}

/// Both sets of sections open on the window, by the names kept: the
/// grid's and the one-picture views'.
fn tabs_open(app: &App) -> (Vec<String>, Vec<String>) {
    let grid = tabs_named(
        app.get_filter_text_open(),
        app.get_filter_attribute_open(),
        app.get_filter_metadata_open(),
    );
    let loupe = tabs_named(
        app.get_loupe_text_open(),
        app.get_loupe_attribute_open(),
        app.get_loupe_metadata_open(),
    );
    (grid, loupe)
}

/// Both sets kept in the settings.
fn keep_tabs(st: &State, app: &App) {
    let (grid, loupe) = tabs_open(app);
    crate::panel::prefs::keep(st, |s| {
        s.filter_tabs = grid;
        s.filter_tabs_loupe = loupe;
    });
}

/// Both sets put on the window from the settings, at the start. A file
/// from before the one-picture views had their own has them all shut.
pub(crate) fn show_tabs(app: &App, kept: &crate::settings::Settings) {
    let (text, attribute, metadata) = tabs_from(&kept.filter_tabs);
    app.set_filter_text_open(text);
    app.set_filter_attribute_open(attribute);
    app.set_filter_metadata_open(metadata);
    let (text, attribute, metadata) = tabs_from(&kept.filter_tabs_loupe);
    app.set_loupe_text_open(text);
    app.set_loupe_attribute_open(attribute);
    app.set_loupe_metadata_open(metadata);
}

/// The columns kept as they now are.
fn keep_columns(st: &State) {
    let fields: Vec<String> = (st.views.filter_columns.iter())
        .map(|f| f.field().to_string())
        .collect();
    let fields = if st.views.filter_columns == FIRST {
        Vec::new()
    } else {
        fields
    };
    crate::panel::prefs::keep(st, |s| s.filter_columns = fields);
}

pub(crate) fn install(app: &App, state: &Rc<Shared>) {
    // A nested row (the Date's year or month) opened or shut.
    {
        let (state, weak) = (state.clone(), app.as_weak());
        app.global::<FilterState>()
            .on_value_expanded(move |_code, key| {
                let Some(app) = weak.upgrade() else { return };
                let mut st = state.borrow_mut();
                let key = key.to_string();
                if !st.views.date_open.remove(&key) {
                    st.views.date_open.insert(key);
                }
                reshow(&st, &app);
            });
    }
    {
        let (state, weak) = (state.clone(), app.as_weak());
        app.on_filter_tabs_changed(move || {
            let Some(app) = weak.upgrade() else { return };
            let Ok(st) = state.try_borrow() else { return };
            keep_tabs(&st, &app);
        });
    }
    // The Metadata section came on screen: its toggle, a view whose set
    // has it open (into or out of the grid), or Library's bar back. Its
    // columns are counted here alone; shut, we skip their counts, which
    // are index queries.
    {
        let (state, weak) = (state.clone(), app.as_weak());
        app.on_filter_metadata_came(move || metadata_came(weak.clone(), state.clone()));
    }
    {
        let (state, weak) = (state.clone(), app.as_weak());
        app.global::<FilterState>()
            .on_column_chosen(move |place, code| {
                let Some(app) = weak.upgrade() else { return };
                let Some(&facet) = Facet::ALL.get(code.max(0) as usize) else {
                    return;
                };
                {
                    let mut st = state.borrow_mut();
                    let Some(slot) = st.views.filter_columns.get_mut(place.max(0) as usize) else {
                        return;
                    };
                    *slot = facet;
                    keep_columns(&st);
                }
                crate::panel::cull::show_filter(&state.borrow(), &app);
            });
    }
    {
        let (state, weak) = (state.clone(), app.as_weak());
        app.global::<FilterState>().on_column_removed(move |place| {
            let Some(app) = weak.upgrade() else { return };
            {
                let mut st = state.borrow_mut();
                let place = place.max(0) as usize;
                if st.views.filter_columns.len() <= 1 || place >= st.views.filter_columns.len() {
                    return;
                }
                st.views.filter_columns.remove(place);
                keep_columns(&st);
            }
            crate::panel::cull::show_filter(&state.borrow(), &app);
        });
    }
    {
        let (state, weak) = (state.clone(), app.as_weak());
        app.global::<FilterState>().on_column_added(move || {
            let Some(app) = weak.upgrade() else { return };
            {
                let mut st = state.borrow_mut();
                if st.views.filter_columns.len() >= MOST {
                    return;
                }
                // The first facet no column shows yet, else the first.
                let next = (Facet::ALL.iter().copied())
                    .find(|f| !st.views.filter_columns.contains(f))
                    .unwrap_or(Facet::ALL[0]);
                st.views.filter_columns.push(next);
                keep_columns(&st);
            }
            crate::panel::cull::show_filter(&state.borrow(), &app);
        });
    }
    // A column's value: a chip facet's ticked or held out as its chip
    // was, a range's picked; All, the column's facet cleared.
    {
        let (state, weak) = (state.clone(), app.as_weak());
        app.global::<FilterState>()
            .on_value_clicked(move |code, key, ctrl, shift, alt| {
                let Some(app) = weak.upgrade() else { return };
                let Some(&facet) = Facet::ALL.get(code.max(0) as usize) else {
                    return;
                };
                if alt && !key.is_empty() {
                    state.borrow_mut().views.filter.exclude_facet(facet, &key);
                    crate::panel::cull::apply_filter(&state, &app);
                    return;
                }
                if filter::ranged(facet).is_some() {
                    if key.is_empty() {
                        let text = {
                            let mut st = state.borrow_mut();
                            filter::clear_part(&mut st.views.filter, "facet", code.max(0) as usize);
                            filter::without_range(&st.views.filter.text, facet)
                        };
                        crate::panel::cull::set_filter_text(&state, &app, text, true);
                        return;
                    }
                    if ctrl {
                        // Ctrl (Cmd on a Mac) picks values that are not side by
                        // side, which a range cannot hold: a range on show is
                        // first turned into the picks it covers.
                        let text = {
                            let mut st = state.borrow_mut();
                            let chips = ranged_chips(&st, facet);
                            let active_keys: Vec<String> = chips
                                .iter()
                                .filter(|c| c.on)
                                .map(|c| c.key.to_string())
                                .collect();
                            let cleared = filter::without_range(&st.views.filter.text, facet);
                            if cleared != st.views.filter.text {
                                for k in active_keys {
                                    if !st.views.filter.chosen(facet).contains(&k) {
                                        st.views.filter.toggle_facet(facet, &k);
                                    }
                                }
                            }
                            st.views.filter.toggle_facet(facet, &key);
                            cleared
                        };
                        crate::panel::cull::set_filter_text(&state, &app, text, true);
                        return;
                    }
                    let text = {
                        let mut st = state.borrow_mut();
                        let next = ranged_click(&st, facet, &key, shift);
                        filter::clear_part(&mut st.views.filter, "facet", code.max(0) as usize);
                        next
                    };
                    crate::panel::cull::set_filter_text(&state, &app, text, true);
                    return;
                }
                {
                    let mut st = state.borrow_mut();
                    if key.is_empty() {
                        filter::clear_part(&mut st.views.filter, "facet", code.max(0) as usize);
                    } else if shift {
                        // Shift+click picks the run of rows to it, among the
                        // rows at its level (a Date's days, or its months).
                        let depth_of = |c: &FacetChip| c.depth;
                        let col: Vec<FacetChip> = app
                            .global::<FilterState>()
                            .get_columns()
                            .iter()
                            .find(|c| c.code == code)
                            .map(|c| c.chips.iter().filter(|ch| !ch.key.is_empty()).collect())
                            .unwrap_or_default();
                        let depth = col.iter().find(|c| c.key == key).map(depth_of).unwrap_or(0);
                        let col_keys: Vec<(String, bool)> = col
                            .iter()
                            .filter(|c| c.depth == depth)
                            .map(|ch| (ch.key.to_string(), ch.on))
                            .collect();
                        if let Some(at) = col_keys.iter().position(|(k, _)| k == key.as_str()) {
                            let first = col_keys.iter().position(|(_, on)| *on).unwrap_or(at);
                            let last = col_keys.iter().rposition(|(_, on)| *on).unwrap_or(at);
                            let (low, high) = (first.min(at), last.max(at));
                            for (k, _) in &col_keys[low..=high] {
                                if !st.views.filter.chosen(facet).contains(k) {
                                    st.views.filter.toggle_facet(facet, k);
                                }
                            }
                        } else {
                            st.views.filter.toggle_facet(facet, &key);
                        }
                    } else if ctrl {
                        // Ctrl/Cmd+click adds the value to the picks, or
                        // takes it off.
                        st.views.filter.toggle_facet(facet, &key);
                    } else {
                        // A plain click picks the value alone; on it alone
                        // already, the column goes back to All.
                        let alone = st.views.filter.chosen(facet) == [key.to_string()];
                        filter::clear_part(&mut st.views.filter, "facet", code.max(0) as usize);
                        if !alone {
                            st.views.filter.toggle_facet(facet, &key);
                        }
                    }
                }
                crate::panel::cull::apply_filter(&state, &app);
            });
    }
}

#[cfg(test)]
mod tests;
