//! Tab over the loupe: the two side panes, the strip, the top bar, and
//! the module and tool strips put away and brought back. Tab puts away
//! what is showing and brings back all it put away, so a part the user
//! put away by hand stays away. Each part put away leaves its handle.
//!
//! The memory lives on `App` (`tab-kept`). A part shown or put away
//! by hand (F5 to F9, its handle or button, the View menu) leaves it,
//! so a later Tab never undoes the hand; a part shown by hand and
//! still showing at the next Tab joins it again. In Library's grid Tab
//! puts away the grid's own strip with the rest; in the lightbox grid
//! Tab is the left pane's alone and counts as a hand. The lightbox,
//! which puts the bars away itself, keeps the memory with the panes it
//! puts back. The memory is saved with each workspace's panes, the
//! strip's part with each strip (`bars`, `tab_kept_strips`).

use crate::{App, Panes, TabPanes};

const NONE: Panes = Panes {
    left: false,
    right: false,
    strip: false,
    top: false,
    modules: false,
    tools: false,
};
const ALL: Panes = Panes {
    left: true,
    right: true,
    strip: true,
    top: true,
    modules: true,
    tools: true,
};

/// Tab from `hidden`, with `kept` what earlier Tabs put away. Any
/// showing: all away, the showing added to the kept. All away: the
/// kept back, or all six when none is kept; nothing kept after.
pub(crate) fn tab(hidden: Panes, kept: Panes) -> TabPanes {
    if hidden != ALL {
        return TabPanes {
            hidden: ALL,
            kept: Panes {
                left: kept.left || !hidden.left,
                right: kept.right || !hidden.right,
                strip: kept.strip || !hidden.strip,
                top: kept.top || !hidden.top,
                modules: kept.modules || !hidden.modules,
                tools: kept.tools || !hidden.tools,
            },
        };
    }
    let back = if kept == NONE { ALL } else { kept };
    TabPanes {
        hidden: Panes {
            left: !back.left,
            right: !back.right,
            strip: !back.strip,
            top: !back.top,
            modules: !back.modules,
            tools: !back.tools,
        },
        kept: NONE,
    }
}

/// Workspaces that persist sidebar fold state independently
/// (`App.workspace`): Library, over its grid, Loupe and Compare alike,
/// and Develop. A file's "cull", from when the Loupe had its own, is
/// let be.
const VIEWS: [&str; 2] = ["library", "develop"];

/// Saved `[left, right]` fold state for `view`, falling back to legacy
/// `hide_left`/`hide_right` when migrating an older settings file (with
/// Library's Info sidebar starting closed so the grid keeps its width).
fn kept(settings: &crate::settings::Settings, view: &str) -> [bool; 2] {
    if let Some(pair) = settings.sidebars.get(view) {
        return *pair;
    }
    let right = view == "library" || settings.hide_right;
    [settings.hide_left, right]
}

/// Whether Library's right panel has been opened or closed yet, by its
/// first-time default or by hand. A file from before the key says so
/// by a saved Library fold.
pub(crate) fn library_right_set(settings: &crate::settings::Settings) -> bool {
    settings
        .library_right_set
        .unwrap_or_else(|| settings.sidebars.contains_key("library"))
}

/// Apply saved per-view sidebar folds, bar visibility, and Tab's memory
/// to the window. When `all_away` (`--hide-panels`) is set, hide the
/// active view's sidebars for this run only (leaving the top bar and
/// strips alone).
pub(crate) fn show_folds(app: &App, settings: &crate::settings::Settings, all_away: bool) {
    for view in VIEWS {
        let bars = settings.bars.get(view).cloned().unwrap_or_default();
        set_slot(app, view, kept(settings, view), &bars);
    }
    app.set_library_right_set(library_right_set(settings));
    let shown = app.get_workspace();
    let [left, right] = kept(settings, &shown);
    let bars = settings
        .bars
        .get(shown.as_str())
        .cloned()
        .unwrap_or_default();
    app.set_folds_for(shown);
    app.set_left_hidden(all_away || left);
    app.set_right_hidden(all_away || right);
    app.set_top_hidden(bars.top);
    app.set_modules_hidden(bars.modules);
    app.set_tools_hidden(bars.tools);
    let mut tab_kept = app.get_tab_kept();
    tab_kept.left = bars.kept.left;
    tab_kept.right = bars.kept.right;
    tab_kept.top = bars.kept.top;
    tab_kept.modules = bars.kept.modules;
    tab_kept.tools = bars.kept.tools;
    app.set_tab_kept(tab_kept);
    if !all_away {
        app.invoke_library_right_default();
    }
}

/// Each workspace's hidden bars (`top`, `modules`, `tools`) and Tab's
/// memory (`kept`) for the settings, the one on screen's as shown, its
/// memory as it was before the lightbox if the lightbox is open. A
/// workspace with nothing in either is left out.
pub(crate) fn bars(app: &App) -> std::collections::BTreeMap<String, crate::settings::Bars> {
    let shown = app.get_folds_for();
    VIEWS
        .iter()
        .filter_map(|view| {
            let bars = if *view == shown.as_str() {
                crate::settings::Bars {
                    top: app.get_top_hidden(),
                    modules: app.get_modules_hidden(),
                    tools: app.get_tools_hidden(),
                    kept: kept_of(&shown_tab_kept(app)),
                }
            } else {
                slot_bars(app, view)
            };
            (!bars.is_empty()).then(|| (view.to_string(), bars))
        })
        .collect()
}

/// Read all views' `[left, right]` fold state for saving, using the
/// pre-lightbox values for the active view if the lightbox is open.
pub(crate) fn folds(app: &App) -> std::collections::BTreeMap<String, [bool; 2]> {
    let shown = app.get_folds_for();
    VIEWS
        .iter()
        .map(|view| {
            let pair = if *view == shown.as_str() {
                if app.get_lightbox() {
                    [app.get_lightbox_left_was(), app.get_lightbox_right_was()]
                } else {
                    [app.get_left_hidden(), app.get_right_hidden()]
                }
            } else {
                slot(app, view)
            };
            (view.to_string(), pair)
        })
        .collect()
}

/// The strip put away or not, over Library's grid and over one
/// picture (the Loupe, Compare, and Develop), each kept apart.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Strips {
    pub grid: bool,
    pub view: bool,
}

/// Set both strips from the settings, the one on screen by whether the
/// grid is open; `all_away` (`--hide-panels`) puts the one on screen
/// away for this run only.
pub(crate) fn show_strips(app: &App, settings: &crate::settings::Settings, all_away: bool) {
    let on_grid = app.get_grid_open();
    app.set_grid_strip_away(settings.hide_grid_strip);
    app.set_view_strip_away(settings.hide_strip);
    app.set_grid_strip_tab(settings.tab_kept_grid_strip);
    app.set_view_strip_tab(settings.tab_kept_strip);
    let mut tab_kept = app.get_tab_kept();
    tab_kept.strip = if on_grid {
        settings.tab_kept_grid_strip
    } else {
        settings.tab_kept_strip
    };
    app.set_tab_kept(tab_kept);
    app.set_strip_for_grid(on_grid);
    let shown = if on_grid {
        settings.hide_grid_strip
    } else {
        settings.hide_strip
    };
    app.set_strip_hidden(all_away || shown);
}

/// Both strips for saving, the one on screen as it was before the
/// lightbox if the lightbox is open.
pub(crate) fn strips(app: &App) -> Strips {
    let shown = if app.get_lightbox() {
        app.get_lightbox_strip_was()
    } else {
        app.get_strip_hidden()
    };
    if app.get_strip_for_grid() {
        Strips {
            grid: shown,
            view: app.get_view_strip_away(),
        }
    } else {
        Strips {
            grid: app.get_grid_strip_away(),
            view: shown,
        }
    }
}

fn layout(app: &App, view: &str) -> crate::WorkspaceLayout {
    match view {
        "library" => app.get_library_layout(),
        _ => app.get_develop_layout(),
    }
}

fn set_layout(app: &App, view: &str, layout: crate::WorkspaceLayout) {
    match view {
        "library" => app.set_library_layout(layout),
        _ => app.set_develop_layout(layout),
    }
}

fn slot(app: &App, view: &str) -> [bool; 2] {
    let layout = layout(app, view);
    [layout.hidden.left, layout.hidden.right]
}

/// Both filmstrip bits of Tab's memory for saving, the one on screen
/// as it was before the lightbox if the lightbox is open.
pub(crate) fn tab_kept_strips(app: &App) -> Strips {
    let shown = shown_tab_kept(app).strip;
    if app.get_strip_for_grid() {
        Strips {
            grid: shown,
            view: app.get_view_strip_tab(),
        }
    } else {
        Strips {
            grid: app.get_grid_strip_tab(),
            view: shown,
        }
    }
}

/// Tab's memory on screen, or as it was before the lightbox.
fn shown_tab_kept(app: &App) -> Panes {
    if app.get_lightbox() {
        app.get_lightbox_tab_was()
    } else {
        app.get_tab_kept()
    }
}

/// A workspace's part of Tab's memory, for the settings.
fn kept_of(panes: &Panes) -> crate::settings::Kept {
    crate::settings::Kept {
        left: panes.left,
        right: panes.right,
        top: panes.top,
        modules: panes.modules,
        tools: panes.tools,
    }
}

fn slot_bars(app: &App, view: &str) -> crate::settings::Bars {
    let layout = layout(app, view);
    crate::settings::Bars {
        top: layout.hidden.top,
        modules: layout.hidden.modules,
        tools: layout.hidden.tools,
        kept: kept_of(&layout.kept),
    }
}

fn set_slot(app: &App, view: &str, [left, right]: [bool; 2], bars: &crate::settings::Bars) {
    let mut layout = layout(app, view);
    layout.hidden.left = left;
    layout.hidden.right = right;
    layout.hidden.top = bars.top;
    layout.hidden.modules = bars.modules;
    layout.hidden.tools = bars.tools;
    layout.kept.left = bars.kept.left;
    layout.kept.right = bars.kept.right;
    layout.kept.top = bars.kept.top;
    layout.kept.modules = bars.kept.modules;
    layout.kept.tools = bars.kept.tools;
    set_layout(app, view, layout);
}

/// Library's saved right panel, put away or not, for the tests that
/// start with it a given way.
#[cfg(test)]
pub(crate) fn set_library_right_away(app: &App, away: bool) {
    let mut layout = app.get_library_layout();
    layout.hidden.right = away;
    app.set_library_layout(layout);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The six parts from the low six bits: left, right, strip, top,
    /// modules, tools.
    fn p(bits: u8) -> Panes {
        Panes {
            left: bits & 1 != 0,
            right: bits & 2 != 0,
            strip: bits & 4 != 0,
            top: bits & 8 != 0,
            modules: bits & 16 != 0,
            tools: bits & 32 != 0,
        }
    }

    #[test]
    fn tab_brings_back_what_it_put_away() {
        // Every mix of six: Tab twice is where it started, all six
        // away excepted, which Tab twice leaves all showing.
        for bits in 0..64u8 {
            let start = p(bits);
            let one = tab(start.clone(), NONE);
            if start == ALL {
                assert_eq!(one.hidden, NONE, "all away, nothing kept: all back");
                assert_eq!(one.kept, NONE);
                continue;
            }
            assert_eq!(one.hidden, ALL, "{start:?}: all away");
            let two = tab(one.hidden, one.kept);
            assert_eq!(two.hidden, start, "{start:?}: back as it was");
            assert_eq!(two.kept, NONE);
        }
    }

    #[test]
    fn a_hide_adds_to_the_kept_and_a_show_is_never_none() {
        for h in 0..64u8 {
            for k in 0..64u8 {
                let (hidden, kept) = (p(h), p(k));
                let step = tab(hidden.clone(), kept.clone());
                if hidden == ALL {
                    assert_ne!(step.hidden, ALL, "{kept:?}: never a dead key");
                    assert_eq!(step.kept, NONE);
                } else {
                    assert_eq!(step.hidden, ALL);
                    assert_eq!(step.kept, p(k | !h & 63), "{hidden:?} {kept:?}");
                }
            }
        }
        // Five put away by Tab, the sixth showing by hand: all six.
        let step = tab(p(0b111101), p(0b111101));
        assert_eq!(step.kept, ALL);
    }

    #[test]
    fn a_kept_set_is_what_comes_back() {
        let back = tab(ALL, p(0b001100));
        assert_eq!(back.hidden, p(0b110011));
        assert_eq!(back.kept, NONE);
    }

    #[test]
    fn workspace_round_trip_keeps_folds_and_tab_memory() {
        let app = crate::testing::window(2);
        // Develop: the left panel put away by hand, then Tab puts the
        // right one away too and keeps it.
        app.invoke_workspace_asked("develop".into());
        crate::testing::settle(&app);
        app.set_left_hidden(true);
        app.set_right_hidden(false);
        crate::testing::press(&app, slint::platform::Key::Tab);
        crate::testing::settle(&app);
        assert!(app.get_left_hidden() && app.get_right_hidden());

        // Library: its own panels, the right one closed by hand.
        app.invoke_workspace_asked("library".into());
        crate::testing::settle(&app);
        app.set_left_hidden(false);
        app.set_right_hidden(true);
        crate::testing::settle(&app);

        // Back to Develop: Tab brings back only the right panel, the
        // one Develop had showing.
        app.invoke_workspace_asked("develop".into());
        crate::testing::settle(&app);
        assert!(app.get_left_hidden() && app.get_right_hidden());
        crate::testing::press(&app, slint::platform::Key::Tab);
        crate::testing::settle(&app);
        assert!(app.get_left_hidden());
        assert!(!app.get_right_hidden());

        // Back to Library: its panels as they were left.
        app.invoke_workspace_asked("library".into());
        crate::testing::settle(&app);
        assert!(!app.get_left_hidden());
        assert!(app.get_right_hidden());
    }

    #[test]
    fn f5_and_f9_toggle_bars_handles_and_jobs_bar() {
        use i_slint_backend_testing::ElementHandle;
        let app = crate::testing::window(2);
        let shown = |id: &str| ElementHandle::find_by_element_id(&app, id).next().is_some();

        // F5 hides the top bar and shows its handle.
        assert!(!app.get_top_hidden());
        assert!(!shown("App::top-handle"));
        crate::testing::press(&app, slint::platform::Key::F5);
        crate::testing::settle(&app);
        assert!(app.get_top_hidden());
        assert!(shown("App::top-handle"));
        assert!(!shown("App::jobs-bar"));

        // The jobs bar shows while work runs or has failed, and goes
        // once it is done.
        app.set_jobs_running(1);
        app.set_jobs_share(0.5);
        crate::testing::settle(&app);
        assert!(shown("App::jobs-bar"));
        app.set_jobs_running(0);
        app.set_jobs_failed(true);
        crate::testing::settle(&app);
        assert!(shown("App::jobs-bar"));
        app.set_jobs_failed(false);
        crate::testing::settle(&app);
        assert!(!shown("App::jobs-bar"));

        // F9 hides both strips when either shows, and shows both when
        // neither does.
        crate::testing::press(&app, slint::platform::Key::F9);
        crate::testing::settle(&app);
        assert!(app.get_modules_hidden() && app.get_tools_hidden());
        assert!(shown("App::left-handle"));
        assert!(shown("App::right-handle"));
        app.set_tools_hidden(false);
        crate::testing::press(&app, slint::platform::Key::F9);
        crate::testing::settle(&app);
        assert!(app.get_modules_hidden() && app.get_tools_hidden());
        crate::testing::press(&app, slint::platform::Key::F9);
        crate::testing::settle(&app);
        assert!(!app.get_modules_hidden() && !app.get_tools_hidden());
        assert!(!shown("App::right-handle"));

        // The settings keep each workspace's bars and leave out a
        // workspace with none hidden.
        app.set_top_hidden(true);
        let saved = bars(&app);
        assert!(
            saved
                .get("develop")
                .is_some_and(|b| b.top && !b.modules && !b.tools)
        );
        assert!(!saved.contains_key("library"));
        let settings = crate::settings::Settings {
            bars: saved,
            ..Default::default()
        };
        let again = crate::testing::window(2);
        show_folds(&again, &settings, false);
        assert!(again.get_top_hidden());
        assert!(!again.get_modules_hidden());
    }

    /// The six parts as they stand, in `p`'s order.
    fn shown(app: &App) -> Panes {
        Panes {
            left: app.get_left_hidden(),
            right: app.get_right_hidden(),
            strip: app.get_strip_hidden(),
            top: app.get_top_hidden(),
            modules: app.get_modules_hidden(),
            tools: app.get_tools_hidden(),
        }
    }

    fn handles(app: &App) -> [usize; 4] {
        [
            "App::left-handle",
            "App::right-handle",
            "App::top-handle",
            "App::bottom-strip",
        ]
        .map(|id| crate::testing::count_id(app, id))
    }

    fn tab_key(app: &App) {
        crate::testing::press(app, slint::platform::Key::Tab);
        crate::testing::settle(app);
    }

    #[test]
    fn tab_hides_all_six_and_leaves_handles() {
        let app = crate::testing::window(2);
        app.invoke_workspace_asked("develop".into());
        crate::testing::settle(&app);
        assert_eq!(shown(&app), NONE);
        assert_eq!(handles(&app), [0, 0, 0, 0]);
        tab_key(&app);
        assert_eq!(shown(&app), ALL);
        assert!(app.invoke_picture_only_active());
        assert_eq!(
            handles(&app),
            [1, 1, 1, 1],
            "every hidden part leaves its handle"
        );
        tab_key(&app);
        assert_eq!(shown(&app), NONE);
        assert_eq!(handles(&app), [0, 0, 0, 0]);
    }

    #[test]
    fn tab_again_restores_exactly_what_was_showing() {
        let app = crate::testing::window(2);
        app.invoke_workspace_asked("develop".into());
        crate::testing::settle(&app);
        // The left panel by F7 and the strips by F9, by hand.
        for key in [slint::platform::Key::F7, slint::platform::Key::F9] {
            crate::testing::press(&app, key);
        }
        crate::testing::settle(&app);
        let start = shown(&app);
        assert_eq!(start, p(0b110001));
        tab_key(&app);
        assert_eq!(shown(&app), ALL);
        tab_key(&app);
        assert_eq!(shown(&app), start, "only what Tab put away comes back");
    }

    #[test]
    fn a_manual_f5_or_f9_between_two_tabs_is_not_undone() {
        let app = crate::testing::window(2);
        app.invoke_workspace_asked("develop".into());
        crate::testing::settle(&app);
        tab_key(&app);
        // The top bar back by F5, then the strips by F9: Tab leaves both.
        crate::testing::press(&app, slint::platform::Key::F5);
        crate::testing::press(&app, slint::platform::Key::F9);
        crate::testing::settle(&app);
        assert_eq!(shown(&app), p(0b000111));
        tab_key(&app);
        assert_eq!(shown(&app), ALL, "showing by hand: Tab puts them away too");
        tab_key(&app);
        assert_eq!(shown(&app), NONE, "and brings them back with the rest");
        // Put away by hand between two Tabs: the second Tab leaves it.
        tab_key(&app);
        crate::testing::press(&app, slint::platform::Key::F5);
        crate::testing::press(&app, slint::platform::Key::F5);
        crate::testing::settle(&app);
        assert!(app.get_top_hidden());
        tab_key(&app);
        assert_eq!(shown(&app), p(0b001000), "the top bar stays as F5 left it");
    }

    #[test]
    fn panes_put_away_by_hand_leave_the_bars() {
        let app = crate::testing::window(2);
        app.invoke_workspace_asked("develop".into());
        crate::testing::settle(&app);
        for key in [
            slint::platform::Key::F6,
            slint::platform::Key::F7,
            slint::platform::Key::F8,
        ] {
            crate::testing::press(&app, key);
        }
        crate::testing::settle(&app);
        assert_eq!(shown(&app), p(0b000111));
        assert!(!app.invoke_picture_only_active());
        assert_eq!(app.get_top_h(), crate::testing::TOP_BAR);
        assert_eq!(handles(&app)[2], 0, "no top handle");
    }

    #[test]
    fn the_lightbox_puts_the_bars_away_with_no_handles() {
        let app = crate::testing::window(2);
        app.invoke_workspace_asked("library".into());
        app.set_grid_open(true);
        crate::testing::settle(&app);
        let before = shown(&app);
        app.invoke_lightbox_enter();
        crate::testing::settle(&app);
        assert_eq!(
            (app.get_edge_l(), app.get_edge_r(), app.get_top_h()),
            (0.0, 0.0, 0.0)
        );
        assert_eq!(handles(&app), [0, 0, 0, 0]);
        // F5 and F9 do nothing there; Tab is the left panel's alone.
        crate::testing::press(&app, slint::platform::Key::F5);
        crate::testing::press(&app, slint::platform::Key::F9);
        tab_key(&app);
        assert!(!app.get_left_hidden());
        assert!(!app.get_top_hidden() && !app.get_modules_hidden() && !app.get_tools_hidden());
        assert_eq!(handles(&app)[1..], [0, 0, 0]);
        tab_key(&app);
        app.invoke_lightbox_leave();
        crate::testing::settle(&app);
        assert_eq!(shown(&app), before);
        assert_eq!(app.get_top_h(), crate::testing::TOP_BAR);
    }

    #[test]
    fn tab_memory_survives_a_restart_per_workspace() {
        let app = crate::testing::window(2);
        // Develop: the right panel and the strips by hand, then Tab.
        app.invoke_workspace_asked("develop".into());
        crate::testing::settle(&app);
        crate::testing::press(&app, slint::platform::Key::F8);
        crate::testing::press(&app, slint::platform::Key::F9);
        tab_key(&app);
        // Library: all showing, then Tab.
        app.invoke_workspace_asked("library".into());
        crate::testing::settle(&app);
        app.set_left_hidden(false);
        app.set_right_hidden(false);
        tab_key(&app);
        app.invoke_workspace_asked("develop".into());
        crate::testing::settle(&app);
        assert_eq!(shown(&app), ALL);

        let strips = strips(&app);
        let tab_strips = tab_kept_strips(&app);
        let settings = crate::settings::Settings {
            sidebars: folds(&app),
            bars: bars(&app),
            hide_strip: strips.view,
            hide_grid_strip: strips.grid,
            tab_kept_strip: tab_strips.view,
            tab_kept_grid_strip: tab_strips.grid,
            ..Default::default()
        };
        let again = crate::testing::window(2);
        again.invoke_workspace_asked("develop".into());
        crate::testing::settle(&again);
        show_folds(&again, &settings, false);
        show_strips(&again, &settings, false);
        crate::testing::settle(&again);
        assert_eq!(shown(&again), ALL);
        tab_key(&again);
        assert_eq!(
            shown(&again),
            p(0b110010),
            "Develop's Tab brings back its own"
        );
        again.invoke_workspace_asked("library".into());
        crate::testing::settle(&again);
        assert!(again.get_left_hidden() && again.get_top_hidden());
        tab_key(&again);
        assert!(!again.get_left_hidden() && !again.get_right_hidden());
        assert!(
            !again.get_top_hidden() && !again.get_modules_hidden() && !again.get_tools_hidden()
        );
    }
}
