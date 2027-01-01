use super::*;
use crate::FilterState;
use crate::filter::Facet;

fn kept(text: &str, stars: u8) -> Saved {
    Saved {
        text: text.into(),
        stars,
        ..Saved::default()
    }
}

/// Saved filters are kept to their file and read back; a second save
/// under a name takes the first's place; a filter is found by what it
/// asks, whatever order its values were picked in.
#[test]
fn saved_filters_round_trip_and_are_found_by_what_they_ask() {
    let dir = crate::testing::scratch_dir("filter-presets");
    let file = dir.join(FILE);
    let mut store = Store::load(Some(file.clone()));
    assert!(store.list.is_empty(), "no file, none saved");
    let a = store.add("Harbor", kept("harbor", 0));
    let b = store.add("Rated", kept("", 3));
    assert_ne!(a, b);
    assert_eq!(
        store.add("Harbor", kept("harbor boats", 0)),
        a,
        "same name, same place"
    );
    let read = Store::load(Some(file.clone()));
    assert_eq!(read.list.len(), 2);
    assert_eq!(read.get(&a).unwrap().filter.text, "harbor boats");
    let mut two = Saved::default();
    two.facets
        .insert("camera".into(), vec!["A".into(), "B".into()]);
    let c = store.add("Two", two);
    let mut other_order = Saved::default();
    other_order
        .facets
        .insert("camera".into(), vec!["B".into(), "A".into()]);
    assert_eq!(store.matching(&other_order).map(|p| p.id.clone()), Some(c));
    store.remove(&b);
    assert!(Store::load(Some(file)).get(&b).is_none());
    crate::testing::remove_dir_retry(&dir);
}

/// Each editor writes through a file of its own: another's, half
/// written beside the filters, is left alone, and nothing else is left.
#[test]
fn the_filters_are_written_through_a_file_of_this_process_alone() {
    let dir = crate::testing::scratch_dir("filter-presets-partial");
    let file = dir.join(FILE);
    let other = dir.join("filter-presets.json.partial");
    std::fs::write(&other, "another editor's, half written").unwrap();
    let mut store = Store::load(Some(file.clone()));
    store.add("Harbor", kept("harbor", 0));
    assert_eq!(Store::load(Some(file)).list, store.list);
    assert_eq!(
        std::fs::read_to_string(&other).unwrap(),
        "another editor's, half written"
    );
    let left: Vec<_> = std::fs::read_dir(&dir)
        .unwrap()
        .map(|e| e.unwrap().file_name())
        .collect();
    assert_eq!(left.len(), 2, "{left:?}");
    crate::testing::remove_dir_retry(&dir);
}

/// A write a full disk cuts short leaves the filters kept before it.
#[test]
fn a_failed_write_leaves_the_last_filters() {
    let dir = crate::testing::scratch_dir("filter-presets-fails");
    let file = dir.join(FILE);
    let mut store = Store::load(Some(file.clone()));
    store.add("Harbor", kept("harbor", 0));
    let was = store.list.clone();
    greycard_edit::fail_next_write(true);
    store.add("Meadow", kept("meadow", 0));
    assert!(!greycard_edit::fail_next_write(false), "it was tried");
    assert_eq!(Store::load(Some(file)).list, was);
    assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);
    crate::testing::remove_dir_retry(&dir);
}

/// A file that will not parse is left as it is on loading, and copied
/// aside, over an older copy, before the first save writes over it;
/// the saves after that copy nothing again.
#[test]
fn an_unparsable_file_is_kept_aside_before_the_first_write() {
    let dir = crate::testing::scratch_dir("filter-presets-bad");
    let (file, aside) = (dir.join(FILE), dir.join("filter-presets.json.bad"));
    std::fs::write(&aside, "older").unwrap();
    std::fs::write(&file, "[{ not json").unwrap();
    let mut store = Store::load(Some(file.clone()));
    assert!(store.list.is_empty());
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "[{ not json");
    assert_eq!(std::fs::read_to_string(&aside).unwrap(), "older");
    store.add("Harbor", kept("harbor", 0));
    assert_eq!(std::fs::read_to_string(&aside).unwrap(), "[{ not json");
    assert_eq!(Store::load(Some(file.clone())).list.len(), 1);
    store.add("Rated", kept("", 3));
    assert_eq!(std::fs::read_to_string(&aside).unwrap(), "[{ not json");
    // A file that reads keeps no copy.
    std::fs::remove_file(&aside).unwrap();
    Store::load(Some(file)).add("Dusk", kept("dusk", 0));
    assert!(!aside.exists());
    crate::testing::remove_dir_retry(&dir);
}

/// A file that will not read as text, not UTF-8, is kept aside before
/// the first write as one that will not parse is.
#[test]
fn an_unreadable_file_is_kept_aside_before_the_first_write() {
    let dir = crate::testing::scratch_dir("filter-presets-unread");
    let (file, aside) = (dir.join(FILE), dir.join("filter-presets.json.bad"));
    let bytes = [b'[', 0xff, 0xfe, b']'];
    std::fs::write(&file, bytes).unwrap();
    let mut store = Store::load(Some(file.clone()));
    assert!(store.list.is_empty());
    store.add("Harbor", kept("harbor", 0));
    assert_eq!(std::fs::read(&aside).unwrap(), bytes);
    assert_eq!(Store::load(Some(file)).list.len(), 1);
    crate::testing::remove_dir_retry(&dir);
}

/// A file that cannot be opened at all is never written over: it cannot
/// be copied aside either, so the save keeps the list in memory alone.
#[cfg(unix)]
#[test]
fn a_file_that_cannot_be_opened_is_not_written_over() {
    use std::os::unix::fs::PermissionsExt;
    let dir = crate::testing::scratch_dir("filter-presets-shut");
    let file = dir.join(FILE);
    std::fs::write(&file, "[]").unwrap();
    std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o000)).unwrap();
    // A user who reads every file anyway (root) proves nothing here.
    if std::fs::read(&file).is_ok() {
        crate::testing::remove_dir_retry(&dir);
        return;
    }
    let mut store = Store::load(Some(file.clone()));
    store.add("Harbor", kept("harbor", 0));
    std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o644)).unwrap();
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "[]");
    assert_eq!(store.list.len(), 1, "kept in memory");
    crate::testing::remove_dir_retry(&dir);
}

/// The dropdown names the filter on show: No filter with none, the
/// saved filter's name when the filter is exactly it, Custom filter
/// otherwise; Save and the smart collection are offered with a filter
/// set, Delete only over a saved one. Picking one puts it on the bar.
#[test]
fn the_dropdown_names_the_filter_and_picks_a_saved_one() {
    let app = crate::testing::window(3);
    let (state, _worker) = crate::testing::state_for(&app, crate::testing::folder(3));
    let presets = app.global::<FilterPresetState>();
    let actions = |app: &App| -> Vec<String> {
        use slint::Model;
        app.global::<FilterPresetState>()
            .get_actions()
            .iter()
            .map(|a| a.key.to_string())
            .collect()
    };
    show(&state.borrow(), &app);
    assert_eq!(presets.get_label(), tr!("No filter"));
    assert_eq!(presets.get_current(), NONE);
    assert!(!presets.get_can_save());
    assert!(actions(&app).is_empty());
    // Two stars or more: no saved filter is it.
    app.global::<FilterState>().invoke_star_picked(2);
    let stars = state.borrow().views.filter.stars.count();
    assert_eq!(presets.get_label(), tr!("Custom filter"));
    assert_eq!(presets.get_current(), "");
    assert_eq!(actions(&app), ["save", "smart"]);
    // Saved, it names itself, and Delete is offered.
    let id = {
        let mut st = state.borrow_mut();
        let filter = Saved::of(&st.views.filter);
        saved(&mut st, &app, "Two up", filter);
        st.views.filter_saved.list[0].id.clone()
    };
    assert_eq!(presets.get_label(), "Two up");
    assert_eq!(presets.get_current(), id.as_str());
    assert_eq!(actions(&app), ["save", "smart", "delete"]);
    // Off, then picked again from the dropdown.
    presets.invoke_picked(NONE.into());
    assert!(state.borrow().views.filter.is_empty());
    assert_eq!(presets.get_label(), tr!("No filter"));
    presets.invoke_picked(id.as_str().into());
    assert_eq!(
        state.borrow().views.filter.stars.count(),
        stars,
        "two stars or more"
    );
    assert_eq!(presets.get_label(), "Two up");
    assert!(state.borrow().views.filter.chosen(Facet::Camera).is_empty());
}

/// Save current filter... asks a name on the collection sheet and keeps
/// it as a saved filter, no smart collection made; Delete asks, and
/// takes it off.
#[test]
fn save_asks_a_name_and_delete_asks_first() {
    let app = crate::testing::window(3);
    let (state, _worker) = crate::testing::state_for(&app, crate::testing::folder(3));
    let presets = app.global::<FilterPresetState>();
    app.global::<FilterState>().invoke_star_picked(3);
    presets.invoke_action("save".into());
    assert!(app.get_collection_sheet_open());
    assert!(app.get_collection_sheet_asks_name());
    app.set_collection_sheet_name("Three".into());
    app.invoke_collection_sheet_done();
    assert!(!app.get_collection_sheet_open());
    {
        let st = state.borrow();
        assert_eq!(st.views.filter_saved.list.len(), 1);
        assert!(st.views.collections.smart.is_empty(), "no smart collection");
    }
    assert_eq!(presets.get_label(), "Three");
    presets.invoke_action("delete".into());
    assert!(app.get_collection_sheet_open());
    assert!(!app.get_collection_sheet_asks_name());
    app.invoke_collection_sheet_done();
    assert!(state.borrow().views.filter_saved.list.is_empty());
    assert_eq!(presets.get_label(), tr!("Custom filter"));
}

/// A saved filter's name is another's, case and spaces aside: the sheet
/// says so as it is typed, greys Save, and Return or Save keep it up
/// with nothing saved; a free name clears it. Another sheet the same
/// card asks is never told so.
#[test]
fn a_saved_filters_name_taken_is_refused() {
    let app = crate::testing::window(3);
    let (state, _worker) = crate::testing::state_for(&app, crate::testing::folder(3));
    let presets = app.global::<FilterPresetState>();
    {
        let mut st = state.borrow_mut();
        let filter = kept("", 2);
        saved(&mut st, &app, "test", filter);
        assert!(st.views.filter_saved.taken(" Test "));
        assert!(!st.views.filter_saved.taken("tests"));
        assert!(!st.views.filter_saved.taken(""));
    }
    app.global::<FilterState>().invoke_star_picked(3);
    presets.invoke_action("save".into());
    assert_eq!(app.get_collection_sheet_error(), "");
    app.set_collection_sheet_name("Test".into());
    app.invoke_collection_sheet_edited("Test".into());
    assert_eq!(
        app.get_collection_sheet_error(),
        tr!("Name is already in use by a saved filter.")
    );
    app.invoke_collection_sheet_done();
    assert!(app.get_collection_sheet_open(), "kept up");
    assert_eq!(
        state.borrow().views.filter_saved.list.len(),
        1,
        "nothing saved"
    );
    app.set_collection_sheet_name("Three up".into());
    app.invoke_collection_sheet_edited("Three up".into());
    assert_eq!(app.get_collection_sheet_error(), "");
    app.invoke_collection_sheet_done();
    assert!(!app.get_collection_sheet_open());
    assert_eq!(state.borrow().views.filter_saved.list.len(), 2);
    // A collection's name is not a saved filter's to refuse.
    app.invoke_collection_new();
    app.invoke_collection_sheet_edited("test".into());
    assert_eq!(app.get_collection_sheet_error(), "");
}
