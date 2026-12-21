//! The saved filters, kept in `filter-presets.json` beside the
//! settings and apart from the smart collections: a smart collection
//! is a place as well as a filter, and a filter kept to put back on
//! anywhere has no place. Both bars name the filter on show, through
//! `FilterPresetState`: a saved one's name, "No filter", or "Custom
//! filter".

use std::path::{Path, PathBuf};
use std::rc::Rc;

use slint::{ComponentHandle, ModelRc, VecModel};

use crate::filter::{Saved, SavedBar};
use crate::{App, FilterPresetState, FilterState, MenuOption, Shared, State, tr};

/// The file the saved filters are kept in, beside the settings.
pub(crate) const FILE: &str = "filter-presets.json";

/// The option key of "No filter".
const NONE: &str = "none";

/// A filter kept under a name.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub(crate) struct Preset {
    pub(crate) id: String,
    pub(crate) name: String,
    pub(crate) filter: Saved,
}

/// The saved filters, in the order they were saved, and the file they
/// are kept in (none in a test, or a run that writes nothing).
#[derive(Default)]
pub(crate) struct Store {
    pub(crate) list: Vec<Preset>,
    file: Option<PathBuf>,
    /// The file would not read or would not parse: it is copied aside
    /// before the first write over it, so a typo in it, or a file of
    /// another encoding, is never lost to an empty list.
    unread: bool,
}

impl Store {
    /// The filters kept in `file`. No file is none saved; one that will
    /// not read or will not parse is said in the log and left as it is,
    /// and the list starts empty without writing over it until a filter
    /// is saved. It is copied aside as `.json.bad` then, as the
    /// settings' is, before the write.
    pub(crate) fn load(file: Option<PathBuf>) -> Store {
        let mut unread = false;
        let list = file
            .as_deref()
            .and_then(|f| match std::fs::read_to_string(f) {
                Ok(text) => match serde_json::from_str::<Vec<Preset>>(&text) {
                    Ok(list) => Some(list),
                    Err(e) => {
                        tracing::warn!("saved filters {}: {e}", f.display());
                        unread = true;
                        None
                    }
                },
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
                Err(e) => {
                    tracing::warn!("saved filters {}: {e}", f.display());
                    unread = true;
                    None
                }
            })
            .unwrap_or_default();
        Store { list, file, unread }
    }

    /// Kept to the file, through a file beside it renamed over the old
    /// one, so a crash mid-write leaves the last list whole. A file that
    /// would not read or parse is copied aside first, over an older
    /// copy; one that cannot be is not written over.
    fn save(&mut self) {
        let Some(file) = &self.file else { return };
        if self.unread {
            let aside = file.with_extension("json.bad");
            match std::fs::copy(file, &aside) {
                Ok(_) => tracing::warn!(
                    "saved filters {}: kept as {} before the first write",
                    file.display(),
                    aside.display()
                ),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => {
                    tracing::warn!(
                        "saved filters {}: not kept as {}: {e}; not written",
                        file.display(),
                        aside.display()
                    );
                    return;
                }
            }
            self.unread = false;
        }
        let text = match serde_json::to_string_pretty(&self.list) {
            Ok(t) => t,
            Err(e) => {
                tracing::warn!("saved filters not written: {e}");
                return;
            }
        };
        let partial = file.with_extension("json.partial");
        let written = file
            .parent()
            .map_or(Ok(()), std::fs::create_dir_all)
            .and_then(|()| std::fs::write(&partial, text))
            .and_then(|()| std::fs::rename(&partial, file));
        if let Err(e) = written {
            tracing::warn!("saved filters not written to {}: {e}", file.display());
        }
    }

    /// `filter` kept under `name`, and its id. A saved filter of that
    /// name, as `taken` compares names, is replaced in its place, so
    /// saving again under a name updates it.
    pub(crate) fn add(&mut self, name: &str, filter: Saved) -> String {
        let trimmed = name.trim();
        let needle = trimmed.to_lowercase();
        if let Some(p) = self
            .list
            .iter_mut()
            .find(|p| p.name.trim().to_lowercase() == needle)
        {
            p.name = trimmed.to_string();
            p.filter = filter;
            let id = p.id.clone();
            self.save();
            return id;
        }
        let mut n = self.list.len() + 1;
        while self.list.iter().any(|p| p.id == format!("f{n}")) {
            n += 1;
        }
        let id = format!("f{n}");
        self.list.push(Preset {
            id: id.clone(),
            name: trimmed.to_string(),
            filter,
        });
        self.save();
        id
    }

    /// Saved filter `id` taken off the list.
    pub(crate) fn remove(&mut self, id: &str) {
        let before = self.list.len();
        self.list.retain(|p| p.id != id);
        if self.list.len() != before {
            self.save();
        }
    }

    /// Whether a saved filter has `name` already, its case and the
    /// spaces about it aside: "Test " is "test".
    pub(crate) fn taken(&self, name: &str) -> bool {
        let name = name.trim().to_lowercase();
        !name.is_empty()
            && self
                .list
                .iter()
                .any(|p| p.name.trim().to_lowercase() == name)
    }

    pub(crate) fn get(&self, id: &str) -> Option<&Preset> {
        self.list.iter().find(|p| p.id == id)
    }

    /// The saved filter that is exactly `filter`, compared as both read
    /// back with their values in order, so the order a facet's values
    /// were picked in is no difference.
    pub(crate) fn matching(&self, filter: &Saved) -> Option<&Preset> {
        let on_show = normal(filter);
        self.list.iter().find(|p| normal(&p.filter) == on_show)
    }
}

/// `filter` read back as the bar would have it, each list of values in
/// order.
fn normal(filter: &Saved) -> Saved {
    let mut s = Saved::of(&filter.filter());
    for values in s.facets.values_mut().chain(s.not_facets.values_mut()) {
        values.sort();
    }
    s.flags.sort_by_key(|f| format!("{f:?}"));
    s.not_flags.sort_by_key(|f| format!("{f:?}"));
    s.labels.sort_by_key(|l| format!("{l:?}"));
    s.not_labels.sort_by_key(|l| format!("{l:?}"));
    s
}

/// The saved filters' file beside the settings at `settings`.
pub(crate) fn path_beside(settings: &Path) -> PathBuf {
    settings.with_file_name(FILE)
}

/// The dropdown and the Save button as the filter on show has them.
pub(crate) fn show(st: &State, app: &App) {
    let store = &st.views.filter_saved;
    let on_show = Saved::of(&st.views.filter);
    let empty = st.views.filter.is_empty();
    let matched = (!empty).then(|| store.matching(&on_show)).flatten();
    let mut options = vec![MenuOption {
        key: NONE.into(),
        // The saved filters' dropdown: the filter off
        label: tr!("No filter").into(),
        head: false,
    }];
    options.extend(store.list.iter().map(|p| MenuOption {
        key: p.id.as_str().into(),
        label: p.name.as_str().into(),
        head: false,
    }));
    let (current, label) = match (empty, matched) {
        (true, _) => (NONE.to_string(), tr!("No filter")),
        (false, Some(p)) => (p.id.clone(), p.name.clone()),
        // The saved filters' dropdown: a filter set that no saved one is
        (false, None) => (String::new(), tr!("Custom filter")),
    };
    let mut actions = Vec::new();
    if !empty {
        actions.push(MenuOption {
            key: "save".into(),
            label: tr!("Save current filter...").into(),
            head: false,
        });
        if !matches!(
            st.views.view,
            crate::roots::View::Collection { .. } | crate::roots::View::Queue
        ) {
            actions.push(MenuOption {
                key: "smart".into(),
                label: tr!("Save as smart collection...").into(),
                head: false,
            });
        }
    }
    if let Some(p) = matched {
        actions.push(MenuOption {
            key: "delete".into(),
            label: tr!("Delete {}...", p.name).into(),
            head: false,
        });
    }
    let state = app.global::<FilterPresetState>();
    state.set_options(ModelRc::new(VecModel::from(options)));
    state.set_current(current.into());
    state.set_label(label.into());
    state.set_actions(ModelRc::new(VecModel::from(actions)));
    state.set_can_save(!empty);
}

/// Saved filter `id` put on the bar, or the filter taken off for
/// "No filter".
fn picked(state: &Rc<Shared>, app: &App, id: &str) {
    if id == NONE {
        app.global::<FilterState>().invoke_cleared();
        return;
    }
    {
        let mut st = state.borrow_mut();
        let Some(filter) = st.views.filter_saved.get(id).map(|p| {
            tracing::info!("saved filter {} put on", p.name);
            p.filter.opened()
        }) else {
            return;
        };
        st.views.filter = filter;
        app.global::<FilterState>()
            .set_text(st.views.filter.text.as_str().into());
    }
    crate::panel::cull::apply_filter(state, app);
}

/// A name asked for the filter on show, to keep it under.
fn ask_save(st: &mut State, app: &App) {
    if st.views.filter.is_empty() {
        return;
    }
    let filter = Saved::of(&st.views.filter);
    crate::panel::collections::ask_filter_name(st, app, filter);
}

/// The filter on show kept as `name` (the collection sheet's answer).
pub(crate) fn saved(st: &mut State, app: &App, name: &str, filter: Saved) {
    st.views.filter_saved.add(name, filter);
    tracing::info!("filter saved as {name}");
    crate::panel::plate::say_done(st, app, tr!("filter saved as {name}", name = name));
    show(st, app);
}

/// Saved filter `id` deleted (the collection sheet's answer).
pub(crate) fn deleted(st: &mut State, app: &App, id: &str) {
    let name = st.views.filter_saved.get(id).map(|p| p.name.clone());
    st.views.filter_saved.remove(id);
    if let Some(name) = name {
        tracing::info!("saved filter {name} deleted");
        crate::panel::plate::say_done(st, app, tr!("deleted the saved filter {name}", name = name));
    }
    show(st, app);
}

pub(crate) fn install(app: &App, state: &Rc<Shared>) {
    state.borrow_mut().views.filter_saved =
        Store::load(crate::settings::path().as_deref().map(path_beside));
    show(&state.borrow(), app);
    let presets = app.global::<FilterPresetState>();
    {
        let (state, weak) = (state.clone(), app.as_weak());
        presets.on_picked(move |id| {
            if let Some(app) = weak.upgrade() {
                picked(&state, &app, &id);
            }
        });
    }
    {
        let (state, weak) = (state.clone(), app.as_weak());
        presets.on_action(move |key| {
            let Some(app) = weak.upgrade() else { return };
            match key.as_str() {
                "save" => ask_save(&mut state.borrow_mut(), &app),
                "smart" => app.invoke_filter_save_smart(),
                "delete" => {
                    let mut st = state.borrow_mut();
                    let on_show = Saved::of(&st.views.filter);
                    if let Some(id) = st
                        .views
                        .filter_saved
                        .matching(&on_show)
                        .map(|p| p.id.clone())
                    {
                        crate::panel::collections::ask_filter_delete(&mut st, &app, id);
                    }
                }
                _ => {}
            }
        });
    }
}

#[cfg(test)]
mod tests;
