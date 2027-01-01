use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use anyhow::{Context, Result};
use clap::Parser;
use greycard_edit::mask::Shape;
use greycard_edit::{Demosaic, Edit, Learned, meta, preset};
use slint::wgpu_30::{WGPUConfiguration, WGPUSettings, wgpu};
use slint::{ComponentHandle, Model, ModelRc, VecModel};

use crate::capture::{schedule_snapshot, write_screenshot};
use crate::filter::SavedBar;
use crate::panel::assets::show_presets;
use crate::panel::browser::{
    grid_filled, open_folder, rebuild_browser, row_of, show_thumb, time_select,
};
use crate::panel::cull::{cull_frame, develop_landed, show_filter};
use crate::panel::curve::{PARAMETRIC, draw_curve};
use crate::panel::deliver::{chosen_preset, deliver, read_sheet, show_presets_picker, show_sheet};
use crate::panel::edit::{read_edit, read_folds, read_unfolded, save_edit, show_folds, time_moves};
use crate::panel::mask::{chosen_shape, show_shape};
use crate::panel::picture;
use crate::panel::retouch::{patch_handles, pending_outlines, shown_outlines, source_outline};
use crate::panel::viewport::{
    display_key, drawn_kind, effective_zoom, picture_up, proof_settings, settle_source_size,
    show_crop_on_view, show_hover, show_readouts, show_source_shape, source_known, source_to_view,
    sync_display, zoom_label,
};
use crate::render::{Renderer, View};
use crate::worker::Worker;
use crate::{
    AltView, App, Cli, FilterState, MaskBox, MaskPick, STATE, Shared, State, WORKER, chooser, cull,
    display, export, files, filter, finder, finish, grid, install_callbacks, instance, log, render,
    report, scope, settings, sheet, tr, worker,
};
// What the import also lays at its landing, off the window, in the
// library.
pub(crate) use crate::preset_fit::preset_at_start;
// What the command line lays over the first frame's edit, which an
// export with no window lays the same way.
pub(crate) use greycard_engine::headless::Overrides;

pub(crate) fn main() -> Result<std::process::ExitCode> {
    // `WGPU_BACKEND` read, and on Wayland one leaving GL alone set aside,
    // before any thread exists or anything reads it (`backend_env`).
    let backend_env = crate::backend_env::take();
    // A start again after a lost device waits for the run before it to
    // end, first of all: before any thread, the claim, or the log.
    // So does one after a refused device, whose depth is read before
    // that thread.
    crate::software_start::take();
    let waited = crate::gpu_lost::wait_for_the_last_run();
    let again = if crate::software_start::is_restart() {
        "after the window's device was refused"
    } else {
        "after a lost device"
    };
    let cli = Cli::parse();
    // A launch with a path alone, or with nothing, hands it to the
    // editor this user has running, and ends. Before the log starts,
    // which would move the running editor's file up a place.
    let claimed = claim(&cli);
    if let Some(instance::Claimed {
        claim: instance::Claim::Handed(pid),
        ..
    }) = &claimed
    {
        log::start_terminal(cli.verbose);
        tracing::info!("handed over to a running instance");
        // One line, so a second editor started from a terminal beside
        // the running one says why no window came.
        if cli.path.is_some() {
            eprintln!("opened in the running greycard (pid {pid})");
        } else {
            eprintln!("brought the running greycard forward (pid {pid})");
        }
        return Ok(std::process::ExitCode::SUCCESS);
    }
    // The off-card record keys on the build, its commit too
    // (`greycard_ai::runtime::set_build_label`).
    greycard_ai::runtime::set_build_label(greycard_version::KEY);
    // So is an export's fingerprint (`greycard_engine::fingerprint::set_build`).
    greycard_engine::fingerprint::set_build(greycard_version::KEY);
    // The budget on the buffers a raw's length the library's readers
    // hold at once, from the machine's memory, before any reads.
    if let Some(ram) = greycard_ai::ram::physical() {
        greycard_core::decode::set_physical_memory(ram);
    }
    // Before anything is said. The line is for the person at the
    // terminal, not the log, which knows where it is.
    if let Some(log) = log::start(cli.verbose, greycard_version::LABEL) {
        eprintln!("log: {}", log.display());
    }
    // As soon as the log is there, ahead of the window's `adapter:`
    // line: the runs with no window make instances of their own too.
    backend_env.say();
    match waited {
        Some((took, true)) => tracing::info!(
            "started again {again}; the last run ended {:.1} s into its wait",
            took.as_secs_f64()
        ),
        Some((took, false)) => tracing::warn!(
            "started again {again}; the last run had not ended after {:.0} s, going on",
            took.as_secs_f64()
        ),
        None => {}
    }
    // The models where Settings keep them, before any store is read
    // and before the runtime is looked for in it.
    settings::Settings::load_untouched()
        .shared
        .follow_models_folder();
    // Whether the models can run here, asked of the processor and the
    // disk and said once; nothing of ONNX Runtime is loaded to find
    // out; it loads at the first model (`greycard_ai::runtime`). On
    // Windows on x86-64 greycard's own is loaded here to find out, and
    // the log says how long that took.
    if let Err(why) = greycard_ai::runtime::status() {
        tracing::warn!("{why}");
    }
    // Read once, before any thread could set it, and kept for the
    // launch.
    if greycard_ai::runtime::models_on_cpu() {
        tracing::info!(
            "models: on the CPU alone ({}); the picture keeps its GPU",
            greycard_ai::runtime::MODELS_CPU
        );
    }
    greycard_ai::Store::sweep_user_in_background();
    let instance = claimed.and_then(said);
    // `--match-compare` measures the camera match and writes a report;
    // no window, no device.
    if let Some(out) = cli.match_compare.as_deref() {
        return ended(crate::runners::match_compare(&cli, out));
    }
    // `--measure-baseline` likewise: the default develop against the
    // camera's JPEG, per body.
    if let Some(out) = cli.measure_baseline.as_deref() {
        return ended(crate::runners::measure_baseline(&cli, out));
    }
    // `--fit-lightroom` likewise: the mapper fitted to the blocks the
    // measurement kept.
    if !cli.fit_lightroom.is_empty() {
        return ended(crate::runners::fit_lightroom(&cli, &cli.fit_lightroom));
    }
    // `--measure-lightroom` likewise: a catalog against its exports.
    if let Some(catalog) = cli.measure_lightroom.as_deref() {
        if cli.crops {
            return ended(crate::runners::measure_crop(&cli, catalog));
        }
        return ended(crate::runners::measure_lightroom(&cli, catalog));
    }
    // `--import` with no sheet asked for is a run with no window.
    let import_sheet = matches!(
        cli.sheet,
        Some(
            crate::capture::Shown::Import
                | crate::capture::Shown::Imported
                | crate::capture::Shown::ImportInPlace
        )
    );
    if let Some(source) = cli.import.as_deref().filter(|_| !import_sheet) {
        let to = cli.to.as_deref().context("--import wants --to DEST")?;
        let opts = crate::import::Options {
            source: source.to_path_buf(),
            destination: to.to_path_buf(),
            subfolder: cli.subfolder.clone().unwrap_or_default(),
            name: cli.name.clone().unwrap_or_else(|| "{name}".into()),
            preset: None,
            // As the settings say, read by the import itself.
            fresh: Default::default(),
            backup: cli.backup.clone(),
            library: cli
                .library
                .clone()
                .or_else(greycard_library::Library::user_path),
            // Where the Settings sheet puts sidecars, or the flag's
            // choice; none for a run that writes none.
            placement: (!cli.no_sidecars).then(|| {
                if cli.sidecar_folder
                    || settings::Settings::load_untouched()
                        .shared
                        .sidecars_in_folder
                {
                    greycard_edit::Placement::Folder
                } else {
                    greycard_edit::Placement::Beside
                }
            }),
            profiles: Vec::new(),
            verify: cli.verify,
        };
        return crate::panel::import::headless(opts, cli.preset.as_deref());
    }
    // `--export` is a run with no window too: the export never needed
    // one (`headless`).
    if let Some(target) = cli.export.as_deref() {
        return crate::headless::export(&cli, target);
    }
    // A first run is one with no settings file yet: read before
    // anything this run writes one.
    let first_run = settings::path().is_some_and(|p| !p.exists());
    let (remembered, set_aside) = settings::Settings::load_at_start();
    // This install's opaque id, for what a sidecar says moved it (§724).
    if let Some(id) = settings::install_id() {
        greycard_edit::sync::set_install(&id);
    }
    match settings::path() {
        Some(p) => tracing::info!("settings: {}", p.display()),
        None => tracing::warn!("settings: no configuration directory; nothing is remembered"),
    }

    // The library index, on a thread of its own once the window is up:
    // the folder open is indexed there, so the first frame never waits
    // for a pass, and the facets fill in as it goes. The roots kept
    // beside it, unless the command line names this run's own, are
    // read now, before the files: a start folder with no frames of its
    // own opens as the library's view of it when it lies under a root.
    let library_path = cli
        .library
        .clone()
        .or_else(greycard_library::Library::user_path);
    let roots_kept = library_path
        .as_ref()
        .filter(|_| cli.roots.is_empty())
        .map(|path| {
            let file = greycard_library::Roots::path_beside(path);
            let read = greycard_library::Roots::load(&file);
            (file, read)
        });

    // The files to open, and which of them to start on. The command
    // line's path, a file or a directory, as before; without one, the
    // last file's folder when the settings still find it there,
    // otherwise nothing yet: the desktop's folder chooser is asked
    // for one once the window is up, and if that is canceled the
    // empty editor is left showing, its Open folder button waiting.
    // Which of them to start on is settled off the window's thread
    // with the list's sidecars (`roots::open_listing`), since matching
    // the last file to the list makes folders canonical. Instead of
    // files, the view of the library to open once its index is.
    // The settings' paths may be on a share gone away, which answers
    // no look: we look at their folders first, off the window's
    // thread and within a look's wait, and take one that has not
    // answered as gone for this start (issue 641). One that answered is
    // listed as before, however long its listing takes.
    let apart = remembered.shared.jpegs_apart;
    let (last_file, files, select, start_view): (
        Option<PathBuf>,
        Vec<PathBuf>,
        crate::roots::Select,
        Option<StartView>,
    ) = match &cli.path {
        Some(path) => {
            let files = files::list_files(path, apart)?;
            anyhow::ensure!(!files.is_empty(), "no RAW files at {}", path.display());
            let (select, last_file) = if path.is_dir() {
                let last_file = launch_paths("", &remembered.shared.last_file, "").1;
                (crate::roots::Select::Last(last_file.clone()), last_file)
            } else {
                (crate::roots::Select::Row(0), None)
            };
            (last_file, files, select, None)
        }
        // The all-roots view asked for, and no path: the view is what
        // opens, and nothing of the last file's folder is read or
        // developed first.
        None if cli.all_roots || !cli.roots.is_empty() => {
            (None, Vec::new(), crate::roots::Select::Row(0), None)
        }
        // The folder the Settings sheet names to start in while it is
        // there with frames in it, else the last file's.
        None => {
            let none = greycard_library::Roots::default();
            let roots = roots_kept
                .as_ref()
                .and_then(|(_, read)| read.as_ref().ok())
                .unwrap_or(&none);
            let (last_file, files, view) = start_decision(
                roots,
                &remembered.start_folder,
                remembered.folder_tree_subfolders,
                restores_folder(&cli).then_some(remembered.open_folder.as_str()),
                &remembered.shared.last_file,
                |dir| files::list_files(dir, apart).ok(),
            );
            let select = start_select(!files.is_empty(), view.as_ref(), last_file.as_deref());
            (last_file, files, select, view)
        }
    };

    // The interface's scale, set before anything of Slint's backend is
    // chosen: the variable its winit backend reads as the window is
    // made, while this thread is still the only one that reads the
    // environment. A capture is drawn at the system's scale, whatever
    // the user's setting, so it comes out the same on any machine; a
    // variable set by hand still wins.
    let capture = cli.snapshot.is_some() || cli.screenshot.is_some();
    // The window as the last run closed it, unless the command line
    // owns this one (`keeps_window`).
    let memory = crate::window_fit::kept::Memory::of(keeps_window(&cli), &remembered.windows);
    let ui_scale = crate::window_fit::scale::start(
        if capture { 100 } else { remembered.ui_scale },
        remembered.ui_scale_system,
    );

    // A start that died setting up the GPU leaves a marker, and the
    // next goes round the backend it died on where there is another:
    // set now, before `WGPUSettings` reads the environment. Once the
    // window's renderer is set up it is taken off, or on DX12 made the
    // pin (`gpu_marker`). Not on a start again after a refused device,
    // whose rung its chain chose and which leaves the marker as the
    // launch left it (`software_start`).
    let _gpu_marker = (!crate::software_start::is_restart()).then(crate::gpu_marker::start);
    let software_start = crate::software_start::software();

    // The power preference `WGPU_POWER_PREF` names, as Slint's default
    // reads it, and high performance where it names nothing: Slint's
    // own default is none, and wgpu then takes the first adapter
    // listed, on a laptop often the integrated GPU beside a discrete
    // one. greycard-ai's probe asks the same; greycard-gpu's own
    // instances ask high performance.
    let power_preference =
        wgpu::PowerPreference::from_env().unwrap_or(wgpu::PowerPreference::HighPerformance);
    let asked = match power_preference {
        wgpu::PowerPreference::HighPerformance => "high performance",
        wgpu::PowerPreference::LowPower => "low power",
        wgpu::PowerPreference::None => "no preference",
    };
    match std::env::var("WGPU_POWER_PREF") {
        Ok(value) => tracing::info!("adapter: {asked} (WGPU_POWER_PREF={value})"),
        Err(_) => tracing::info!("adapter: {asked} (greycard's default)"),
    }
    // Made from the environment, which `WGPUSettings` reads for its
    // backends: again if the marker's backend is taken off.
    let wgpu_settings = || {
        let mut settings = WGPUSettings::default();
        settings.power_preference = power_preference;
        // Slint asks for downlevel limits, which allow no storage
        // buffers; the histogram needs one. Desktop defaults, and 45 MP
        // frames are 8192 wide and more, exactly the default texture
        // limit.
        settings.device_required_limits = wgpu::Limits {
            max_texture_dimension_2d: 16384,
            ..wgpu::Limits::default()
        };
        // The software rung makes its device itself, the switch with it.
        if !software_start {
            settings.device_required_limits =
                crate::software_start::limits_for_test(settings.device_required_limits);
        }
        settings
    };
    let mut settings = wgpu_settings();
    // No taller or wider than the monitor it opens on leaves room for,
    // fitted before the window is created: a handler a selector, its
    // slot filled once the window is made. The same handler holds the
    // window's scale to the system's times the setting.
    let select_backend = |config: WGPUConfiguration| {
        let (fit, fit_slot) = crate::window_fit::handler(ui_scale, memory.clone());
        slint::BackendSelector::new()
            .require_wgpu_30(config)
            .with_winit_custom_application_handler(fit)
            .with_winit_window_attributes_hook(|a| {
                crate::window_fit::title_bar::attributes(opaque_window(a))
            })
            .select()
            .map(|()| fit_slot)
    };
    // A machine with no GPU greycard can draw on draws on its software
    // adapter rather than fail here, asked only once Slint has failed:
    // a failed select sets no platform, so a second one can. Slint
    // still chooses the adapter, with the window's surface to choose
    // by.
    use crate::adapter::Drawing;
    let asked = crate::adapter::asked();
    // Read now, while this thread is the environment's only reader: a
    // start chosen by hand never starts again (`software_start`).
    let by_hand = crate::software_start::by_hand(asked);
    // The software rung hands Slint the software adapter's device,
    // made here: drawn in software, as `Drawing::Gpu` on a CPU device
    // has it, the ops on the CPU. One that cannot be made ends the
    // start, said.
    let (fit_slot, drawing) = if software_start {
        let config = match crate::software_start::software_config(&settings) {
            Ok(config) => config,
            Err(why) => {
                tracing::error!("the software rung failed: {why}; greycard ends");
                anyhow::bail!(why);
            }
        };
        (
            select_backend(config)
                .context("selecting Slint's wgpu backend on the software adapter")?,
            Drawing::Gpu,
        )
    } else {
        let mut selected = select_backend(WGPUConfiguration::Automatic(settings.clone()));
        // A select on the backend a marker sent this start to that
        // comes back an error is no death: the default backends next,
        // before any software adapter is looked for, so a pinned
        // machine is not shut out of its GPU or sent to WARP by it.
        if let Err(first) = &selected
            && crate::gpu_marker::fallback_failed(first)
        {
            settings = wgpu_settings();
            selected = select_backend(WGPUConfiguration::Automatic(settings.clone()));
        }
        // The default backends' select an error on their try from a
        // DX12 pin: the pin is kept, whatever draws next.
        if selected.is_err() {
            crate::gpu_marker::default_select_failed();
        }
        match selected {
            Ok(slot) => (
                slot,
                if asked {
                    Drawing::AsAsked
                } else {
                    Drawing::Gpu
                },
            ),
            Err(first) => match if asked {
                Drawing::AsAsked
            } else {
                crate::adapter::probe()
            } {
                Drawing::Software => (
                    select_backend(WGPUConfiguration::Automatic(settings))
                        .context("selecting Slint's wgpu backend on a software adapter")?,
                    Drawing::Software,
                ),
                Drawing::Nothing => {
                    // Slint's own cause names a variable that would do
                    // nothing here; it goes to the log.
                    tracing::info!("Slint's select failed: {first}");
                    anyhow::bail!(crate::adapter::nothing_error());
                }
                Drawing::Gpu | Drawing::AsAsked => {
                    return Err(first).context("selecting Slint's wgpu backend");
                }
            },
        }
    };
    // The select came back; the GPU marker stays until the window's
    // renderer is set up: one driver died after the select.
    crate::gpu_marker::selected();
    // A launch that died opening the frame this one would restore
    // left a note; that frame is not opened again (`open_note`). The
    // restored frame is noted once the window's renderer is set up,
    // before anything opens it: the GPU marker is on until then, so a
    // start that dies setting up the GPU is the marker's alone, and
    // the two never both count one death.
    let not_reopened =
        crate::open_note::start(restoring(&select), crate::open_note::scripted(&cli));
    // The event loop is built now and not yet running: the moment to
    // hear the Finder, whose launch event comes as the loop starts.
    #[cfg(target_os = "macos")]
    finder::install();

    // The window's app id, which Wayland's app_id and X11's WM_CLASS
    // carry, and the desktop entry greycard.desktop is matched by: a
    // dock pins the window to its entry and shows its icon. Set before
    // the window is built, which is when winit reads it; off Linux it
    // does nothing.
    if let Err(e) = slint::set_xdg_app_id("greycard") {
        tracing::warn!("the window's app id was not set: {e}");
    }
    let app = App::new()?;
    crate::panel::wire_globals(&app);
    // The language, now that a component exists and before the window
    // shows.
    crate::panel::prefs::start_language(&app, &remembered.language);
    show_unopened(&app);
    // A size asked for on the command line, for a capture, in place of
    // the layout's preferred one; the screen's fit still applies.
    if let Some((w, h)) = cli.window {
        app.set_asked_width(w);
        app.set_asked_height(h);
    }
    *fit_slot.borrow_mut() = Some(app.as_weak());
    // Other launches heard from now on, the event loop there to take
    // what they hand over.
    if let Some(instance) = instance {
        crate::panel::handed::serve(&app, instance);
    }
    // A mouse's back and forward buttons, heard before Slint routes
    // them, so they step Cull's frames wherever the pointer is; and no
    // frame drawn while the window is minimized.
    crate::panel::window_events::install(&app);
    // A slider turns the wheel back under natural scrolling: a
    // wheel's way here, a touchpad's set per event where they differ.
    // Read on a thread nothing waits for: on GNOME it is two
    // `gsettings` runs, which a session bus that never answers holds.
    {
        let app = app.as_weak();
        std::thread::spawn(move || {
            let natural = crate::scrolling::natural();
            let _ = slint::invoke_from_event_loop(move || {
                if let Some(app) = app.upgrade() {
                    app.global::<crate::SliderKeys>().set_natural(natural.wheel);
                }
            });
        });
    }
    // The camera profile directory read, on a thread nothing waits
    // for: a tree of thousands read cold would hold the window for a
    // moment the user sees. What it lists is held, and an open shows
    // that without walking the directory again.
    let warming = !cfg!(test) && crate::panel::assets::warm_profiles(&app);
    // And the look directory, on a thread of its own, so a profile
    // folder on a share that hangs holds back no look.
    let walking = !cfg!(test) && crate::panel::assets::look_at_looks(&app);
    // The film data read, on a thread nothing waits for: its section
    // shows once it is.
    if !cfg!(test) {
        crate::panel::film::install(&app);
    }
    // The Settings sheet's scale row: the setting, and the one this
    // window started at, which a change is told it waits for.
    {
        let chosen = crate::window_fit::scale::held(remembered.ui_scale);
        crate::panel::prefs::show_ui_scale(&app, chosen);
        app.set_ui_scale_started(chosen as i32);
        app.set_ui_scale_by_hand(matches!(
            ui_scale,
            crate::window_fit::scale::Scale::ByHand(_)
        ));
    }
    // The Settings sheet opens at the category it was left at.
    app.set_settings_category(settings::category_named(&remembered.settings_category).into());
    // The palette the window was left in, the user's under a capture
    // too, as the system's scale is.
    app.set_theme(settings::theme_named(&remembered.theme).into());
    app.set_scroll_bars(settings::scroll_bars_named(&remembered.scroll_bars).into());
    app.set_double_click(settings::named(&settings::DOUBLE_CLICK, &remembered.double_click).into());
    app.set_library_return(
        settings::named(&settings::LIBRARY_RETURN, &remembered.library_return).into(),
    );
    app.set_side_buttons(settings::named(&settings::SIDE_BUTTONS, &remembered.side_buttons).into());
    app.set_scroll_bar_size(settings::scroll_bar_size_named(&remembered.scroll_bar_size).into());
    // Which curve the panel shows at the start, for a dump of its
    // picture with `GREYCARD_UI_CURVE`.
    if let Ok(name) = std::env::var("GREYCARD_UI_CURVE_CHANNEL") {
        app.set_curve_channel(name.into());
    }
    // The learned highlight fill's switch in Light, read once: drawn only
    // with `GREYCARD_HIGHLIGHT_FILL=1` while the model is not yet good
    // enough to offer. An edit carrying the fill develops with it either
    // way; only the control is hidden.
    let fill_shown = std::env::var("GREYCARD_HIGHLIGHT_FILL").is_ok_and(|v| v == "1");
    app.set_highlight_fill_shown(fill_shown);
    if let Some(tab) = &cli.tab {
        app.set_panel_tab(tab.as_str().into());
    }
    // The Bayer list until a raw is open; each open sets its mosaic's.
    app.set_demosaics(ModelRc::new(VecModel::from(
        Demosaic::for_pattern(&greycard_core::raw::CfaPattern::rggb())
            .iter()
            .map(|d| slint::SharedString::from(d.name()))
            .collect::<Vec<_>>(),
    )));
    // The tiers alone: off is the Noise section's mode row's.
    app.set_denoise_tiers(ModelRc::new(VecModel::from(
        Learned::ALL
            .iter()
            .filter(|t| t.tier().is_some())
            .map(|t| slint::SharedString::from(t.name()))
            .collect::<Vec<_>>(),
    )));
    // What the last run left, unless the command line says otherwise.
    let (mut sheet, preset) = opening_sheet(&cli, &remembered)?;
    // Settings from before the place was kept, and no folder ever
    // chosen: beside each original, not in a folder picked later for a
    // quick export.
    if sheet.place.is_empty() && remembered_folder(&remembered).is_none() {
        sheet.place = sheet::BESIDE.into();
    }
    show_sheet(&app, &sheet);
    show_presets_picker(&app, &remembered.shared.export_presets, preset.as_deref());
    show_folds(&app, &remembered.collapsed, &remembered.unfolded);
    crate::panel::order::show(&app, &remembered.section_orders);
    crate::panel::shares::show(&app, &remembered.shares);
    crate::panel::sizes::show(&app, &remembered);
    app.set_scope(opening_scope(&cli, &remembered).name().into());
    app.set_scope_selection(cli.scope_selection);
    app.set_show_sharpen_mask(cli.sharpen_mask);
    app.set_show_output_sharpen_mask(cli.output_sharpen_mask);
    show_overlays(&app, cli.clipping, &remembered);
    app.set_export_reveal_done(remembered.export_reveal_done);
    show_head(&app, &remembered);
    app.set_sync_shift_temperature(remembered.sync_shift.temperature);
    app.set_sync_shift_tint(remembered.sync_shift.tint);
    app.set_sync_shift_exposure(remembered.sync_shift.exposure);
    {
        let key = cli.proof.as_deref().unwrap_or(&remembered.proof_profile);
        let (choice, file) = match display::ProofProfile::from_key(key) {
            Some(display::ProofProfile::Space(s)) => (s.name().to_string(), String::new()),
            Some(display::ProofProfile::File(p)) => {
                ("File".to_string(), p.to_string_lossy().into_owned())
            }
            None => (export::Space::Srgb.name().to_string(), String::new()),
        };
        app.set_proof_profile(choice.as_str().into());
        crate::panel::viewport::set_proof_file(&app, &file);
        let intent = cli
            .proof_intent
            .as_deref()
            .and_then(display::ProofIntent::from_name)
            .or_else(|| display::ProofIntent::from_name(&remembered.proof_intent))
            .unwrap_or_default();
        app.set_proof_intent(intent.name().into());
        app.set_gamut_warning(cli.gamut_warning || remembered.gamut_warning);
        app.set_proofing(cli.proof.is_some());
    }
    // The monitor's profile, the flags' to open with over the
    // remembered one, and the monitors the system's color manager
    // offers for it.
    let monitors = {
        let key = if cli.no_display_profile {
            display::MonitorProfile::Srgb.key()
        } else if let Some(path) = &cli.display_profile {
            path.to_string_lossy().into_owned()
        } else {
            remembered.display_profile.clone()
        };
        let (choice, file) = if key == SYSTEM {
            (SYSTEM.to_string(), String::new())
        } else {
            match display::MonitorProfile::from_key(&key) {
                Some(display::MonitorProfile::File(p)) => {
                    (FILE.to_string(), p.to_string_lossy().into_owned())
                }
                Some(standard) => (standard.name().to_string(), String::new()),
                None => (SYSTEM.to_string(), String::new()),
            }
        };
        app.set_display_profile(choice.as_str().into());
        app.set_display_file(file.as_str().into());
        let monitors = display::system_monitors().unwrap_or_else(|e| {
            tracing::warn!(
                "{}: {e:#}; no display profile from it",
                display::SYSTEM_SOURCE
            );
            Vec::new()
        });
        let known: Vec<slint::SharedString> = monitors
            .iter()
            .filter(|m| m.profile.is_some())
            .map(|m| m.model.as_str().into())
            .collect();
        // A pin is kept as it is while its monitor is away.
        let pinned = remembered.monitor_pinned.as_str();
        app.set_monitor_follows(pinned.is_empty());
        let shown = if pinned.is_empty() {
            display::shown_monitor(&monitors, None, "").map(|m| m.model.as_str())
        } else {
            Some(pinned)
        };
        app.set_display_monitor(shown.unwrap_or_default().into());
        app.set_monitors(ModelRc::new(VecModel::from(known)));
        monitors
    };
    app.set_canvas_choice(render::canvas_choice(&remembered.canvas_color));
    crate::panel::crop::overlay::show(&app, &remembered);
    crate::panel::crop::show_aspects(&app, &remembered.crop_saved_aspects);
    app.set_one_section(remembered.one_section);
    app.set_strip_centered(remembered.strip_centered);
    app.set_filter_bar(remembered.filter_bar);
    crate::panel::strip_look::show(&app, remembered.strip_look);
    crate::panel::grid_look::show(&app, remembered.grid_look);
    crate::panel::filter_columns::show_tabs(&app, &remembered);
    app.set_actual_pixels(remembered.actual_pixels);
    app.set_keep_zoom(remembered.keep_zoom);
    crate::panel::viewport::show_zoom_prefs(&app, &remembered);
    app.set_camera_profiles_all(remembered.profiles_all_cameras);
    if remembered.curve_mode == PARAMETRIC {
        app.set_curve_mode(PARAMETRIC.into());
    }
    app.set_scopes(ModelRc::new(VecModel::from(
        scope::Scope::ALL
            .iter()
            .map(|s| slint::SharedString::from(s.name()))
            .collect::<Vec<_>>(),
    )));
    // The files' sidecars are not read here: the list lands through
    // `roots::open_listing` once the loop runs, each frame from its row
    // in the index where it has one, the rest read off the window's
    // thread. Until then the strip is empty.
    crate::cells::set_rows(&app, Vec::new());
    // The grid's geometry, from one place: the layout in the .slint
    // file and the arithmetic in `grid` read the same numbers.
    app.set_grid_gap(grid::GAP);
    app.set_grid_pad(grid::PAD);
    app.set_grid_label_full(grid::LABEL);
    app.set_meta_stars(meta::STARS as i32);
    app.set_grid_cell(grid::clamp_cell(
        cli.grid_cell.unwrap_or(remembered.grid_cell),
    ));
    app.set_wheel_resizes(remembered.grid_wheel);
    app.set_info_expanded(remembered.info_expanded);
    crate::panel::fields::set(&app, &remembered.metadata_fields);
    app.set_lightbox_across(crate::lightbox::held(remembered.lightbox_across));
    app.set_range_sample(crate::panel::viewport::sample_size(remembered.range_sample));
    // Library's grid at the start when the last run left it there, or
    // `--grid` asks; never over a file named, or a run its flags own.
    let flags_own = flags_own(&cli);
    let file_named = cli.path.as_ref().is_some_and(|p| p.is_file());
    app.set_grid_open(settings::opens_on_library(
        cli.grid,
        remembered.last_grid,
        file_named,
        flags_own,
    ));
    // `--hide-panels` puts all three away for this run, whatever the
    // last one left.
    crate::panes::show_folds(&app, &remembered, cli.hide_panels);
    crate::panes::show_strips(&app, &remembered, cli.hide_panels);
    let (filter, facets_wanted) = opening_filter(&cli, &remembered);
    let filtering = !filter.is_empty();
    app.global::<FilterState>()
        .set_text(filter.text.clone().into());
    app.set_reject_count(0);

    let preset_store = preset::Store::user();
    // The presets this build ships, put there the first time
    // there is a directory to put them in (`Store::seed`).
    if let Some(store) = &preset_store {
        store.seed();
    }
    let placement = if cli.sidecar_folder || remembered.shared.sidecars_in_folder {
        greycard_edit::Placement::Folder
    } else {
        greycard_edit::Placement::Beside
    };
    // What the command line asks of the first frame, applied to its
    // sidecar when the list lands and before it is opened.
    let preset_at_start_wanted = match &cli.preset {
        Some(name) if !files.is_empty() => match preset_store.as_ref().and_then(|s| s.find(name)) {
            Some(entry) => Some(entry.preset.clone()),
            None => anyhow::bail!("no preset called {name}"),
        },
        _ => None,
    };
    // `--develop-temperature` and `--exposure` are laid over the file's
    // edit when it is opened (`Overrides`, through `overrides_at_start`,
    // which names the frame once the list has landed and said which it
    // is).
    let overrides = overrides_of(&cli);
    let tweak_at_start: Option<crate::Tweak> = (preset_at_start_wanted.is_some()
        || !overrides.is_empty())
    .then(|| {
        let preset = preset_at_start_wanted;
        let placement = (!cli.no_sidecars).then_some(placement);
        Box::new(move |st: &mut State, i: usize| {
            if let Some(preset) = preset {
                // Written only where a save would be (`writable`).
                let placement = placement.filter(|_| crate::sidecars::file_writable(st, i));
                let st = &mut *st;
                let saved =
                    preset_at_start(&mut st.sidecars[i], None, &st.files[i], &preset, placement);
                // Written: the archive's copy is queued as any
                // save's is (§233).
                if saved {
                    crate::sync::after_save(st, i);
                }
            }
            if !overrides.is_empty() {
                st.launch.overrides_at_start = Some((i, overrides));
            }
        }) as crate::Tweak
    });

    if let Some(keys) = cli.keys.clone() {
        let _ = crate::capture::SNAPSHOT_KEYS.set(keys);
    }
    let state = Rc::new(Shared::new({
        let write_sidecars = !cli.no_sidecars;
        let xmp_sidecars = cli.xmp_sidecars || remembered.shared.xmp_sidecars;
        let cull_move_on = remembered.cull_move_on;
        let rating_key_clears = remembered.rating_key_clears;
        let (loupe_cull, show_developed) = (remembered.loupe_cull, remembered.cull_developed);
        let jpegs_apart = remembered.shared.jpegs_apart;
        let sort = remembered.sort.clone();
        let zoom = cli.zoom.max(0.0);
        let scope = opening_scope(&cli, &remembered);
        let show_mask = cli.show_mask.and_then(|i| i.checked_sub(1));
        let show_patch = cli.patch.and_then(|i| i.checked_sub(1));
        let store = greycard_ai::Store::user().ok();
        let lenses_declined = remembered.lenses_declined;
        let models_asked = remembered.models_asked;
        let screenshot = cli.screenshot.clone();
        let snapshot = cli.snapshot.clone();
        let panel_scroll = cli.panel_scroll;
        let snapshot_shown = cli
            .sheet
            .or(cli.tool)
            .or(cli.part)
            .or(cli.menu.map(crate::capture::Shown::Menu))
            .or(cli.press.map(crate::capture::Shown::Key));
        let export_presets = remembered.shared.export_presets.clone();
        let export_last_folder = remembered_folder(&remembered);
        let settings_file = if cli.snapshot.is_some() || cli.screenshot.is_some() {
            None
        } else {
            settings::path()
        };
        let presets = preset_store.as_ref().map(|s| s.list()).unwrap_or_default();
        let batch = cli.snapshot.is_some() || cli.screenshot.is_some();
        // Only a session someone is at deletes: never a capture or a
        // timing run, which have nobody to have confirmed. (An export
        // from the command line has no window: `headless`.)
        let scripted = scripted_start(&cli);
        let deletes_allowed = !scripted;
        let time_sharpen = cli.time_sharpen.map(|n| (n, None, Vec::new()));
        let time_clarity = cli.time_clarity.map(|n| (n, None, Vec::new()));
        let time_dehaze = cli.time_dehaze.map(|n| (n, None, Vec::new()));
        let time_texture = cli.time_texture.map(|n| (n, None, Vec::new()));
        let time_cull = cli.time_cull.map(|n| (n, Vec::new()));
        let time_select = cli.time_select.map(|n| (n, Vec::new(), Vec::new()));
        let time_scroll = cli
            .time_scroll
            .map(|n| crate::panel::browser::ScrollTiming::new(n, cli.time_scroll_by));
        let snapshot_placeholder = cli.snapshot_placeholder;
        let cull_develop = cli.cull_develop;
        let turn_at_start = cli.turn.filter(|q| q.rem_euclid(4) != 0);
        let awaiting_turn = cli.turn.is_some_and(|q| q.rem_euclid(4) != 0);
        let cull_key_at_start = cli.cull_key.clone();
        let ask_rejects = cli.ask_rejects || cli.move_rejects;
        let also_at_start = cli.also.clone();
        let move_rejects = cli.move_rejects;
        let cull_at_start = (cli.cull
            || cli.cull_compare.is_some()
            || cli.cull_key.is_some()
            || cli.time_cull.is_some()
            || cli.cull_develop
            || cli.ask_rejects
            || cli.move_rejects)
            .then(|| cli.cull_compare.unwrap_or(1));
        let recent = crate::panel::recent::Recent {
            open: None,
            folders: remembered.recent_folders.clone(),
            ..Default::default()
        };
        let tree = crate::tree::Tree::with_subfolders(remembered.folder_tree_subfolders)
            .with_made(remembered.made_folders.clone());
        let awaiting_index = !facets_wanted.is_empty();
        let mut st = State::empty(Vec::new(), &app);
        st.launch.tweak_at_start = tweak_at_start;
        st.launch.not_reopened = not_reopened;
        st.launch.show_mask = show_mask;
        st.launch.show_patch = show_patch;
        st.launch.screenshot = screenshot;
        st.launch.snapshot = snapshot;
        st.launch.panel_scroll = panel_scroll;
        st.launch.snapshot_shown = snapshot_shown;
        st.window.batch = batch;
        st.launch.time_sharpen = time_sharpen;
        st.launch.time_clarity = time_clarity;
        st.launch.time_dehaze = time_dehaze;
        st.launch.time_texture = time_texture;
        // `--before-after`: the view on from the start, its Original
        // asked for once the first develop is all in.
        if let Some(layout) = cli.before_after.as_deref() {
            st.develop.beside.on = true;
            app.set_beside_on(true);
            app.set_beside_split(layout == "split");
        }
        st.launch.time_cull = time_cull;
        st.launch.time_select = time_select;
        st.launch.time_scroll = time_scroll;
        st.launch.snapshot_placeholder = snapshot_placeholder;
        st.launch.cull_develop = cull_develop;
        st.launch.turn_at_start = turn_at_start;
        st.launch.awaiting_turn = awaiting_turn;
        st.launch.cull_key_at_start = cull_key_at_start;
        st.launch.ask_rejects = ask_rejects;
        st.launch.also_at_start = also_at_start;
        st.launch.move_rejects = move_rejects;
        st.launch.cull_at_start = cull_at_start;
        st.launch.awaiting_index = awaiting_index;
        st.launch.facets_wanted = facets_wanted;
        st.window.write_sidecars = write_sidecars;
        st.window.xmp_sidecars = xmp_sidecars;
        st.window.placement = placement;
        st.window.lens_on_new = remembered.shared.lens_on_new;
        st.window.default_preset = remembered.shared.default_preset.clone();
        st.window.read_starts(preset_store.as_ref());
        st.window.author = remembered.shared.author.clone();
        st.window.copyright = remembered.shared.copyright.clone();
        // The fields as the file has them, so a close of the sheet
        // before any opening takes nothing away.
        app.set_settings_author(st.window.author.as_str().into());
        app.set_settings_copyright(st.window.copyright.as_str().into());
        st.window.settings_file = settings_file;
        st.window.deletes_allowed = deletes_allowed;
        st.launch.scripted = scripted;
        st.launch.owned = crate::open_note::scripted(&cli) || cli.cull_develop;
        st.sheets.lenses_declined = lenses_declined;
        st.sheets.models.asked = models_asked;
        st.work.export_presets = export_presets;
        st.work.export_last_folder = export_last_folder;
        crate::panel::export_profiles::remember_at_start(
            &mut st,
            &app,
            remembered.export_profiles.clone(),
        );
        crate::panel::edit_in::set_apps(&app, &mut st.work.edit_in, remembered.edit_in.clone());
        st.culling.cull_move_on = cull_move_on;
        st.culling.rating_key_clears = rating_key_clears;
        crate::panel::cull::take_remembered_mode(&mut st, loupe_cull, show_developed);
        // `--cull-developed`, over whatever the last run left.
        if cli.cull_developed {
            st.culling.show_developed = true;
            st.launch.cull_at_start = None;
            st.launch.developed_at_start = true;
        }
        st.views.jpegs_apart = jpegs_apart;
        st.views.sort = sort;
        st.views.filter = filter;
        st.views.filter_columns =
            crate::panel::filter_columns::columns_from(&remembered.filter_columns);
        st.views.recent = recent;
        st.views.tree = tree;
        st.develop.zoom = zoom;
        st.develop.fill = remembered.zoom_fill;
        st.develop.mat = remembered.mat;
        st.develop.scope = scope;
        app.set_depth_offered(greycard_engine::ai::depth_offered(store.as_ref()));
        st.develop.depth_in_store = store.as_ref().is_some_and(|s| s.have(&greycard_ai::DEPTH));
        st.develop.store = store;
        crate::panel::mask::show_missing(&st, &app);
        st.develop.monitors = monitors;
        st.develop.presets = presets;
        st.develop.preset_store = preset_store;
        st.develop.preset_favorites = remembered.preset_favorites.clone();
        st.develop.preset_folds = remembered.preset_folds.clone();
        crate::panel::preset_list::prune(&mut st);
        crate::panel::crop::take_settings(&mut st, &remembered);
        st.develop.fill_choice =
            greycard_edit::retouch::FillChoice::from_name(&remembered.fill_choice);
        crate::panel::mask::take_settings(&mut st, &remembered);
        st
    }));
    app.set_compare_tiles(ModelRc::from(state.borrow().culling.compare_tiles.clone()));
    // The export queue the last session left: shown, never run. A
    // snapshot or a batch run reads it and leaves the file alone.
    {
        let mut st = state.borrow_mut();
        let write = st.window.settings_file.is_some();
        crate::panel::export_queue::open_at_launch(
            &mut st,
            &app,
            settings::path().as_deref(),
            write,
        );
    }
    // `--sheet lightroom`: the catalog its sheet opens on.
    if let Some(catalog) = &cli.lightroom {
        let mut st = state.borrow_mut();
        st.lightroom.catalog = Some(catalog.clone());
        st.lightroom.seed = cli.root.clone();
    }
    // `--sheet import`: the sheet shows what the import flags name.
    if import_sheet {
        let mut st = state.borrow_mut();
        st.import.source = cli.import.clone();
        st.import.destination = cli.to.clone();
        st.import.backup = cli.backup.clone();
        if cli.name.is_some() || cli.subfolder.is_some() {
            st.import.filled = true;
            app.set_import_name(cli.name.clone().unwrap_or("{name}".into()).into());
            app.set_import_subfolder(cli.subfolder.clone().unwrap_or_default().into());
        }
    }
    // The settings sheet's two, as this run has them: the flags'
    // over the file's.
    app.set_sidecar_placement(
        crate::panel::prefs::placement_name(state.borrow().window.placement).into(),
    );
    app.set_xmp_sidecars(state.borrow().window.xmp_sidecars);
    app.set_cull_move_on(state.borrow().culling.cull_move_on);
    app.set_rating_key_clears(state.borrow().culling.rating_key_clears);
    crate::window_fit::menu_bar::show_kept(&app, remembered.menu_bar_shown);
    // The browser's list under the filter asked for, the files it
    // hides left out of the strip and the grid; and the chips, which
    // count the folder whether or not anything is filtered.
    if filtering {
        rebuild_browser(&mut state.borrow_mut(), &app);
    } else {
        show_filter(&state.borrow(), &app);
    }
    show_presets(&state.borrow(), &app);
    // A snapshot of the grid waits for the pictures its cells show,
    // and one that never comes would hold it until it is killed.
    if cli.snapshot.is_some() {
        let (state, app_weak) = (Rc::downgrade(&state), app.as_weak());
        slint::Timer::single_shot(crate::panel::browser::GRID_WAIT, move || {
            if let (Some(state), Some(app)) = (state.upgrade(), app_weak.upgrade()) {
                crate::panel::browser::give_up_on_grid(&mut state.borrow_mut(), &app);
            }
        });
    }

    // Results come back to the UI thread through the event loop, the
    // thumbnails in batches: one call a picture, and a warm folder of
    // twenty thousand kept the window from drawing until the last.
    let worker = {
        let app_weak = app.as_weak();
        Worker::batched(move |outcome| {
            let app_weak = app_weak.clone();
            let _ = slint::invoke_from_event_loop(move || {
                if let Some(app) = app_weak.upgrade() {
                    deliver(&app, outcome);
                }
            });
        })
    };
    // A removal the card is still short of once the engine has let go
    // of what it can has the window lend its pictures (issue 310).
    worker.set_window_card(std::sync::Arc::new(crate::panel::card_loan::Lender::new(
        app.as_weak(),
    )));
    let worker = Rc::new(worker);
    // The thumbnail cache, before the first thumbnail is asked for. A
    // cap of zero is the cache off, and the cache is still handed over
    // so the Settings sheet can show and clear what an earlier run
    // left in it.
    match greycard_library::Thumbs::user(crate::panel::prefs::cap_bytes(remembered.thumb_cache_mb))
    {
        Ok(cache) => {
            // The local previews beside the thumbnails, under a cap of
            // their own.
            let cache = cache.with_previews(
                crate::previews::SIZE,
                crate::panel::prefs::cap_bytes(remembered.preview_cache_mb),
            );
            tracing::info!(
                "thumbnail cache {} ({}; previews {})",
                cache.root().display(),
                match remembered.thumb_cache_mb {
                    0 => "off".to_string(),
                    mb => format!("cap {mb} MB"),
                },
                match remembered.preview_cache_mb {
                    0 => "none".to_string(),
                    mb => format!("cap {mb} MB"),
                }
            );
            worker.set_thumb_cache(Some(cache));
        }
        Err(e) => tracing::warn!("no thumbnail cache: {e}"),
    }
    // The culling loupe reads the local previews the pool makes, and
    // makes one from a camera picture it decoded anyway.
    state
        .borrow()
        .culling
        .prefetch
        .set_previews(worker.previews());
    // The roots: the command line's for this run, else the ones kept
    // beside the library, read with the files above.
    {
        let mut st = state.borrow_mut();
        // The collections, kept beside the library whatever the roots,
        // into the sidebar's model the window already holds.
        if let Some(path) = &library_path {
            st.views.collections =
                crate::collections::Store::load(crate::collections::Store::dir_beside(path));
            crate::panel::collections::carry_recent(&mut st, &remembered.recent_collections);
            crate::panel::collections::show(&st, &app);
            // The stacks, in their folder among the collections.
            let stacks =
                greycard_library::stacks::dir_in(&crate::collections::Store::dir_beside(path));
            st.views.stacks = crate::panel::stacks::load(&app, stacks);
            // Both carried beside their frames, for another machine.
            if !cli.no_sidecars {
                crate::panel::carried::attach(&mut st, path);
            }
        }
        st.views.library.poll_every = crate::roots::poll_every(remembered.network_poll_minutes);
        if cli.roots.is_empty() {
            if let Some((file, read)) = roots_kept {
                match read {
                    Ok(roots) => {
                        st.views.library.roots = roots;
                        st.views.library.file = Some(file);
                    }
                    // Kept as it is: with no file to save to, nothing
                    // is written over it this session.
                    Err(e) => tracing::warn!("library: roots not read: {e}"),
                }
            }
        } else {
            for dir in &cli.roots {
                if let Err(e) = st.views.library.roots.add(dir) {
                    tracing::warn!("--roots: {e}");
                }
            }
        }
        if !cli.roots.is_empty() || cli.all_roots {
            st.views.library.wanted = Some(crate::roots::View::Roots(None));
            // A capture waits for the view, not the folder under it.
            st.views.library.awaiting = st.window.batch;
        } else if let Some(start) = start_view {
            await_view(&mut st, start, last_file.as_deref());
        }
    }
    // The launch's folder, the command line's or the last one's, is
    // named in the pane and put at the front of Recently opened when
    // its list lands through the browser's open (`open_loaded`), as
    // any other folder is; the pane is named empty until then.
    crate::panel::recent::show(&state.borrow(), &app);
    match library_path {
        Some(path) => {
            let app_weak = app.as_weak();
            // Known from here, so the launch's own folder can take its
            // rows from the index before the indexer has said it is
            // open; a file that is not there yet is a read that fails
            // and the sidecars read instead.
            state.borrow_mut().views.index_path = Some(path.clone());
            let started = crate::library::Indexer::start(path, move |told| {
                let app_weak = app_weak.clone();
                let _ = slint::invoke_from_event_loop(move || {
                    if let Some(app) = app_weak.upgrade() {
                        crate::library::told(&app, told);
                    }
                });
            });
            let mut st = state.borrow_mut();
            match started {
                Ok(indexer) => {
                    indexer.set_lightroom_takes(st.window.sidecars());
                    st.views.index = Some(indexer);
                    crate::library::index_open_folder(&mut st, None);
                    // After the open folder's own pass is asked for,
                    // so that one goes first.
                    crate::roots::start(&mut st, &app);
                }
                Err(e) => {
                    tracing::warn!("no library index: the indexer did not start: {e}");
                    st.launch.awaiting_index = false;
                    st.views.library.awaiting = false;
                    // No view of the roots will come to take the
                    // launch's folder's place.
                    st.views.library.wanted = None;
                }
            }
            crate::panel::cull::show_filter(&st, &app);
            crate::roots::show(&st, &app);
        }
        None => {
            tracing::warn!("no data directory for the library index; the facets are off");
            let mut st = state.borrow_mut();
            st.launch.awaiting_index = false;
            st.views.library.awaiting = false;
            st.views.library.wanted = None;
        }
    }
    app.set_mask_handles(ModelRc::from(state.borrow().develop.mask_handles.clone()));
    app.set_mask_line_angles(ModelRc::from(
        state.borrow().develop.mask_line_angles.clone(),
    ));
    app.set_mask_line_curves(ModelRc::from(
        state.borrow().develop.mask_line_curves.clone(),
    ));
    app.set_mask_boxes(ModelRc::from(state.borrow().develop.mask_boxes.clone()));
    app.set_mask_picks(ModelRc::from(state.borrow().develop.mask_picks.clone()));
    app.set_person_boxes(ModelRc::from(state.borrow().develop.person_boxes.clone()));
    app.set_patch_handles(ModelRc::from(state.borrow().develop.patch_handles.clone()));
    app.set_guide_kept(ModelRc::from(state.borrow().develop.guide_kept.clone()));
    // The start's profile listing is awaited: no profile is said
    // missing before it is shown.
    state.borrow_mut().develop.profiles_kept.awaiting = warming;
    state.borrow_mut().develop.looks_kept.awaiting = walking;
    install_callbacks(&app, state.clone(), worker.clone());
    // What this machine runs, for the models' list and their offer,
    // asked on a thread now rather than when either is wanted.
    let quiet = state.borrow().window.batch || state.borrow().launch.scripted;
    if !quiet && state.borrow().develop.store.is_some() {
        crate::panel::models::probe(&mut state.borrow_mut(), &app);
    }
    crate::preparing::install(&app);
    // The keys as the user bound them, once the handler and the sheet
    // are wired.
    crate::keys::load(&app, &remembered.keys);
    // The way round the window, once: where the library is and where
    // the keys are, which two testers looked for.
    if first_run && !state.borrow().window.batch {
        app.set_status(first_run_line().into());
    }
    // The pane's entry from what the last check found, and this
    // launch's check if a day has gone.
    crate::update::start(&app, state.borrow().window.batch, &remembered.update);
    // Ops on the CPU for a lost GPU: the top bar says so, with the GPU
    // to ask for again unless the ask already failed once (`gpu_lost`).
    crate::gpu_lost::offer_gpu_again(
        &app,
        crate::gpu_lost::offer(cli.cpu_ops, cli.after_device_loss, cli.gpu_retried),
    );
    if crate::gpu_lost::no_run_ahead_after(cli.after_device_loss, cli.gpu_retried) {
        greycard_ai::runtime::HELD.put_ahead_off("the card was lost before this start");
    }

    // Frames drawn, said in the log on a timer from launch: a report
    // of a GPU or memory kept busy by an idle window names the cause.
    let _frame_count = crate::panel::stall::count_frames(&app, &state);
    // The viewport is rendered inside Slint's frame, on its device.
    {
        let timing = std::env::var_os("GREYCARD_UI_TIMING").is_some();
        let cpu_ops = cli.cpu_ops;
        let state = state.clone();
        let app_weak = app.as_weak();
        app.window()
            .set_rendering_notifier(move |phase, api| match phase {
                slint::RenderingState::RenderingSetup => {
                    // Slint's device and surface are made: from here our
                    // own handler and GPU code run, and nothing that
                    // fails is a driver refusing the device
                    // (`software_start`).
                    crate::software_start::setup_begun();
                    // The interface's re-encoding, before the first
                    // frame's clear is worked out (the renderer does
                    // that before BeforeRendering).
                    #[cfg(target_os = "macos")]
                    if let Some(app) = app_weak.upgrade() {
                        crate::layer_space::prepare(&app, &state.borrow().develop.monitors);
                    }
                    if let slint::GraphicsAPI::WGPU30 { device, queue, .. } = api {
                        // Once per renderer, on its first frame drawn
                        // (a surface texture acquired): the line a "black
                        // viewport" report needs.
                        // It is kept for a report's GPU field too.
                        let info = device.adapter_info();
                        let gpu = report::gpu_line(&info);
                        tracing::info!("gpu: {gpu}");
                        // With no GPU the window draws in software, and
                        // the ops' shaders there take minutes a frame
                        // where their CPU paths take seconds: the ops
                        // go to the CPU, and the status line says so
                        // at the start and once the first develop lands.
                        let in_software = drawing.in_software(info.device_type);
                        // Before the worker has the device: from then
                        // on a resize can race its submits, which
                        // wgpu's own handler would make a panic.
                        crate::gpu_errors::install(device, app_weak.clone());
                        #[cfg(feature = "testing")]
                        crate::gpu_errors::resize_during_start(app_weak.clone());
                        // And a lost device's callback: the quit and the
                        // start again (`gpu_lost`).
                        let teller =
                            WORKER.with(|w| w.borrow().as_ref().map(|w| w.gpu_lost_teller()));
                        if let Some(teller) = teller {
                            crate::gpu_lost::install(device, cpu_ops, teller);
                        }
                        let mut st = state.borrow_mut();
                        if let Some(app) = app_weak.upgrade() {
                            let lines = drawing.lines(info.device_type, &info.name);
                            crate::adapter::show(&app, &mut st, lines, &gpu);
                        }
                        st.develop.gpu = Some(gpu);
                        let mut renderer = Renderer::new(device, queue);
                        // The shader's variants for the kind of edit,
                        // built behind the frames. The window's tests
                        // draw through the full shader, as every
                        // `Renderer::new` of theirs does: the same
                        // picture whatever the timing, which the
                        // viewport's own tests hold every variant to.
                        // `GREYCARD_SHADER_VARIANTS` overrides the window's
                        // choice, to tell a driver's fault apart.
                        renderer.set_variant_build(if cfg!(test) {
                            crate::render::VariantBuild::Off
                        } else {
                            variant_build_said()
                        });
                        st.develop.renderer = Some(renderer);
                        st.develop.lut_for = None;
                        // The engine's GPU ops run on the same device,
                        // so what they leave is the viewport's. Handed
                        // over before the first file opens, so its
                        // develop runs there too.
                        if crate::adapter::lend_device(in_software, cpu_ops) {
                            st.develop.held_in_full = held_in_full_said(&info);
                            WORKER.with(|w| {
                                if let Some(w) = &*w.borrow() {
                                    w.set_gpu(device, queue);
                                }
                            });
                        } else if cpu_ops && !in_software {
                            tracing::info!("engine ops on the CPU (--cpu-ops)");
                        }
                    } else {
                        tracing::error!("gpu: not wgpu 30 ({api:?}); the viewport cannot render");
                        state.borrow_mut().develop.gpu = Some(format!("not wgpu 30 ({api:?})"));
                    }
                    // Past the GPU's setup, whatever the API: the device
                    // made, the viewport's pipelines built, and the worker
                    // handed the device, so a driver crashing in any of it,
                    // or an error of wgpu's panicking (`gpu_errors`), is
                    // the GPU marker's; nothing above opens a frame, so
                    // the restored one is noted only now (`open_note`).
                    crate::gpu_marker::device_made();
                    crate::open_note::device_made();
                    // The file to start on, now that the worker knows
                    // where to develop. From the event loop rather than
                    // here: the select borrows the state this holds.
                    // As a row of the browser, which may be filtered.
                    // A file the filter hides opens the nearest one
                    // shown; a filter that hides them all says so, and
                    // ends a batch run that would wait for a picture.
                    // What the Finder sent before now, which a
                    // launch by double-click did, over the folder the
                    // settings remembered; and from here on, whatever
                    // it sends is opened as it comes.
                    let from_finder = {
                        let app_weak = app_weak.clone();
                        finder::ready(move |paths| {
                            let (Some(app), Some(state), Some(worker)) = (
                                app_weak.upgrade(),
                                STATE.with(|s| s.borrow().clone()),
                                WORKER.with(|w| w.borrow().clone()),
                            ) else {
                                return;
                            };
                            crate::panel::handed::open(&state, &app, &worker, &paths);
                        })
                    };
                    let row = {
                        let mut st = state.borrow_mut();
                        st.launch.setup_ran = true;
                        let at_start = st.launch.select_at_start.take();
                        at_start.filter(|_| from_finder.is_empty()).map(|i| {
                            row_of(&st, i).or_else(|| cull::nearest_row(&st.views.shown, i))
                        })
                    };
                    if !from_finder.is_empty() {
                        let app_weak = app_weak.clone();
                        slint::Timer::single_shot(std::time::Duration::ZERO, move || {
                            let (Some(app), Some(state), Some(worker)) = (
                                app_weak.upgrade(),
                                STATE.with(|s| s.borrow().clone()),
                                WORKER.with(|w| w.borrow().clone()),
                            ) else {
                                return;
                            };
                            crate::panel::handed::open(&state, &app, &worker, &from_finder);
                        });
                    }
                    match row {
                        Some(Some(row)) => {
                            let app_weak = app_weak.clone();
                            slint::Timer::single_shot(std::time::Duration::ZERO, move || {
                                if let (Some(app), Some(state)) =
                                    (app_weak.upgrade(), STATE.with(|s| s.borrow().clone()))
                                {
                                    // With `--also`'s Ctrl+clicks.
                                    crate::panel::browser::open_at_start(&state, &app, row);
                                }
                            });
                        }
                        Some(None) => {
                            if let Some(app) = app_weak.upgrade() {
                                app.set_status(filter::nothing_shown().into());
                            }
                            tracing::warn!("no frames pass the filter");
                            let mut st = state.borrow_mut();
                            if st.window.batch {
                                st.launch.failed = true;
                                let _ = slint::quit_event_loop();
                            }
                        }
                        None => {}
                    }
                }
                slint::RenderingState::BeforeRendering => {
                    crate::panel::stall::frame_drawn(std::time::Instant::now());
                    // Checked again here, for a choice moved another way
                    // than `display-changed`; that frame's clear is the
                    // old one, the next frame's the new.
                    #[cfg(target_os = "macos")]
                    if let Some(app) = app_weak.upgrade() {
                        crate::layer_space::prepare(&app, &state.borrow().develop.monitors);
                    }
                    // On a lost device the viewport draws nothing until
                    // the quit the loss asked for.
                    if crate::gpu_lost::lost() {
                        return;
                    }
                    let Some(app) = app_weak.upgrade() else {
                        return;
                    };
                    let started = std::time::Instant::now();
                    let mut st = state.borrow_mut();
                    let st = &mut *st;
                    // A frame drawn while a folder's pictures come,
                    // for the run's line in the log.
                    if let Some(run) = st.views.thumb_run.as_mut() {
                        run.frame();
                    }
                    // The first frame to draw the rows on screen with
                    // their pictures, and how long since the folder
                    // opened. Asked for no longer than a snapshot waits
                    // for the grid: a view that never says what it
                    // shows is not asked about at every frame after.
                    if let Some(at) = st.views.fill_clock {
                        if crate::panel::browser::screen_filled(st, &app) {
                            tracing::info!(
                                "thumbnails: the rows on screen drawn with their pictures \
                                 {:.2} s from the folder's open",
                                at.elapsed().as_secs_f64()
                            );
                            st.views.fill_clock = None;
                            st.views.fill_over = true;
                        } else if at.elapsed() > crate::panel::browser::GRID_WAIT {
                            st.views.fill_clock = None;
                            st.views.fill_over = true;
                        }
                    }
                    // From the rows on screen, not the whole folder: a
                    // cold root's far frames come only with a scroll.
                    let pictures_in = st.views.fill_over;
                    if let Some(timing) = st.launch.time_scroll.as_mut() {
                        timing.before_frame(pictures_in, &app);
                    }
                    // The first frame to show the all-roots view, or a
                    // list merged, and how long since it was asked for.
                    if let Some((at, what)) = st.views.library.painted.take() {
                        tracing::info!(
                            "library: on screen {:.0} ms after {what}",
                            at.elapsed().as_secs_f64() * 1e3
                        );
                    }
                    crate::panel::viewport::glide_step(st, &app);
                    let Landing {
                        pending,
                        loupe,
                        kind,
                    } = land_pending(st, &app);
                    if loupe {
                        cull_frame(st, &app, &state);
                        return;
                    }
                    // The frame on show: the crop, or the turned source's
                    // bounds while cropping. A change of size re-centers.
                    // A row under the pointer shows its state instead.
                    let panel = read_edit(&app, &st.develop.edit, st.develop.target);
                    let edit = view_edit(st, &panel);
                    let handles = patch_handles(st, &app, &edit);
                    sync_rows(&st.develop.patch_handles, handles);
                    // The guide's kept stroke follows the view.
                    crate::panel::crop::show_guide_kept(st, &app);
                    // The filmstrip's picture of this file follows its turns.
                    if let Some(i) = st.current
                        && st.views.thumb_base.get(i).is_some_and(|b| b.is_some())
                        && crate::rows::is_loaded(st, i)
                    {
                        let (turns, flip) = panel.geometry.shown_turns(st.sidecar(i).turn);
                        if st.views.thumb_shown[i] != Some((turns, flip)) {
                            show_thumb(st, &app, i, turns, flip);
                        }
                    }
                    // The frame on show, laid out (`viewport::frame_on_show`).
                    let crate::panel::viewport::OnShow {
                        source: (sw, sh),
                        lag,
                        frame,
                    } = crate::panel::viewport::frame_on_show(st, &app, &edit, &panel);
                    // A focus point that came with this develop, after
                    // the zoom key went to 1:1 about the middle.
                    crate::panel::viewport::focus_arrived(st, &app);
                    if app.get_original_on() != st.develop.original.on {
                        app.set_original_on(st.develop.original.on);
                    }
                    let (white_key, white) = picture::white_shown(st, &app);
                    let (vw, vh) = (
                        app.get_view_width().max(1) as u32,
                        app.get_view_height().max(1) as u32,
                    );
                    st.develop.crop_mode = app.get_crop_mode();
                    let zoom = effective_zoom(st, vw, vh);
                    // What the view shows, for the worker's next
                    // develop to sharpen first.
                    WORKER.with(|w| {
                        if let Some(w) = &*w.borrow() {
                            crate::panel::viewport::tell_seen(st, &app, zoom, w);
                            crate::panel::edit::full_when_due(st, &app, w);
                            crate::panel::edit::film_light_when_due(st, &app, w, &panel);
                        }
                    });
                    crate::panel::mask::tool_down(st, &app);
                    // The readout, from the one place the zoom is settled
                    // per frame, so it cannot go stale.
                    let label = zoom_label(
                        st.develop.zoom_glide.map_or(st.develop.zoom, |g| g.asked),
                        crate::panel::viewport::fills(st),
                    );
                    if app.get_zoom_text() != label {
                        app.set_zoom_text(label);
                    }
                    crate::panel::viewport::show_zoom_mode(st, &app, vw, vh);
                    // The brush's size on the view, per unit of the width.
                    app.set_brush_scale(sw * zoom / app.window().scale_factor());
                    // A picture pixel's side on the view, for the color
                    // pick's square.
                    app.set_pick_scale(zoom / app.window().scale_factor());
                    // The chosen patch's shape on the view, while the
                    // Retouch tab shows: its edge, and where its
                    // feather begins.
                    let (edge, feather) = shown_outlines(st, &app, &edit);
                    if app.get_patch_outline() != edge {
                        app.set_patch_outline(edge.into());
                    }
                    // Where a heal or clone takes from, drawn as its edge is.
                    let from = source_outline(st, &app, &edit);
                    if app.get_patch_source_outline() != from {
                        app.set_patch_source_outline(from.into());
                    }
                    // Those whose fills are still to come, on any tab.
                    let waiting = pending_outlines(st, &app, &edit);
                    if app.get_pending_outline() != waiting {
                        app.set_pending_outline(waiting.into());
                    }
                    if app.get_patch_feather_outline() != feather {
                        app.set_patch_feather_outline(feather.into());
                    }
                    // Whether the Fill's strokes wait here, per frame,
                    // so no way the frame or the tool changed leaves
                    // Generate lit for strokes that are not here.
                    let waiting = crate::panel::painted::waiting(st);
                    if app.get_fill_painted() != waiting {
                        app.set_fill_painted(waiting);
                    }
                    show_shape(st, &app, &edit);
                    crate::panel::mask::show_failed(st, &app, &edit);
                    let chosen = chosen_shape(st, &app, &edit);
                    // An object's boxes and picks, or a sky's picks:
                    // the chosen one's, or, with the tool in hand, the
                    // one it adds to.
                    let object = match &st.develop.placing {
                        Some(p) => p.component.and_then(|c| {
                            edit.adjustments
                                .get(p.index)
                                .and_then(|a| a.mask.components.get(c))
                        }),
                        None => chosen.as_ref(),
                    }
                    .filter(|_| source_known(st))
                    .and_then(|c| match &c.shape {
                        Shape::Object { picks, boxes, .. } => Some((picks, boxes.as_slice())),
                        Shape::Sky { picks } => Some((picks, &[][..])),
                        _ => None,
                    });
                    let (boxes, picks) = match object {
                        Some((picks, boxes)) => (
                            boxes
                                .iter()
                                .map(|b| {
                                    let (x0, y0) = source_to_view(st, &app, b[0][0], b[0][1]);
                                    let (x1, y1) = source_to_view(st, &app, b[1][0], b[1][1]);
                                    MaskBox {
                                        x: x0.min(x1),
                                        y: y0.min(y1),
                                        w: (x1 - x0).abs(),
                                        h: (y1 - y0).abs(),
                                    }
                                })
                                .collect(),
                            picks
                                .iter()
                                .map(|k| {
                                    let (x, y) = source_to_view(st, &app, k.pos[0], k.pos[1]);
                                    MaskPick {
                                        x,
                                        y,
                                        positive: k.positive,
                                    }
                                })
                                .collect(),
                        ),
                        None => (Vec::new(), Vec::new()),
                    };
                    sync_rows(&st.develop.mask_boxes, boxes);
                    sync_rows(&st.develop.mask_picks, picks);
                    let people = crate::panel::parts::boxes(st, &app);
                    sync_rows(&st.develop.person_boxes, people);
                    let st = &mut *st;
                    let mut locals =
                        picture::masks_shown(st, &app, &edit, sh / sw.max(1.0), white_key);
                    let past = crate::panel::corners::frame(st, &app, &edit, frame);
                    // Those asked for and not yet answered, in their
                    // rows and on the status line: after the asks, so a
                    // shape just added says so on this frame.
                    crate::panel::mask::show_pending(st, &app, &edit);
                    // A screenshot waits for the masks asked for.
                    // A snapshot waits for the develop; one of the
                    // grid waits for the pictures the grid shows, or
                    // it would catch a sheet of empty cells.
                    let quiet = nothing_to_come(st) && grid_filled(st, &app);
                    // A timed run waiting on the Original beside the edit
                    // starts on the frame after it went up.
                    if pending.is_none() && crate::panel::beside::take_landed(st) {
                        time_moves(st, &app);
                    }
                    // A timed slider move is sent as its frame starts.
                    if pending.is_some() {
                        time_moves(st, &app);
                        // The frame that shows the frame the key
                        // landed on: the switch's time, for the log
                        // and `--time-select`.
                        if let Some(at) = st.views.selected_at.take() {
                            let ms = at.elapsed().as_secs_f64() * 1e3;
                            tracing::debug!("select to develop: {ms:.1} ms");
                            let row = st
                                .current
                                .and_then(|c| cull::row_of_shown(&st.views.shown, c));
                            let count = st.views.shown.len();
                            time_select(&mut st.launch.time_select, &app, ms, row, count);
                        }
                        // `--snapshot-placeholder`: the capture is
                        // taken and the develop it stood in for has
                        // landed, so the run ends here rather than in
                        // the middle of that develop.
                        if st.launch.snapshot_placeholder
                            && st.launch.snapshot.is_none()
                            && st.window.batch
                        {
                            let _ = slint::quit_event_loop();
                        }
                        // And, before it is taken: on to the next
                        // frame, from the event loop, so the capture
                        // is of its camera picture standing in for its
                        // develop rather than of this develop.
                        if st.launch.snapshot_placeholder && st.launch.snapshot.is_some() {
                            let app_weak = app.as_weak();
                            slint::Timer::single_shot(
                                std::time::Duration::from_millis(100),
                                move || {
                                    if let Some(app) = app_weak.upgrade() {
                                        app.invoke_step(1, false);
                                    }
                                },
                            );
                        }
                    }
                    show_source_shape(st, &app);
                    if app.get_crop_mode() {
                        // An aspect held on the panel draws its box,
                        // though the edit and the picture keep theirs
                        // until the crop is touched.
                        if app.get_aspect_held() {
                            let held = crate::panel::crop::read_geometry(&app);
                            show_crop_on_view(st, &app, &held);
                        } else {
                            show_crop_on_view(st, &app, &edit.geometry);
                        }
                    } else if edit.geometry.past_edge {
                        // Out of crop mode a frame let past the edge
                        // marks the stretches of its edge that are.
                        show_crop_on_view(st, &app, &edit.geometry);
                    }
                    let (tone, look) = picture::finish_shown(st, &app, &edit, kind);
                    // The picture on the GPU is the open frame's develop:
                    // until it is, the curve editor takes no histogram
                    // of it.
                    let own = crate::panel::viewport::own_develop(st).is_some();
                    // Show focus: what lies in the lens blur's focus range,
                    // after the masks.
                    let focus_shown =
                        crate::panel::lens_blur::focus_shown(st, &app, &edit, &mut locals);
                    let Some(renderer) = st.develop.renderer.as_mut() else {
                        return;
                    };
                    sync_display(
                        &mut st.develop.lut_for,
                        &mut st.develop.encoded_lut_for,
                        &st.develop.monitors,
                        &app,
                        renderer,
                    );
                    renderer.set_look(look.as_ref());
                    // A shape's row under the pointer: that shape alone.
                    let lit_shape =
                        crate::panel::mask::lit_shape(&app, st.develop.target, &mut locals);
                    let mut view = develop_view(
                        &app,
                        &edit,
                        Drawn {
                            zoom,
                            center: st.develop.center,
                            target: st.develop.target,
                            source: (sw, sh),
                            frame,
                            white,
                            locals,
                            kind,
                            tone,
                            lag,
                            past,
                        },
                    );
                    if focus_shown.is_some() {
                        view.show_mask = focus_shown;
                    }
                    if lit_shape.is_some() {
                        view.show_mask = lit_shape;
                    }
                    // The navigator's rectangle: what the view shows of
                    // the frame, as fractions of it.
                    {
                        let (fw, fh) = (frame.size.0.max(1.0), frame.size.1.max(1.0));
                        let (shown_w, shown_h) = (vw as f32 / zoom, vh as f32 / zoom);
                        let partial = shown_w < fw - 0.5 || shown_h < fh - 0.5;
                        app.set_nav_partial(partial);
                        if partial {
                            let left = ((st.develop.center.0 - shown_w / 2.0) / fw).clamp(0.0, 1.0);
                            let top = ((st.develop.center.1 - shown_h / 2.0) / fh).clamp(0.0, 1.0);
                            let right =
                                ((st.develop.center.0 + shown_w / 2.0) / fw).clamp(0.0, 1.0);
                            let bottom =
                                ((st.develop.center.1 + shown_h / 2.0) / fh).clamp(0.0, 1.0);
                            app.set_nav_left(left);
                            app.set_nav_top(top);
                            app.set_nav_width(right - left);
                            app.set_nav_height(bottom - top);
                        }
                    }
                    let (texture, drew) = renderer.render(vw, vh, &view);
                    crate::panel::time_drag::frame(pending.is_some());
                    if drew {
                        crate::panel::drag::drawn(st.develop.drawn_generation, |done| {
                            renderer.when_done(done)
                        });
                    }
                    if let Some(at) = st.develop.turn_pressed.take() {
                        tracing::info!(
                            "turn: on screen {:.0} ms after the key, the develop there read \
                             through {lag} quarter turns",
                            at.elapsed().as_secs_f64() * 1e3
                        );
                    }
                    // The scopes weighed by the chosen adjustment's
                    // mask, when the panel's selection toggle asks and
                    // there is a mask to weigh by.
                    let selection = st
                        .develop
                        .target
                        .filter(|&k| view.locals.get(k).is_some_and(|l| !l.mask.is_empty()));
                    app.set_scope_mask_active(selection.is_some());
                    let weigh_by = selection.filter(|_| app.get_scope_selection());
                    let vector_zoom = if app.get_vector_zoom() { 2 } else { 1 };
                    let (bins, mut in_flight) =
                        renderer.analyze_with_zoom(&view, st.develop.scope, weigh_by, vector_zoom);
                    // Folded away, the head shows no scope and no
                    // lamp: the bins are not drawn, and are asked for
                    // again as it unfolds (`head_unfolded`).
                    if let Some((taken, taken_zoom, bins)) = bins
                        && !app.get_head_folded()
                    {
                        app.set_scope_picture(scope::draw_with_zoom(
                            taken,
                            bins,
                            taken_zoom as f32,
                        ));
                        clipping_read(&app, bins);
                    }
                    // The curve editor's histogram, while it shows: of
                    // what the curves take in (`curve::histogram_tap`;
                    // `curve::draw_curve` moves it on to the curve
                    // shown). Hidden, or over another frame's picture,
                    // the one on its way is let go and the editor's last
                    // with it; taken at another tap than the curve
                    // shown reads, or under another weighing, it is let
                    // go by the rule every draw of the editor keeps
                    // (`curve::backdrop`).
                    let mut fresh = None;
                    if crate::panel::curve::curves_shown(&app) && own {
                        let tap = crate::panel::curve::histogram_tap(&app, st.develop.target);
                        if st.develop.bins.is_some()
                            && crate::panel::curve::backdrop(&app, &st.develop).is_none()
                        {
                            st.develop.bins = None;
                            app.set_curve_image(draw_curve(&app, None));
                        }
                        let renderer = st.develop.renderer.as_mut().expect("drawn above");
                        let (bins, out) = renderer.histogram_at(&view, tap, weigh_by);
                        fresh = bins.map(|b| (tap, weigh_by, b.to_vec()));
                        in_flight |= out;
                    } else {
                        st.develop
                            .renderer
                            .as_mut()
                            .expect("drawn above")
                            .let_histogram_go();
                        if st.develop.bins.take().is_some() {
                            app.set_curve_image(draw_curve(&app, None));
                        }
                    }
                    // The Original beside the edit, through this view:
                    // asked for once the edit's develop is all in.
                    WORKER.with(|w| {
                        if let Some(w) = &*w.borrow() {
                            crate::panel::beside::ask(st, &app, &panel, w);
                        }
                    });
                    // The Original is matched to the panel's edit, not to a
                    // history row under the pointer; it is drawn through
                    // the view on show, the row's crop and all.
                    crate::panel::beside::draw(st, &app, &panel, &view, vw, vh);
                    let renderer = st.develop.renderer.as_mut().expect("drawn above");
                    let picture = renderer.take_navigator();
                    let new_picture = picture.is_some();
                    if let Some(picture) = picture {
                        if let Some(path) = std::env::var_os("GREYCARD_UI_NAVIGATOR")
                            && let Some(img) = image::RgbaImage::from_raw(
                                picture.width,
                                picture.height,
                                picture.as_bytes().to_vec(),
                            )
                            && let Err(e) = img.save(&path)
                        {
                            tracing::warn!("navigator {}: {e}", Path::new(&path).display());
                        }
                        // The frame as shown, a peek's too, as the
                        // scopes have it: the navigator keeps one
                        // height whatever its picture's shape, so
                        // nothing under the pointer moves.
                        let buffer = || {
                            slint::Image::from_rgba8(
                                slint::SharedPixelBuffer::<slint::Rgba8Pixel>::clone_from_slice(
                                    picture.as_bytes(),
                                    picture.width,
                                    picture.height,
                                ),
                            )
                        };
                        // On a Mac, where the interface is re-encoded for
                        // the window's tag, its own (`navigator`); the
                        // plain buffer where it is not.
                        #[cfg(target_os = "macos")]
                        let image = crate::layer_space::navigator(
                            api,
                            picture.as_bytes(),
                            picture.width,
                            picture.height,
                        )
                        .unwrap_or_else(buffer);
                        #[cfg(not(target_os = "macos"))]
                        let image = buffer();
                        app.set_navigator(image);
                        if let Some(hold) = st.culling.hold.as_mut() {
                            hold.nav_shown = None;
                        }
                    }
                    if in_flight {
                        // The bins arrive a frame later; have that frame.
                        crate::panel::stall::readback_asked();
                        app.window().request_redraw();
                    } else if renderer.wide_mean_waits() {
                        // The black and white's mean is drawn in a frame
                        // once the picture and its white have rested.
                        app.window().request_redraw();
                    }
                    // `--turn` has a key still to press, and the
                    // develop that fires it is this one: a capture
                    // taken now would be of the frame as it was, the
                    // way the culling path's `leave_next` guards it.
                    // A capture asked of a placeholder is never of a
                    // develop: the culling path takes that one.
                    // Nor of a first round whose settle is to come: the
                    // picture at rest is the settle's. Nor of the
                    // stand-in drawn while the card has the picture
                    // (issue 310): the capture waits for it back.
                    let ready = renderer.has_image()
                        && !renderer.lent()
                        && quiet
                        && st.develop.settle_for != Some(st.develop.generation)
                        && !st.launch.awaiting_turn
                        && !st.launch.awaiting_index
                        && !st.views.library.awaiting
                        && !st.launch.snapshot_placeholder;
                    schedule_snapshot(
                        &mut st.launch.snapshot,
                        &mut st.launch.panel_scroll,
                        &mut st.launch.snapshot_shown,
                        &app,
                        &state,
                        ready,
                        true,
                    );
                    write_screenshot(
                        &mut st.launch.screenshot,
                        &mut st.launch.failed,
                        renderer,
                        &texture,
                        ready,
                    );
                    // A new image only for a frame drawn anew: the same
                    // one handed over again would mark the window dirty
                    // and have it draw another frame, without end.
                    if drew {
                        crate::panel::stall::viewport_drawn();
                        app.set_texture(
                            slint::Image::try_from(texture).expect("the texture imports"),
                        );
                        // A picture put up since the last frame is drawn.
                        crate::open_note::drawn();
                    }
                    if let Some((tap, weigh_by, b)) = fresh {
                        bins_read(st, &app, tap, weigh_by, b);
                    }
                    // A new analysis picture under a resting pointer:
                    // the color there has changed, or the scope has.
                    // And a frame drawn anew under it: a zoom, a pan,
                    // the fit or a resize puts another spot there.
                    if new_picture || (drew && st.develop.hover.is_some()) {
                        show_hover(st, &app);
                    }
                    if new_picture || drew {
                        show_readouts(st, &app);
                    }
                    // The variable is the gate; the line is kept at info so
                    // asking for it is enough to get it.
                    if timing {
                        tracing::info!(
                            "frame: {:.2} ms{}{}",
                            started.elapsed().as_secs_f64() * 1e3,
                            if pending.is_some() {
                                " (with upload)"
                            } else {
                                ""
                            },
                            if drew { " (drawn)" } else { "" }
                        );
                    }
                }
                slint::RenderingState::AfterRendering => {
                    if let Some(app) = app_weak.upgrade()
                        && let Some(timing) = state.borrow_mut().launch.time_scroll.as_mut()
                    {
                        timing.after_frame(&app);
                    }
                    // After every `configure` this frame had, before it
                    // is presented: wgpu tags the layer sRGB at each.
                    // From the first frame and on any Monitor change,
                    // with a picture open or not.
                    #[cfg(target_os = "macos")]
                    if let Some(app) = app_weak.upgrade() {
                        crate::layer_space::follow(&app, &state.borrow().develop.monitors);
                    }
                }
                slint::RenderingState::RenderingTeardown => {
                    rendering_torn_down(&mut state.borrow_mut());
                }
                _ => {}
            })
            .context("Slint's rendering notifier")?;
    }

    state.borrow_mut().launch.preview_temperature = cli.preview_temperature;
    let instead = folder_instead(&mut state.borrow_mut(), !files.is_empty());
    // Open the folder to start on, if there is one yet: listed and its
    // sidecars found off the window's thread once the loop runs, and
    // its frame opened from the rendering setup when the list is in
    // before it, so the first develop takes the same path as the rest
    // of the session.
    if !files.is_empty() {
        let app_weak = app.as_weak();
        slint::Timer::single_shot(std::time::Duration::ZERO, move || {
            let (Some(app), Some(state), Some(worker)) = (
                app_weak.upgrade(),
                STATE.with(|s| s.borrow().clone()),
                WORKER.with(|w| w.borrow().clone()),
            ) else {
                return;
            };
            crate::roots::open_listing(
                &state,
                &app,
                &worker,
                crate::roots::Listing::Files(files),
                select,
            );
        });
    } else if let Some(dir) = instead {
        let app_weak = app.as_weak();
        slint::Timer::single_shot(std::time::Duration::ZERO, move || {
            let (Some(app), Some(state), Some(worker)) = (
                app_weak.upgrade(),
                STATE.with(|s| s.borrow().clone()),
                WORKER.with(|w| w.borrow().clone()),
            ) else {
                return;
            };
            tracing::info!(
                "no library index: opening the last folder {}",
                dir.display()
            );
            open_folder(&state, &app, &worker, &dir);
        });
    } else if state.borrow().views.library.wanted.is_none() {
        // Nothing to open yet: ask the desktop for a folder once the
        // event loop is running. Canceled, the empty editor stays up
        // with its Open folder button. The all-roots view asked for
        // is something to open.
        let app_weak = app.as_weak();
        let start = dirs::home_dir().unwrap_or_else(|| PathBuf::from("/"));
        // From a timer, which fires once the loop runs: a launch from
        // the Finder has handed over its files by then, and the
        // chooser is not wanted over them.
        slint::Timer::single_shot(std::time::Duration::ZERO, move || {
            if finder::arrived() {
                return;
            }
            chooser::choose_folder(tr!("Open a folder"), start, move |chosen| {
                let app_weak = app_weak.clone();
                // The state and the worker through their thread locals:
                // this runs on the chooser's own thread, which an `Rc`
                // cannot cross.
                let _ = slint::invoke_from_event_loop(move || {
                    let Some(app) = app_weak.upgrade() else {
                        return;
                    };
                    let (Some(state), Some(worker)) = (
                        STATE.with(|s| s.borrow().clone()),
                        WORKER.with(|w| w.borrow().clone()),
                    ) else {
                        return;
                    };
                    match chosen {
                        Ok(Some(dir)) => open_folder(&state, &app, &worker, &dir),
                        Ok(None) => {}
                        // In the window as well as in the log, in the
                        // Open folder button's words: the log is not
                        // where the empty editor's user is looking.
                        Err(e) => {
                            tracing::warn!("file chooser: {e:#}");
                            app.set_status(chooser::chooser_failed(&e).into());
                        }
                    }
                });
            });
        });
    }
    // The panel's choices go to the file as they change, and they and
    // a resting edit once more as the loop exits: a Mac's Quit ends
    // the process inside the loop, so nothing after `app.run()` runs.
    let choices = (cli.screenshot.is_none() && cli.snapshot.is_none()).then(|| {
        let choices = Choices::new(&app, &state.borrow(), set_aside, cli.hide_panels);
        at_exit(&app, &state, &choices);
        (keep_choices(&app, &state, &choices), choices)
    });
    // An event loop that ends in an error (the compositor gone: a
    // logout, the shell crashing) still quits as a closed window does,
    // with every save below and the worker out of the driver, and the
    // error is the run's at the end.
    // A panic of Slint's drawing on a lost device ends the loop as a
    // quit would, so the saves below and the start again still come.
    // wgpu's own panic, or femtovg's on the surface, before the window's
    // rendering setup began is the loop's error (`software_start`).
    // Never in a run the command line owns, which fails as it did, nor
    // in one chosen by hand.
    let owned = crate::open_note::scripted(&cli);
    crate::panel::time_drag::start(&app, &cli.time_drag);
    crate::software_start::watch_surface();
    let ran = match crate::software_start::survive_setup(
        || crate::gpu_lost::survive(|| app.run(), Ok(())),
        owned,
        by_hand,
    ) {
        // The surface's error on the lost device is the loss's, said.
        Err(e) if crate::gpu_lost::lost() => {
            tracing::warn!("the window's event loop ended on the lost device: {e}");
            Ok(())
        }
        ran => ran,
    };
    crate::gpu_lost::leaving();
    // The worker's asks of the window answer at once from here.
    crate::panel::card_loan::leaving();
    // If the loop's exit did not already.
    crate::panel::handed::leave();
    // The window's device refused before the rendering setup began: the
    // next rung of this launch's chain, for the start again below
    // (`software_start`). The marker hears it as any event loop's
    // error, next.
    let refused = crate::software_start::refused(&ran, owned, by_hand);
    // An event loop that failed before the renderer's setup, on DX12
    // we chose, is DX12 refused; one that ended cleanly (a window
    // closed before it was drawn, a lost device survived) says nothing
    // of the backend (`gpu_marker`).
    crate::gpu_marker::run_ended(ran.is_err());
    // The window closed as it closes: no open died.
    crate::open_note::quit();
    if let Err(e) = &ran {
        tracing::error!("the window's event loop: {e}");
    }
    // A title typed and not yet sent, the window closed under it: it
    // is the frames' it was typed for, as a click away would have
    // made it. First, while the index is open to hear of the saves;
    // a frame still standing in is read for it here.
    crate::panel::words::send_texts(&state, &app);
    // A batch of sidecars still being saved is waited for while it
    // moves, and landed while the index and the worker are there to
    // hear of it.
    crate::panel::saves::finish(&mut state.borrow_mut(), Some(crate::sync::QUIT_WRITE_WAIT));
    // An import running stops as Stop stops it, after the file in
    // hand, which lands whole rather than being cut off with the
    // process.
    crate::panel::import::leave(
        &mut state.borrow_mut().import,
        crate::panel::import::CLOSE_WAIT,
    );
    // The window is closed: the worker finishes what it is in the
    // middle of and puts its buffers down before the process goes.
    // One still in a job after `LEAVING` is left in it, and the run
    // ends below without the C library's exit.
    worker.stop();
    // And the index closes.
    close_index(&mut state.borrow_mut());

    // The panel's choices, for the next run. Not from a screenshot or
    // a snapshot, which should leave the user's alone. Written as they
    // change too (`keep_choices`); this write is for the last second.
    if let Some((_, choices)) = &choices {
        after_loop(&app, &state, choices);
    }

    // The open file's edit, as left.
    let edit = {
        let st = state.borrow();
        read_edit(&app, &st.develop.edit, st.develop.target)
    };
    save_at_quit(&mut state.borrow_mut(), edit, crate::sync::QUIT_WRITE_WAIT);
    // A lost device's run starts again on the CPU's ops, now that its
    // saves are written, on the file open now; a scripted run fails.
    let open_now = {
        let st = state.borrow();
        st.current
            .and_then(|c| st.file_at(c))
            .and_then(|f| st.files.get(f).cloned())
    };
    let scripted = cli.snapshot.is_some() || cli.screenshot.is_some() || cli.keys.is_some();
    let lost_scripted =
        crate::gpu_lost::start_again(cli.path.as_deref(), open_now.as_deref(), scripted);
    // A window whose device was refused starts again on its chain's
    // next rung; the start again carries on, so this run ends without a
    // failure, its error in the log. A run the command line owns never
    // starts again, and fails as it did.
    let ran = if crate::software_start::start_again(refused) {
        Ok(())
    } else {
        ran
    };
    // A batch run whose picture never developed is a failure a script
    // can see, as is a window lost under the run.
    let failed = state.borrow().launch.failed || ran.is_err() || lost_scripted;
    // A worker still in a job (a develop of a large frame, a mask, the
    // learned denoiser, each of which can outlast `LEAVING`) may be
    // inside the GPU driver, waiting on a fence in `Device::poll`.
    // Returning from here runs the C library's exit handlers, which
    // tear NVIDIA's driver down under it, and the process dies with
    // SIGSEGV on the worker's thread. So it ends by `_exit` instead
    // (`TerminateProcess` on Windows, `headless::leave`), which runs
    // none of them: the kernel ends every thread where it is. What
    // this quit saves is written above (the import's file
    // in hand, the index closed, the settings, the open frame's
    // sidecar), each by a write that has returned. The archive writes
    // are made or noted: a followed frame's write to its copy that
    // outlasted its wait (`save_at_quit`), and an archive job still
    // out, go on on threads of their own, each holding a connection to
    // the index, and end where they are with the process, their rows
    // noted waiting; each writes its file through a temporary and a
    // rename, so the copy is the old save or the new, whole. What is
    // lost is the job in hand, which leaving lost before too. A worker
    // that has ended by now, the usual case, leaves the process to end
    // as it always has, unless a model was opened: then ONNX Runtime's
    // own exit handler would tear Dawn's Vulkan instance down after
    // the driver (on Windows its TLS callback at process detach, Dawn,
    // D3D12 and the shader compiler with it), the crash
    // `greycard_ai::runtime::leave` is about, and the quit ends by
    // `_exit` too. On Windows every quit ends this way: with no model
    // opened, the return's drop of the window, its renderer, and their
    // devices, and the C library's exit after, died in Intel's Vulkan
    // driver on the window's thread (issue 844), and nothing a return
    // does past this point is ours to keep but the carried sets'
    // writes, waited for here as their drop waits.
    if must_end_at_once(&worker) {
        if let Err(e) = &ran {
            eprintln!("Error: {e:?}");
        }
        end_at_once(&state, u8::from(failed));
    }
    ran?;
    Ok(if failed {
        std::process::ExitCode::FAILURE
    } else {
        std::process::ExitCode::SUCCESS
    })
}

/// The window's rendering is torn down: every renderer of ours goes
/// now, while wgpu's own thread storage is there for its drop.
pub(crate) fn rendering_torn_down(st: &mut State) {
    crate::panel::beside::let_renderer_go(st);
    st.develop.renderer = None;
}

/// Whether the window's quit ends by `headless::leave` rather than by
/// returning: a worker still in a job, a model opened, or Windows,
/// whose return died in the GPU's driver with neither (issue 844).
fn ends_at_once(worker_finished: bool, model_loaded: bool, windows: bool) -> bool {
    !worker_finished || model_loaded || windows
}

/// The index's two connections closed, the indexer's pass stopping at its
/// next batch, so the write-ahead log and its index are folded in and
/// removed rather than left beside the library.
fn close_index(st: &mut State) {
    st.views.index_reader = None;
    // The watcher first, which holds a way to the indexer's thread.
    st.views.library.watcher = None;
    st.views.library.poll = None;
    st.views.library.back_look = None;
    if let Some(indexer) = st.views.index.take() {
        indexer.stop(worker::LEAVING);
    }
}

/// [`ends_at_once`] of this process and `worker`, asked to stop before.
fn must_end_at_once(worker: &Worker) -> bool {
    ends_at_once(
        worker.finished(),
        greycard_ai::runtime::loaded(),
        cfg!(windows),
    )
}

/// The process ended with `code` by `headless::leave`, once what a
/// return's drops would have waited for is: the stacks' files, the
/// carried sets' writes, and the library's log folded in.
fn end_at_once(state: &Shared, code: u8) -> ! {
    // Held only where a Mac's Quit came inside a turn with the state.
    let (carrier, index) = match state.try_borrow() {
        Ok(st) => {
            st.views.stacks.wait();
            (
                st.views.collections.carrier.clone(),
                st.views.index_path.clone(),
            )
        }
        Err(_) => (None, None),
    };
    if let Some(carrier) = carrier {
        carrier.leave();
    }
    if let Some(index) = index {
        fold_library_log(&index, LOG_FOLD_WAIT);
    }
    crate::headless::leave(code)
}

/// A Mac's Quit, the exit hook's writes made: the worker stopped as the
/// close stops it, and the process ended here where the close would end
/// it at once. Left to return, AppKit ends it by the C library's exit,
/// whose handlers take the GPU's driver down under a worker still in it.
fn quit_in_the_loop(state: &Shared, worker: &Worker) {
    // The worker's asks of the window answer at once from here.
    crate::panel::card_loan::leaving();
    let ended = worker.stop();
    let at_once = must_end_at_once(worker);
    tracing::info!(
        "quit inside the event loop: the worker {}, {}",
        if ended {
            "stopped"
        } else {
            "is still in a job"
        },
        if at_once {
            "ending at once"
        } else {
            "ending by the system's exit"
        }
    );
    if at_once {
        if let Ok(mut st) = state.try_borrow_mut() {
            close_index(&mut st);
        }
        end_at_once(state, 0);
    }
}

/// Slint asks winit for a transparent window on every platform, so
/// femtovg asks the surface for a premultiplied or postmultiplied alpha
/// mode before an opaque one. A driver that offers one (AMD's Vulkan on
/// Windows) has the compositor blend our window with the desktop behind
/// (issue 267). Our window's background is opaque and frames its own
/// corners, so we ask for an opaque window and femtovg picks `Opaque`.
/// On the Mac Slint decides transparency again after this hook, from
/// the background, and lands on opaque too. Popups and tooltips draw
/// inside the window's own surface, not windows of their own.
fn opaque_window(
    attributes: slint::winit_030::winit::window::WindowAttributes,
) -> slint::winit_030::winit::window::WindowAttributes {
    attributes.with_transparent(false)
}

/// The editor this user has running, reached or become, for a launch
/// whose command line is a path alone or nothing; none for every other
/// run (an export, a capture, a measurement), which keeps a window of
/// its own or none and is never reached by another launch. A path that
/// is not there is not handed over: this launch goes on and says so.
fn claim(cli: &Cli) -> Option<instance::Claimed> {
    let args: Vec<std::ffi::OsString> = std::env::args_os().skip(1).collect();
    if !instance::plain_launch(&args) {
        return None;
    }
    let paths = instance::absolute(cli.path.as_deref())?;
    // Keyed by the configuration folder, so a run with one of its own
    // never reaches the user's editor.
    let config = settings::path();
    let address = instance::Address::user(config.as_deref().and_then(Path::parent))?;
    Some(address.claim(&instance::Launch::here(paths)))
}

/// The claim said in the log, now that it is open, and the editor to
/// serve when this launch became it.
fn said(claimed: instance::Claimed) -> Option<instance::Instance> {
    if claimed.stale_removed {
        tracing::info!("stale instance socket removed: the last editor did not quit cleanly");
    }
    match claimed.claim {
        instance::Claim::Instance(instance) => {
            tracing::info!("became the instance at {}", instance.address());
            Some(instance)
        }
        instance::Claim::Alone(e) => {
            tracing::warn!("no single instance, this window on its own: {e}");
            None
        }
        instance::Claim::Handed(_) => None,
    }
}

/// The camera profile's tone curve `edit` renders with in the display
/// curve's place, if any (`ProfileTone::of`), made once for its profile
/// and switch and kept; while the profile is being read off this thread,
/// the last one of this frame.
pub(crate) fn profile_tone(
    st: &mut State,
    edit: &Edit,
) -> Option<greycard_render::profile_tone::ProfileTone> {
    // On the file's own profile the switch asks for the frame's own
    // render, whose curve is the open frame's; on a DCP, for its curve.
    let key = (
        edit.camera.profile.clone(),
        edit.camera.wants_tone_curve() || edit.wants_own_render() || edit.wants_own_tone_curve(),
    );
    if st.develop.profile_tone_for.as_ref() != Some(&key) {
        let own_curve = st
            .develop
            .frame
            .as_ref()
            .and_then(|(f, _)| f.own_curve().or_else(|| f.own_tone_curve()));
        let profile = if edit.camera.wants_tone_curve() {
            crate::panel::by_name::profile(
                st,
                |st| &mut st.develop.by_name.tone,
                &edit.camera.profile,
            )
        } else {
            st.develop.by_name.tone.clear();
            Some(None)
        };
        let Some(profile) = profile else {
            return st.develop.profile_tone.clone();
        };
        st.develop.profile_tone = greycard_render::profile_tone::ProfileTone::of(
            edit,
            &greycard_edit::ForFrame {
                stores: &crate::panel::by_name::InHand(profile),
                own_curve,
            },
        );
        st.develop.profile_tone_for = Some(key);
    }
    st.develop.profile_tone.clone()
}

/// The look the viewport lays on a picture of `kind`: under a camera
/// profile's own tone curve (`tone`, on a raw) only a general table
/// (`look::over_profile_curve`), as the export lays it; any table
/// otherwise.
pub(crate) fn look_shown(
    look: Option<greycard_core::lut::Look>,
    tone: Option<&greycard_render::profile_tone::ProfileTone>,
    kind: greycard_render::finish::Source,
) -> Option<greycard_core::lut::Look> {
    // A film's print takes the look's place.
    look.filter(|l| {
        !kind.is_film()
            && (tone.is_none() || !kind.is_scene() || greycard_edit::look::over_profile_curve(l))
    })
}

/// The clipping lamps at the scope histogram's corners, read from the
/// scope's own output bins.
pub(crate) fn clipping_read(app: &App, bins: &[u32]) {
    let clipping = scope::Clipping::of(bins);
    let mark = |chans: [bool; 3]| {
        let c = scope::Clipping::mark(chans).unwrap_or([0; 3]);
        slint::Color::from_rgb_u8(c[0], c[1], c[2])
    };
    app.set_clip_shadows_lit(clipping.shadows.iter().any(|&c| c));
    app.set_clip_shadows_mark(mark(clipping.shadows));
    app.set_clip_highlights_lit(clipping.highlights.iter().any(|&c| c));
    app.set_clip_highlights_mark(mark(clipping.highlights));
}

/// The histogram where the curves take the picture in, read back from
/// its analysis (`Renderer::histogram_at`): the curve editor's
/// backdrop, whichever look it edits, moved on to the curve shown as
/// it is drawn. A mask's raster landing, or a new weighing, changes
/// the analysis's key, so it comes this way with no touch of the
/// panel; a curve moved changes nothing it reads. Taken at `tap` and
/// weighed by `weigh_by`, it is drawn by the editor's one rule
/// (`curve::backdrop`). One read while the Original shows is of the
/// Original's picture, not of what the edit's curves take in: the
/// editor keeps the edit's.
pub(crate) fn bins_read(
    st: &mut State,
    app: &App,
    tap: greycard_viewport::render::Tap,
    weigh_by: Option<usize>,
    bins: Vec<u32>,
) {
    if crate::panel::original::shown(st).is_some() {
        return;
    }
    st.develop.bins = Some((tap, weigh_by, bins));
    app.set_curve_image(draw_curve(
        app,
        crate::panel::curve::backdrop(app, &st.develop),
    ));
}

/// A run with no window that develops frames (the measurements), ended
/// as the export ends (`headless::leave`) when a develop opened a
/// model; returned as it would be otherwise. Each says its error as
/// `main` returning it would, and every one succeeds with 0.
fn ended(run: Result<std::process::ExitCode>) -> Result<std::process::ExitCode> {
    if !greycard_ai::runtime::loaded() {
        return run;
    }
    let code = match run {
        Ok(code) if code == std::process::ExitCode::SUCCESS => 0,
        Ok(_) => 1,
        Err(e) => {
            eprintln!("Error: {e:?}");
            1
        }
    };
    crate::headless::leave(code)
}

/// How long a quit that ends by `_exit` waits for the library's last
/// other connection to close, so that its own close folds the log in.
const LOG_FOLD_WAIT: std::time::Duration = std::time::Duration::from_secs(1);

/// The library's write-ahead log folded into the file and removed,
/// before a quit that ends by `_exit`. The index's own connections are
/// closed by then, but a reader on a thread of its own (a folder's
/// look, the tree's counts) can still hold one for some milliseconds,
/// and the last connection to close is the one that folds the log in
/// and removes it with its index; `_exit` closes that reader's for it,
/// with no fold, and the `-wal` and `-shm` were left beside the
/// library (where the return path, slower to end, used to give the
/// reader time to close first). So a connection of our own is opened,
/// checkpointed and closed until the log is gone, up to `within`. A
/// reader still holding a snapshot after that keeps the checkpoint
/// from folding the frames past it: the `-wal` and `-shm` are left,
/// and the library's next open recovers them, as it does after any
/// end that skipped the last close. The file is never whole without
/// them then.
fn fold_library_log(index: &Path, within: std::time::Duration) {
    let mut log = index.as_os_str().to_owned();
    log.push("-wal");
    let log = PathBuf::from(log);
    let asked = std::time::Instant::now();
    while log.exists() {
        match greycard_library::Library::open(index) {
            Ok(lib) => {
                // Short: the loop is the wait, not the busy handler.
                let _ = lib.set_busy_timeout(std::time::Duration::from_millis(50));
                let _ = lib.checkpoint_all();
            }
            Err(e) => {
                tracing::warn!("library: not folded in at the quit: {e}");
                return;
            }
        }
        if !log.exists() {
            return;
        }
        if asked.elapsed() >= within {
            tracing::info!(
                "library: another connection still open at the quit; its log is left beside \
                 it, for the next open to recover"
            );
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
}

/// The quit's saves, the window's index reader closed: the open
/// frame's edit as left; a frame followed onto its archive copy, its
/// own root away, has no file here for that save, so its write goes
/// now, waited for at most `wait` and noted waiting in the index if it
/// has not ended; and every other frame's archive write that never
/// went out, this save's among them, is noted waiting for the next
/// window, since no job sent now would land.
///
/// What the followed frames' writes came to, for a test.
pub(crate) fn save_at_quit(
    st: &mut State,
    edit: greycard_edit::Edit,
    wait: std::time::Duration,
) -> crate::sync::QuitWrites {
    save_edit(st, edit);
    // The edits whose save failed earlier are tried once more: the
    // folder may take them now, and they are lost with the window.
    // A batch of sidecars out is waited for while it moves; one that
    // has stopped (a share that stopped answering) is left, its files
    // not yet renamed keeping their old sidecars.
    crate::panel::saves::finish_leaving(st, wait);
    crate::sidecars::retry_leaving(st, wait);
    for p in &st.work.unsaved.edits {
        tracing::warn!(
            "{}: its edit was never saved, and is lost at the quit",
            crate::panel::browser::file_name(p)
        );
    }
    // A merge's edit (or a raw tool's file's) whose own save failed, its
    // file never listed (in a session that writes no sidecars, none is
    // ever saved).
    for p in st
        .work
        .merge_edits
        .keys()
        .filter(|_| st.window.write_sidecars)
    {
        tracing::warn!(
            "{}: its first edit was never saved, and is lost at the quit",
            crate::panel::browser::file_name(p)
        );
    }
    let followed = crate::sync::write_followed_at_quit(st, wait);
    crate::sync::note_unsent_at_quit(st);
    followed
}

/// The monitor's profile as the panel has it, and where it is from,
/// for the panel's note: the color manager's for the window's monitor
/// or the one pinned ([`display::shown_monitor`]), a standard, or a
/// file.
pub(crate) fn monitor_settings(
    app: &App,
    monitors: &[display::Monitor],
) -> (display::MonitorProfile, String) {
    use display::MonitorProfile;
    let choice = app.get_display_profile();
    match choice.as_str() {
        SYSTEM => {
            let pinned = pinned_monitor(app);
            let picked = display::shown_monitor(
                monitors,
                Some(pinned.as_str()).filter(|p| !p.is_empty()),
                app.get_window_monitor().as_str(),
            );
            match picked.and_then(|m| Some((m, m.profile.clone()?))) {
                Some((m, profile)) => (
                    MonitorProfile::File(profile),
                    tr!("{}'s profile from {}", m.model, display::SYSTEM_SOURCE),
                ),
                None => (
                    MonitorProfile::Srgb,
                    tr!("{} knows no display profile", display::SYSTEM_SOURCE),
                ),
            }
        }
        FILE => {
            let file = app.get_display_file();
            if file.is_empty() {
                return (MonitorProfile::Srgb, tr!("No profile chosen"));
            }
            let path = PathBuf::from(file.as_str());
            let name = path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| file.to_string());
            (MonitorProfile::File(path), name)
        }
        name => match MonitorProfile::STANDARD
            .into_iter()
            .find(|m| m.name() == name)
        {
            Some(standard) => (standard, name.to_string()),
            None => (MonitorProfile::Srgb, "sRGB".to_string()),
        },
    }
}

/// The monitor "System" is held to, by model; empty while it follows
/// the window.
fn pinned_monitor(app: &App) -> String {
    if app.get_monitor_follows() {
        String::new()
    } else {
        app.get_display_monitor().to_string()
    }
}

/// After the MONITOR section's choice or the window's monitor changed:
/// the monitors read anew when the window is on one not listed (plugged
/// in since the start), and, following the window, the row showing the
/// monitor in use and the note naming it.
pub(crate) fn follow_monitor(app: &App, monitors: &mut Vec<display::Monitor>) {
    let window = app.get_window_monitor();
    let listed = |m: &[display::Monitor]| m.iter().any(|m| m.id.as_deref() == Some(&*window));
    if !window.is_empty() && !listed(monitors) {
        match display::system_monitors() {
            Ok(read) => {
                let known: Vec<slint::SharedString> = read
                    .iter()
                    .filter(|m| m.profile.is_some())
                    .map(|m| m.model.as_str().into())
                    .collect();
                app.set_monitors(ModelRc::new(VecModel::from(known)));
                *monitors = read;
            }
            Err(e) => tracing::warn!("{}: {e:#}", display::SYSTEM_SOURCE),
        }
    }
    if !app.get_monitor_follows() {
        return;
    }
    let model = display::shown_monitor(monitors, None, &window)
        .map(|m| m.model.clone())
        .unwrap_or_default();
    if app.get_display_monitor() != model.as_str() {
        app.set_display_monitor(model.into());
        let (monitor, from) = monitor_settings(app, monitors);
        app.set_display_note(monitor_note(&monitor, &from).into());
    }
}

/// A line for the panel on what the monitor's profile does, and the
/// same to the log, where a headless run reads it.
pub(crate) fn monitor_note(monitor: &display::MonitorProfile, from: &str) -> String {
    if *monitor == display::MonitorProfile::Srgb {
        tracing::info!("display profile: none ({from}); sRGB output");
        return tr!(
            "{from}: nothing changed on the way to the screen",
            from = from
        );
    }
    match display::Lut3d::build(export::Space::Srgb, monitor, None) {
        Ok(lut) => {
            let d = lut.max_deviation() * 255.0;
            tracing::info!(
                "display profile {} ({from}): at most {d:.1} of 255 from sRGB",
                monitor.key()
            );
            tr!(
                "{from}: up to {d} of 255 from sRGB",
                from = from,
                d = format!("{d:.0}")
            )
        }
        Err(e) => {
            tracing::warn!(
                "display profile {} ({from}): {e:#}; sRGB output",
                monitor.key()
            );
            tr!(
                "{from}: cannot be read; nothing changed on the way to the screen",
                from = from
            )
        }
    }
}

/// A point in the masks' units on the view, in logical pixels: the
/// inverse of `view_to_source`.
/// `rows` into `model`, in place and only where they differ, so the
/// view is not rebuilt for a row that stayed.
pub(crate) fn sync_rows<T: Clone + PartialEq + 'static>(model: &VecModel<T>, rows: Vec<T>) {
    while model.row_count() > rows.len() {
        model.remove(model.row_count() - 1);
    }
    for (i, row) in rows.into_iter().enumerate() {
        if i < model.row_count() {
            if model.row_data(i).as_ref() != Some(&row) {
                model.set_row_data(i, row);
            }
        } else {
            model.push(row);
        }
    }
}

/// `--develop-temperature`, `--exposure`, and `--agx`: what the
/// command line lays over the first frame's edit (`Overrides`).
pub(crate) fn overrides_of(cli: &Cli) -> Overrides {
    Overrides {
        temperature: cli.develop_temperature,
        exposure: cli.exposure,
        display_curve: cli.agx.then_some(greycard_edit::DisplayCurve::Agx),
    }
}

/// The export sheet to open with, and the preset it is: the last
/// run's, or the preset `--export-preset` names, with `--long-edge`
/// and `--on-exists` over either (`Shared::opening_sheet`).
pub(crate) fn opening_sheet(
    cli: &Cli,
    remembered: &settings::Settings,
) -> Result<(sheet::Sheet, Option<String>)> {
    remembered
        .shared
        .opening_sheet(cli.export_preset.as_deref(), cli.long_edge, cli.on_exists)
}

/// The scope to open on: the command line's, else the last run's.
pub(crate) fn opening_scope(cli: &Cli, remembered: &settings::Settings) -> scope::Scope {
    cli.scope
        .as_deref()
        .and_then(scope::Scope::from_name)
        .or_else(|| scope::Scope::from_name(&remembered.scope))
        .unwrap_or_default()
}

/// The filter a launch opens on, and the facet chips it waits for the
/// index to name. `--filter` takes the three names the flag's old
/// three-way Show went by: the chips say more than they can, but a
/// flag on a command line wants one word, and a script written against
/// the old one still means what it meant. Anything else is the filter
/// language: its facet terms wait for the index to name the chips they
/// mean, and the rest go in the text field as if typed there.
pub(crate) fn opening_filter(
    cli: &Cli,
    remembered: &settings::Settings,
) -> (filter::Filter, Vec<filter::Wanted>) {
    match cli.filter.as_deref() {
        // The filter as the last session left it, for a session: not
        // for a batch run, whose export or capture is of the file it
        // names, and not over a file named on the command line (a
        // double-click from the desktop), which a filter must never
        // hide from the person who asked for it.
        None if restores_filter(cli) => (remembered.filter.opened(), Vec::new()),
        None => (filter::Filter::default(), Vec::new()),
        Some(name) => match filter::Filter::from_name(name) {
            Some(found) => (found, Vec::new()),
            // One of the three names in the wrong case is a mistyped
            // name, as it always was, and not a word to look for.
            None if filter::Filter::NAMES
                .iter()
                .any(|n| n.eq_ignore_ascii_case(name)) =>
            {
                tracing::warn!("--filter {name}: want All, Picks or \"No rejects\"; showing all");
                (filter::Filter::default(), Vec::new())
            }
            None => {
                let (text, wanted) = filter::from_cli(name);
                let mut filter = filter::Filter {
                    text,
                    ..filter::Filter::default()
                };
                let wanted = filter.choose_at_once(wanted);
                for e in filter.typed().errors {
                    tracing::warn!("--filter: {e}");
                }
                (filter, wanted)
            }
        },
    }
}

/// Whether a launch puts back the filter the last session left: not
/// for a batch run (a snapshot, a screenshot), and not when
/// the command line names a file rather than a folder.
pub(crate) fn restores_filter(cli: &Cli) -> bool {
    let batch = cli.snapshot.is_some() || cli.screenshot.is_some();
    let names_a_file = cli.path.as_deref().is_some_and(|p| !p.is_dir());
    !batch && !names_a_file
}

/// Where the export chooser opens at the start, from the file.
pub(crate) fn remembered_folder(settings: &settings::Settings) -> Option<PathBuf> {
    (!settings.export_last_folder.is_empty()).then(|| PathBuf::from(&settings.export_last_folder))
}

/// What the state owns of the settings, not the panel: put on the
/// settings the panel's choices made, for the file at close.
pub(crate) fn take_state_choices(settings: &mut settings::Settings, st: &State) {
    settings.mat = st.develop.mat;
    settings.zoom_fill = st.develop.fill;
    settings.shared.export_presets = st.work.export_presets.clone();
    settings.export_last_folder = st
        .work
        .export_last_folder
        .as_ref()
        .map(|f| f.to_string_lossy().into_owned())
        .unwrap_or_default();
    settings.export_profiles = crate::panel::export_profiles::keys(&st.work.export_profiles);
}

/// How often the panel's choices are compared with those last written.
pub(crate) const CHOICES_EVERY: std::time::Duration = std::time::Duration::from_secs(1);

thread_local! {
    /// The choices' last write, run as winit's loop exits: on a Mac's
    /// Quit the process ends there, `app.run()` never returning.
    static AT_EXIT: RefCell<Option<Box<dyn FnOnce()>>> = const { RefCell::new(None) };
}

/// The choices' last write, a resting edit, and the frame chosen,
/// as winit's loop exits (`exiting`).
pub(crate) fn at_exit(app: &App, state: &Rc<Shared>, choices: &Choices) {
    let (app_weak, held, at_exit) = (app.as_weak(), state.clone(), choices.clone());
    AT_EXIT.with(|hook| {
        *hook.borrow_mut() = Some(Box::new(move || {
            crate::panel::card_loan::leaving();
            let (Some(app), Ok(mut st)) = (app_weak.upgrade(), held.try_borrow_mut()) else {
                return;
            };
            // An edit still resting on its save timer would be lost
            // with the process: written now, as the timer would.
            if st.develop.save_timer.running() {
                st.develop.save_timer.stop();
                let edit = read_edit(&app, &st.develop.edit, st.develop.target);
                save_edit(&mut st, edit);
            }
            // Its write, and any other still out, waited for while it
            // moves: the process ends with this hook.
            crate::panel::saves::finish(&mut st, Some(crate::sync::QUIT_WRITE_WAIT));
            at_exit.write(&app, &st, true);
            // The frame chosen, should the timer not have
            // kept it yet.
            keep_last_file(&mut st, &app);
            // The stacks' files, then the copies asked for with them.
            st.views.stacks.wait();
            // The collections' and stacks' copies asked for, a
            // moment's wait: one held up goes at the next launch.
            if let Some(c) = &st.views.collections.carrier {
                c.wait(crate::carried::QUIT_WAIT);
            }
        }));
    });
}

/// The writes after the loop returns: the choices once more, and
/// the frame chosen, for a loop whose exit hook did not run (a panic on a
/// lost device, `gpu_lost::survive`): the start again opens on the
/// frame last open. Spent by the hook if it ran.
pub(crate) fn after_loop(app: &App, state: &Rc<Shared>, choices: &Choices) {
    choices.write(app, &state.borrow(), true);
    keep_last_file(&mut state.borrow_mut(), app);
}

/// The loop is exiting: the choices are written while the window is
/// still here to read them. With `for_good` the process ends as this
/// returns, `app.run()` never returning (a Mac's Quit), so the worker is
/// stopped here too, after the writes.
pub(crate) fn exiting(for_good: bool) {
    // First: a launch from here on starts an editor of its own rather
    // than hand its path to this one, now closing.
    crate::panel::handed::leave();
    if let Some(state) = STATE.with(|s| s.borrow().clone())
        && let Ok(st) = state.try_borrow()
    {
        crate::rows::log_unlaid(&st);
    }
    if let Some(hook) = AT_EXIT.with(|h| h.borrow_mut().take()) {
        hook();
    }
    if for_good
        && let (Some(state), Some(worker)) = (
            STATE.with(|s| s.borrow().clone()),
            WORKER.with(|w| w.borrow().clone()),
        )
    {
        quit_in_the_loop(&state, &worker);
    }
}

/// The choices the panel and the state own, as the file keeps them.
fn gathered(app: &App, st: &State) -> settings::Settings {
    let mut settings = remember(app);
    take_state_choices(&mut settings, st);
    settings.filter = filter::Saved::of(&st.views.filter);
    settings
}

/// `gathered` over the file's `kept`: every field the panel does not
/// own is the file's, so a field another path wrote as it changed is
/// never put back by a stale copy here. `panes_from_file` keeps the
/// file's panes, for a run opened with `--hide-panels`.
fn merged(
    mut settings: settings::Settings,
    kept: settings::Settings,
    panes_from_file: bool,
) -> settings::Settings {
    // Every field is named once, with no `..`: bound, it is the file's
    // and kept from it; `_`, it is the panel's or the state's, as
    // `gathered` read it. A field added does not compile until placed.
    let settings::Settings {
        shared:
            settings::Shared {
                last_file,
                xmp_sidecars,
                sidecars_in_folder,
                jpegs_apart,
                lens_on_new,
                default_preset,
                author,
                copyright,
                models_folder,
                export: _,
                export_presets: _,
                export_preset: _,
            },
        recent_folders,
        recent_collections,
        start_folder,
        last_grid: _,
        start_view: _,
        filter_bar,
        filter_columns,
        filter_tabs,
        filter_tabs_loupe,
        actual_pixels,
        keep_zoom,
        grid_wheel,
        info_expanded,
        metadata_fields,
        folder_tree_subfolders,
        open_folder,
        made_folders,
        profiles_all_cameras,
        one_section,
        strip_centered,
        exported,
        export_recent_presets,
        edit_in,
        cull_move_on,
        rating_key_clears,
        loupe_cull,
        cull_developed,
        menu_bar_shown,
        sort,
        lenses_declined,
        models_asked,
        rawtherapee_answered,
        preset_favorites,
        preset_folds,
        thumb_cache_mb,
        preview_cache_mb,
        network_poll_minutes,
        import,
        update,
        match_unchecked,
        crop_start,
        crop_last,
        crop_last_portrait,
        crop_saved_aspects,
        crop_overlay,
        crop_overlay_turn,
        fill_choice,
        object_fine,
        subject_fine,
        ui_scale,
        keys,
        settings_category,
        theme,
        scroll_bars,
        double_click,
        library_return,
        side_buttons,
        scroll_bar_size,
        language,
        windows,
        ui_scale_system,
        // The file's for a run opened with `--hide-panels`.
        hide_left,
        hide_right,
        hide_strip,
        hide_grid_strip,
        sidebars,
        bars,
        library_right_set,
        tab_kept_strip,
        tab_kept_grid_strip,
        export_last_folder: _,
        export_profiles: _,
        export_reveal_done: _,
        scope: _,
        curve_mode: _,
        warn_shadows: _,
        warn_highlights: _,
        peaking: _,
        head_folded: _,
        proof_profile: _,
        proof_intent: _,
        gamut_warning: _,
        display_profile: _,
        monitor_pinned: _,
        canvas_color: _,
        mat: _,
        zoom_fill: _,
        user_zoom: _,
        collapsed: _,
        unfolded: _,
        section_orders: _,
        shares: _,
        grid_cell: _,
        lightbox_across: _,
        range_sample: _,
        left_width: _,
        right_width: _,
        strip_photo: _,
        mask_rows: _,
        strip_look,
        grid_look,
        filter: _,
        sync_shift: _,
    } = kept;
    settings.shared.last_file = last_file;
    settings.recent_folders = recent_folders;
    settings.recent_collections = recent_collections;
    settings.start_folder = start_folder;
    settings.filter_bar = filter_bar;
    settings.filter_columns = filter_columns;
    settings.filter_tabs = filter_tabs;
    settings.filter_tabs_loupe = filter_tabs_loupe;
    settings.actual_pixels = actual_pixels;
    settings.keep_zoom = keep_zoom;
    settings.grid_wheel = grid_wheel;
    settings.strip_look = strip_look;
    settings.grid_look = grid_look;
    settings.info_expanded = info_expanded;
    settings.metadata_fields = metadata_fields;
    settings.folder_tree_subfolders = folder_tree_subfolders;
    settings.open_folder = open_folder;
    settings.made_folders = made_folders;
    settings.profiles_all_cameras = profiles_all_cameras;
    settings.shared.xmp_sidecars = xmp_sidecars;
    settings.shared.sidecars_in_folder = sidecars_in_folder;
    settings.shared.jpegs_apart = jpegs_apart;
    settings.shared.lens_on_new = lens_on_new;
    settings.shared.default_preset = default_preset;
    settings.shared.author = author;
    settings.shared.copyright = copyright;
    settings.shared.models_folder = models_folder;
    settings.one_section = one_section;
    settings.strip_centered = strip_centered;
    settings.exported = exported;
    settings.export_recent_presets = export_recent_presets;
    settings.edit_in = edit_in;
    settings.cull_move_on = cull_move_on;
    settings.rating_key_clears = rating_key_clears;
    settings.loupe_cull = loupe_cull;
    settings.cull_developed = cull_developed;
    settings.menu_bar_shown = menu_bar_shown;
    settings.sort = sort;
    settings.lenses_declined = lenses_declined;
    settings.models_asked = models_asked;
    settings.rawtherapee_answered = rawtherapee_answered;
    settings.preset_favorites = preset_favorites;
    settings.preset_folds = preset_folds;
    settings.thumb_cache_mb = thumb_cache_mb;
    settings.preview_cache_mb = preview_cache_mb;
    settings.network_poll_minutes = network_poll_minutes;
    settings.import = import;
    settings.update = update;
    settings.match_unchecked = match_unchecked;
    settings.crop_start = crop_start;
    settings.crop_last = crop_last;
    settings.crop_last_portrait = crop_last_portrait;
    settings.crop_saved_aspects = crop_saved_aspects;
    settings.crop_overlay = crop_overlay;
    settings.crop_overlay_turn = crop_overlay_turn;
    settings.fill_choice = fill_choice;
    settings.object_fine = object_fine;
    settings.subject_fine = subject_fine;
    settings.ui_scale = ui_scale;
    settings.keys = keys;
    settings.settings_category = settings_category;
    settings.theme = theme;
    settings.scroll_bars = scroll_bars;
    settings.double_click = double_click;
    settings.library_return = library_return;
    settings.side_buttons = side_buttons;
    settings.scroll_bar_size = scroll_bar_size;
    settings.language = language;
    settings.windows = windows;
    settings.ui_scale_system = crate::window_fit::scale::system_seen().unwrap_or(ui_scale_system);
    if panes_from_file {
        settings.hide_left = hide_left;
        settings.hide_right = hide_right;
        settings.hide_strip = hide_strip;
        settings.hide_grid_strip = hide_grid_strip;
        settings.sidebars = sidebars;
        settings.bars = bars;
        settings.library_right_set = library_right_set;
        settings.tab_kept_strip = tab_kept_strip;
        settings.tab_kept_grid_strip = tab_kept_grid_strip;
    }
    settings
}

/// The panel's choices as last written, shared by the timer that
/// writes them as they change and the close's write.
#[derive(Clone)]
pub(crate) struct Choices {
    last: Rc<RefCell<settings::Settings>>,
    /// The file would not parse at the start and was set aside: until
    /// something writes it again the close writes nothing, the
    /// defaults on show being no one's choice.
    set_aside: bool,
    panes_from_file: bool,
}

impl Choices {
    /// As the run starts; `set_aside` from `Settings::load_at_start`.
    pub(crate) fn new(app: &App, st: &State, set_aside: bool, panes_from_file: bool) -> Self {
        Choices {
            last: Rc::new(RefCell::new(gathered(app, st))),
            set_aside,
            panes_from_file,
        }
    }

    /// Written into the file as it stands when a choice has changed
    /// since the last write, and at the close (`closing`) unless held.
    /// Merged over the file there, so the close keeps what another
    /// path wrote and what only it writes (the system's scale).
    pub(crate) fn write(&self, app: &App, st: &State, closing: bool) {
        let now = gathered(app, st);
        let held =
            self.set_aside && settings::path().is_some_and(|p| !settings::Settings::written(&p));
        if *self.last.borrow() == now && (!closing || held) {
            return;
        }
        tracing::debug!("settings: the panel's choices written");
        let panes = self.panes_from_file;
        settings::Settings::change(|file| {
            *file = merged(now.clone(), std::mem::take(file), panes);
            // The window as it closes, at the close alone: not as it is
            // dragged, for a write a second.
            if closing {
                crate::window_fit::kept::store(&mut file.windows);
            }
        });
        *self.last.borrow_mut() = now;
    }
}

/// A timer that writes the panel's choices whenever they differ from
/// the last written, so a run that ends without the close's write (a
/// Mac's Quit, a crash) keeps them. Polled rather than wired to each
/// control, so a choice added to `remember` is kept with no more work.
pub(crate) fn keep_choices(app: &App, state: &Rc<Shared>, choices: &Choices) -> slint::Timer {
    let (app_weak, state, choices) = (app.as_weak(), state.clone(), choices.clone());
    let timer = slint::Timer::default();
    timer.start(slint::TimerMode::Repeated, CHOICES_EVERY, move || {
        // The buffers a raw's length pooled and unused past their idle
        // time let go, whether or not a reader calls in.
        greycard_core::decode::expire_pooled();
        // The stall watch's look, whoever holds the state.
        if let Some(app) = app_weak.upgrade() {
            crate::panel::stall::tick(&app);
        }
        let (Some(app), Ok(mut st)) = (app_weak.upgrade(), state.try_borrow_mut()) else {
            return;
        };
        choices.write(&app, &st, false);
        keep_last_file(&mut st, &app);
        let now = std::time::Instant::now();
        crate::panel::develop_wait::tick(&st, &app, now);
        crate::panel::drag::tick(now, || {
            if let Some(renderer) = st.develop.renderer.as_ref() {
                renderer.poll_done();
            }
        });
    });
    timer
}

/// The words the panel shows before any frame is open, in the window's
/// language: the adjustments' list with Global alone, and the lens
/// picker with its first row. The window holds none of its own, so
/// nothing shows English under another language.
pub(crate) fn show_unopened(app: &App) {
    crate::panel::edit::show_names(&Edit::default(), app);
    crate::panel::assets::show_lens_rows(
        &crate::worker::LensReport::Unread,
        &[],
        &greycard_edit::LensChoice::FromFile,
        &[],
        app,
    );
}

/// The panel's head as the last run left it, folded away or not.
pub(crate) fn show_head(app: &App, remembered: &settings::Settings) {
    app.set_head_folded(remembered.head_folded);
}

/// What the last run painted over the picture, the clipping warnings
/// and focus peaking; `clipping` (the command line's) turns both
/// warnings on whatever it left.
pub(crate) fn show_overlays(app: &App, clipping: bool, remembered: &settings::Settings) {
    app.set_warn_shadows(clipping || remembered.warn_shadows);
    app.set_warn_highlights(clipping || remembered.warn_highlights);
    app.set_peaking(remembered.peaking);
}

/// Whether the picture on screen waits for nothing asked for besides its
/// develop: a mask, a part, a landscape, the corners past the edge, or
/// the look and profile it names. A shape the worker answered by failing, for the file
/// open now, is answered.
pub(crate) fn nothing_to_come(st: &State) -> bool {
    st.develop.asked.iter().all(|(key, shape)| {
        st.develop
            .masks_failed
            .get(key)
            .is_some_and(|(s, f)| s == shape && *f == st.develop.learned_of)
    }) && st.develop.part_pending.is_none()
        && st.develop.landscape_pending.is_none()
        && !crate::panel::corners::coming(st)
        && !st.develop.by_name.out()
}

/// What the frame loop hands [`develop_view`] beside the window and
/// the edit: the zoom drawn, the view's center, the adjustment
/// chosen, the develop's size and the frame on show, the white, the
/// baked masks, the picture's kind, the profile's tone, the quarter
/// turns the develop lags by, and what is past the picture's edge.
pub(crate) struct Drawn {
    pub(crate) zoom: f32,
    pub(crate) center: (f32, f32),
    pub(crate) target: Option<usize>,
    pub(crate) source: (f32, f32),
    pub(crate) frame: greycard_edit::geometry::Frame,
    pub(crate) white: [[f32; 3]; 3],
    pub(crate) locals: Vec<crate::finish::Local>,
    pub(crate) kind: crate::finish::Source,
    pub(crate) tone: Option<greycard_render::profile_tone::ProfileTone>,
    pub(crate) lag: u8,
    pub(crate) past: crate::panel::corners::Past,
}

/// How a view of the picture is laid over and round: the overlays, the
/// canvas, and the switches of the window it is drawn in.
pub(crate) struct Shown {
    /// Picture pixels as blocks past 1:1 (the actual pixels switch).
    pub(crate) blocks: bool,
    /// The whole source is on view with the crop over it.
    pub(crate) cropping: bool,
    pub(crate) warn: render::Warn,
    pub(crate) clipping: Option<scope::ClipEnd>,
    pub(crate) peaking: Option<[f32; 3]>,
    pub(crate) show_mask: Option<usize>,
    pub(crate) show_sharpen: bool,
    pub(crate) show_output_sharpen: bool,
    pub(crate) canvas: [f32; 3],
}

impl Shown {
    /// As the main window has them, `target` the adjustment chosen.
    pub(crate) fn of(app: &App, target: Option<usize>) -> Self {
        // What Alt shows during a drag, beside what the panel's own switches do.
        let (clipping, alt_sharpen, alt_output_sharpen) = match app.get_alt_view() {
            AltView::None => (None, false, false),
            AltView::Highlights => (Some(scope::ClipEnd::Highlights), false, false),
            AltView::Shadows => (Some(scope::ClipEnd::Shadows), false, false),
            AltView::SharpenMask => (None, true, false),
            AltView::OutputSharpenMask => (None, false, true),
        };
        Self {
            blocks: app.get_actual_pixels(),
            cropping: app.get_crop_mode(),
            warn: render::Warn {
                shadows: app.get_warn_shadows(),
                highlights: app.get_warn_highlights(),
            },
            clipping,
            peaking: peaking_of(app),
            show_mask: crate::panel::mask::shown_mask(app, target),
            show_sharpen: (app.get_show_sharpen_mask() || alt_sharpen) && app.get_sharpen(),
            show_output_sharpen: (app.get_show_output_sharpen_mask() || alt_output_sharpen)
                && app.get_output_sharpen_enabled(),
            canvas: canvas_of(app),
        }
    }
}

/// The main window's view of the develop ([`view_of`]), its overlays,
/// canvas, and switches as the window has them.
pub(crate) fn develop_view(app: &App, edit: &Edit, d: Drawn) -> View {
    let shown = Shown::of(app, d.target);
    view_of(edit, d, shown)
}

/// The view the develop is drawn through: the look's fields from
/// `with_look`, the one place they are read from an edit, named one
/// by one with every other field, so that a field added to `View` is
/// a compile error here rather than blank's value; and what is laid
/// over it as `shown` says. Nothing of the main window's is read here,
/// so any view of the picture is drawn through it.
pub(crate) fn view_of(edit: &Edit, d: Drawn, shown: Shown) -> View {
    let View {
        light,
        mixer,
        color,
        bw,
        tint,
        curves,
        display_curve,
        vignette,
        grain,
        film_grain,
        output_sharpen,
        ..
    } = View::with_look(edit);
    let (sw, sh) = d.source;
    View {
        zoom: d.zoom,
        // The view is in the develop's own pixels.
        pixel: 1.0,
        blocks: shown.blocks,
        center: d.center,
        on_grid: true,
        light,
        mixer,
        color,
        bw,
        tint,
        curves,
        vignette,
        grain,
        film_grain,
        output_sharpen,
        matrix: edit.geometry.matrix(sw, sh),
        persp: edit.geometry.perspective(sw, sh),
        plane: edit.geometry.plane_size(sw, sh),
        cubic: edit.geometry.resamples(),
        empty_black: edit.geometry.past_edge && !shown.cropping,
        past: d.past.shows,
        past_within: d.past.within,
        weigh_share: false,
        frame_origin: d.frame.origin,
        frame_size: d.frame.size,
        white: d.white,
        locals: d.locals,
        warn: shown.warn,
        clipping: shown.clipping,
        peaking: shown.peaking,
        show_mask: shown.show_mask,
        show_sharpen: shown.show_sharpen,
        show_output_sharpen: shown.show_output_sharpen,
        mask_alone: false,
        weigh_by: None,
        canvas: shown.canvas,
        source: d.kind.lifted(edit),
        display_curve,
        profile_tone: d.tone,
        source_turn: d.lag,
    }
}

/// Focus peaking's paint, the theme's, when it is on.
pub(crate) fn peaking_of(app: &App) -> Option<[f32; 3]> {
    app.get_peaking().then(|| {
        let c = app.global::<crate::Theme>().get_peaking();
        interface_rgb([c.red(), c.green(), c.blue()].map(|v| v as f32 / 255.0))
    })
}

/// The canvas past the frame, the grey of the panel behind the
/// viewport.
pub(crate) fn canvas_of(app: &App) -> [f32; 3] {
    interface_rgb(render::canvas_rgb(app.get_canvas_choice()))
}

// An interface color the viewport's shader writes, as the window draws
// the interface: re-encoded on a Mac whose window is tagged with the
// monitor's space, as it is elsewhere.
#[cfg(target_os = "macos")]
use crate::layer_space::interface_rgb;
#[cfg(not(target_os = "macos"))]
fn interface_rgb(rgb: [f32; 3]) -> [f32; 3] {
    rgb
}

/// The panel's choices, to keep for the next run. What the panel
/// does not own — the last file, the Settings sheet's two and the
/// lens offer's answer, each written to the file when it changes —
/// is put back from the file by the caller.
pub(crate) fn remember(app: &App) -> settings::Settings {
    let strips = crate::panes::strips(app);
    let tab_strips = crate::panes::tab_kept_strips(app);
    settings::Settings {
        shared: settings::Shared {
            export: read_sheet(app),
            // Kept by the caller: the list is the state's, not the panel's.
            export_presets: Vec::new(),
            export_preset: chosen_preset(app).unwrap_or_default(),
            // Kept apart, all of them: the last file is written as soon
            // as a file develops (or Cull's loupe has drawn it and it
            // settles), the sidecars' two as the Settings sheet
            // changes them. The caller fills them in from disk.
            xmp_sidecars: false,
            sidecars_in_folder: false,
            jpegs_apart: false,
            // As the Settings sheet's switch is flipped.
            lens_on_new: true,
            // As its row is chosen.
            default_preset: String::new(),
            last_file: String::new(),
            // Kept as the sheet's fields take them: the caller keeps
            // the file's.
            author: String::new(),
            copyright: String::new(),
            // Written as Settings, Models changes it: the caller keeps
            // the file's.
            models_folder: String::new(),
        },
        // Kept by the caller: written when a chooser answers.
        export_last_folder: String::new(),
        // Kept by the caller: written when a profile is loaded.
        export_profiles: Vec::new(),
        // Written as the first export starts; the caller keeps the file's.
        exported: false,
        export_reveal_done: app.get_export_reveal_done(),
        // Updated immediately when a preset export starts; preserved from disk on save.
        export_recent_presets: Vec::new(),
        // Written as an app is added or taken off; the caller keeps the
        // file's.
        edit_in: Vec::new(),
        scope: app.get_scope().into(),
        curve_mode: app.get_curve_mode().into(),
        warn_shadows: app.get_warn_shadows(),
        warn_highlights: app.get_warn_highlights(),
        peaking: app.get_peaking(),
        head_folded: app.get_head_folded(),
        proof_profile: proof_settings(app)
            .map(|p| p.profile.key())
            .unwrap_or_default(),
        proof_intent: app.get_proof_intent().into(),
        gamut_warning: app.get_gamut_warning(),
        display_profile: display_key(app),
        monitor_pinned: pinned_monitor(app),
        canvas_color: render::canvas_name(app.get_canvas_choice()).to_string(),
        // The state's, put in by `take_state_choices`.
        mat: false,
        // The state's, put in by `take_state_choices`.
        zoom_fill: false,
        user_zoom: Some(app.get_click_zoom().clamp(0.02, 16.0)),
        // Written as the switch is flipped; the caller keeps the file's.
        actual_pixels: false,
        // Written as the switch is flipped; the caller keeps the file's.
        keep_zoom: false,
        collapsed: read_folds(app),
        unfolded: read_unfolded(app),
        section_orders: crate::panel::order::read(app),
        shares: crate::panel::shares::read(app),
        // Written as the switch is flipped; the caller keeps the file's.
        one_section: false,
        // Written as the switch is flipped; the caller keeps the file's.
        strip_centered: false,
        grid_cell: app.get_grid_cell(),
        // Written as the switch is flipped; the caller keeps the file's.
        grid_wheel: true,
        // Written when toggled, so `merged` preserves the saved value.
        info_expanded: false,
        // Written when picked, as the one above.
        metadata_fields: String::new(),
        lightbox_across: app.get_lightbox_across(),
        range_sample: app.get_range_sample(),
        // The lightbox puts the panes away for as long as it is on:
        // what is kept is how they were before it.
        hide_left: if app.get_lightbox() {
            app.get_lightbox_left_was()
        } else {
            app.get_left_hidden()
        },
        hide_right: if app.get_lightbox() {
            app.get_lightbox_right_was()
        } else {
            app.get_right_hidden()
        },
        hide_strip: strips.view,
        hide_grid_strip: strips.grid,
        sidebars: crate::panes::folds(app),
        bars: crate::panes::bars(app),
        tab_kept_strip: tab_strips.view,
        tab_kept_grid_strip: tab_strips.grid,
        library_right_set: Some(app.get_library_right_set()),
        // The sizes stand while their panes are away, the lightbox's
        // or the keys'.
        left_width: crate::panel::sizes::left(app),
        right_width: crate::panel::sizes::right(app),
        strip_photo: crate::panel::sizes::strip(app),
        mask_rows: crate::panel::sizes::mask_rows(app),
        // Written as a choice is made. The caller keeps the file's.
        strip_look: Default::default(),
        grid_look: Default::default(),
        // Kept apart, both: culling's switch as it is flipped, and the
        // lens and model offers' answers as they are given. The caller
        // fills them in from disk.
        cull_move_on: false,
        rating_key_clears: false,
        // Written as the Loupe's mode and Cull's switch change.
        loupe_cull: false,
        cull_developed: false,
        // Persisted when the drawn menu bar is toggled.
        menu_bar_shown: false,
        lenses_declined: false,
        models_asked: false,
        // Written as the RawTherapee offer is answered.
        rawtherapee_answered: Vec::new(),
        // Written as a star or a fold changes; the caller keeps the file's.
        preset_favorites: Vec::new(),
        preset_folds: Vec::new(),
        // Written as each folder opens.
        recent_folders: Vec::new(),
        recent_collections: Vec::new(),
        // Written as the Settings sheet's rows are chosen.
        start_folder: String::new(),
        last_grid: app.get_grid_open() && !app.get_lightbox(),
        start_view: String::new(),
        filter_bar: true,
        // Written as they are chosen; the caller keeps the file's.
        filter_columns: Vec::new(),
        filter_tabs: Vec::new(),
        filter_tabs_loupe: Vec::new(),
        // Written as the tree's switch is flipped.
        folder_tree_subfolders: false,
        // Written as a list opens.
        open_folder: String::new(),
        // Written as a folder is made from the tree, or found filled.
        made_folders: Vec::new(),
        // Written as the profile list's switch is flipped.
        profiles_all_cameras: false,
        // Not the panel's either: the settings file is where it is set.
        thumb_cache_mb: 0,
        preview_cache_mb: 0,
        network_poll_minutes: 0,
        // Written as an import starts.
        import: settings::ImportChoices::default(),
        // The state's, filled in by the caller.
        filter: filter::Saved::default(),
        // Written as a view's order is chosen.
        sort: crate::sort::Kept::default(),
        // Written as the check answers and as the switch flips.
        update: crate::update::Kept::default(),
        // Written as the match sheet's boxes are ticked.
        match_unchecked: Vec::new(),
        sync_shift: settings::SyncShift {
            temperature: app.get_sync_shift_temperature(),
            tint: app.get_sync_shift_tint(),
            exposure: app.get_sync_shift_exposure(),
        },
        // Written as the Settings sheet's row is chosen, and as an
        // aspect is picked from the crop's list.
        crop_start: String::new(),
        crop_last: String::new(),
        crop_last_portrait: None,
        crop_saved_aspects: Vec::new(),
        // Written as a guide is chosen or turned, in the crop's list
        // or by its keys.
        crop_overlay: String::new(),
        crop_overlay_turn: 0,
        // Written as the Fill's choice is made, in the panel or the
        // Settings sheet.
        fill_choice: String::new(),
        // Written as a card's Fine edges switch is flipped.
        object_fine: false,
        subject_fine: false,
        // Written as the Settings sheet's row is chosen; the system's
        // own scale from what the window saw, by the caller.
        ui_scale: 100,
        ui_scale_system: 0.0,
        // Written as a key is bound in the Settings sheet.
        keys: Default::default(),
        // Written as the Settings sheet's category is chosen.
        settings_category: String::new(),
        // Written as the Settings sheet's theme is chosen.
        theme: String::new(),
        // Written as the Settings sheet's scroll bar rows are chosen.
        scroll_bars: String::new(),
        double_click: String::new(),
        library_return: String::new(),
        side_buttons: String::new(),
        scroll_bar_size: String::new(),
        // Written as the Settings sheet's language is chosen.
        language: String::new(),
        // The window's own, put on the file at the close (`Choices`).
        windows: Default::default(),
    }
}

/// Whether the run opens as the last closed the window and keeps it for
/// the next: not one the command line owns (a capture, a timing run,
/// keys sent), whose window must open the same on every machine, nor
/// one sized by `--window`, which wins over the kept size. A
/// headless run has no window, and the test harness none of winit's.
pub(crate) fn keeps_window(cli: &crate::Cli) -> bool {
    !scripted_start(cli) && cli.keys.is_none() && cli.window.is_none()
}

/// Whether the command line owns this run's start: a capture or a
/// timing run, which nobody is at. Such a run deletes nothing, opens in
/// no mode the last session left, and keeps none for the next.
pub(crate) fn scripted_start(cli: &crate::Cli) -> bool {
    cli.snapshot.is_some()
        || cli.screenshot.is_some()
        || cli.time_sharpen.is_some()
        || cli.time_clarity.is_some()
        || cli.time_dehaze.is_some()
        || cli.time_texture.is_some()
        || !cli.time_drag.is_empty()
        || cli.time_cull.is_some()
        || cli.time_select.is_some()
        || cli.time_scroll.is_some()
}

/// Whether the command line's flags, not the last session, say what the
/// run opens on: a scripted start, or one that opens in Cull.
fn flags_own(cli: &crate::Cli) -> bool {
    scripted_start(cli)
        || cli.cull
        || cli.cull_compare.is_some()
        || cli.cull_key.is_some()
        || cli.cull_develop
        || cli.ask_rejects
        || cli.move_rejects
}

/// Whether a run with no path may open the folder the last one had open,
/// with those under it. One whose flags act on the list or its first
/// frame may not, and opens the last folder from the disk: its
/// `--preset` and `--also` are for that list, its `--filter` waits on
/// that folder's pass, and its `--move-rejects` moves that folder's
/// rejects and none from the folders under another.
fn restores_folder(cli: &crate::Cli) -> bool {
    !crate::open_note::scripted(cli)
        && !flags_own(cli)
        && cli.filter.is_none()
        && cli.preset.is_none()
        && cli.also.is_empty()
}

/// The status line on a first run.
pub(crate) fn first_run_line() -> String {
    tr!(
        "Library and Loupe, top left (or G), switch between the grid \
     and one frame; Cull and Develop (C and D) work on the frame in the Loupe; ? lists the keys"
    )
}

/// The absolute path of the file now open, kept for the next run to
/// jump back to; skipped for a screenshot, a snapshot or a one-shot
/// export, which should leave the user's settings alone.
pub(crate) fn remember_last_file(st: &mut State) {
    if leaves_settings_alone(st) {
        return;
    }
    let Some(path) = st.current.and_then(|i| st.path_at(i)) else {
        return;
    };
    // Without Windows' `\\?\` prefix: the next launch lists the folder
    // this names, and every path in its list begins as this one does.
    let Ok(path) = dunce::canonicalize(path) else {
        return;
    };
    // The develop's file is the last one now: a frame chosen before it
    // is owed no more.
    st.culling.owed = None;
    // Every develop lands here; the file only writes when the file
    // open has changed.
    // Noted before its picture goes up, should putting it up be what
    // ends the process (`open_note`); not for a develop of it again.
    crate::open_note::opening(&path);
    // The first at once; one within a second of it at the choices' tick,
    // so arrowing through frames already developed waits for the disk
    // once a second at most, not at every frame.
    st.culling.landed = Some(path);
    let every = st.culling.landed_every;
    if (st.culling.landed_kept).is_none_or(|at| at.elapsed() >= every) {
        keep_landed(st);
    }
}

/// The file last open: the last develop's, though its write still waits
/// for the tick (`remember_last_file`), else the settings'.
pub(crate) fn last_file(st: &State) -> Option<PathBuf> {
    st.culling.landed.clone().or_else(|| {
        let last = settings::Settings::load().shared.last_file;
        (!last.is_empty()).then(|| PathBuf::from(last))
    })
}

/// The file of the last develop to land, written if it is still owed.
fn keep_landed(st: &mut State) {
    let Some(path) = st.culling.landed.take() else {
        return;
    };
    st.culling.landed_kept = Some(std::time::Instant::now());
    let path = path.to_string_lossy().into_owned();
    settings::Settings::change(|s| s.shared.last_file = path);
}

/// A run that leaves the user's settings alone: a screenshot, a
/// snapshot or a one-shot export. `batch` as well: a snapshot's path
/// is taken at the capture, and a develop that lands after it (a
/// `--menu` over another frame) must not write the user's settings
/// either.
fn leaves_settings_alone(st: &State) -> bool {
    st.window.batch || st.launch.screenshot.is_some() || st.launch.snapshot.is_some()
}

/// The settings' start folder (`chosen`), last file (`last`), and the
/// folder open (`open`) as far as a launch may read them, the last none
/// when empty or gone. We look at each folder first, together,
/// by the roots' looks ([`crate::roots::answers_of`]), off the window's
/// thread, and take one that has not answered within a look's wait as
/// gone for this start, saying so in the log, as we do a start folder
/// not there. We keep the last file while it is still a file: one
/// moved or deleted since is none, and the launch falls back as with
/// no last file. A share that answers later is looked at afresh by the
/// roots' looks; nothing here holds it.
pub(crate) fn launch_paths(
    chosen: &str,
    last: &str,
    open: &str,
) -> (String, Option<PathBuf>, Option<PathBuf>) {
    // Up to 0.15 the last file was written with Windows' `\\?\` prefix.
    let last = (!last.is_empty()).then(|| dunce::simplified(Path::new(last)).to_path_buf());
    let last_dir = last
        .as_deref()
        .and_then(Path::parent)
        .filter(|d| !d.as_os_str().is_empty())
        .map(Path::to_path_buf);
    let asked: Vec<PathBuf> = (!chosen.is_empty())
        .then(|| PathBuf::from(chosen))
        .into_iter()
        .chain(last_dir.clone())
        .chain((!open.is_empty()).then(|| PathBuf::from(open)))
        .collect();
    let answers = crate::roots::answers_of(&asked, crate::roots::ROOT_WAIT);
    let answer = |p: &Path| {
        let answer = answers.get(p).copied().flatten();
        if answer.is_none() {
            tracing::warn!(
                "launch: {} did not answer within {} s; taken as gone for this start",
                p.display(),
                crate::roots::ROOT_WAIT.as_secs()
            );
        }
        answer
    };
    let chosen = match (!chosen.is_empty()).then(|| answer(Path::new(chosen))) {
        Some(Some(true)) => chosen.to_string(),
        Some(Some(false)) => {
            tracing::info!("start folder {chosen} is not there; the last folder");
            String::new()
        }
        Some(None) | None => String::new(),
    };
    let last = match last_dir.as_deref().map(answer) {
        Some(Some(true)) => last.filter(|p| p.is_file()),
        _ => None,
    };
    let open = (!open.is_empty())
        .then(|| PathBuf::from(open))
        .filter(|dir| answer(dir) == Some(true));
    (chosen, last, open)
}

/// The view of the library a launch opens once its index is.
#[derive(Debug, Clone, PartialEq, Eq)]
enum StartView {
    /// The start folder's, with no frames of its own.
    Chosen(crate::roots::View),
    /// The folder the last run had open, with those under it. It gives
    /// way to the last file's folder when the index has nothing in it.
    Restored(crate::roots::View),
}

/// The view a launch opens once its index is, waited for, with the last
/// file's folder kept in case it does not come.
fn await_view(st: &mut State, start: StartView, last_file: Option<&Path>) {
    let view = match start {
        StartView::Chosen(view) => view,
        StartView::Restored(view) => {
            st.launch.restored = Some(view.clone());
            view
        }
    };
    st.views.library.wanted = Some(view);
    st.views.library.awaiting = st.window.batch;
    st.launch.last_folder = last_file.and_then(Path::parent).map(Path::to_path_buf);
}

/// The frame a launch with no path starts on: the last file, in a list
/// of its own (`listed`) or in the view restored, which so goes round
/// one the last launch died opening too; the first in the start
/// folder's view.
fn start_select(
    listed: bool,
    view: Option<&StartView>,
    last_file: Option<&Path>,
) -> crate::roots::Select {
    if listed || matches!(view, Some(StartView::Restored(_))) {
        crate::roots::Select::Last(last_file.map(Path::to_path_buf))
    } else {
        crate::roots::Select::Row(0)
    }
}

/// The file a launch starting on `select` opens again, for the open note.
fn restoring(select: &crate::roots::Select) -> Option<&Path> {
    match select {
        crate::roots::Select::Last(file) => file.as_deref(),
        _ => None,
    }
}

/// The folder a launch opens in place of a view that will not come,
/// there being no index: the last one, kept for that. None when it has
/// a list of its own (`listed`) or the view is still to come.
fn folder_instead(st: &mut State, listed: bool) -> Option<PathBuf> {
    if listed || st.views.library.wanted.is_some() {
        return None;
    }
    st.launch.restored = None;
    st.launch.last_folder.take()
}

/// A launch with no path decided: the last file it restores (as
/// [`launch_paths`] finds it), and the frames or the view it opens
/// ([`start_open`]). With `subfolders` on and no start folder to open,
/// that is the folder the last run had `open`, with those under it, when
/// it is there and under a root; from a settings file that names none,
/// the last file's folder. An `open` of `None` restores no view, whatever
/// the switch. We neither list nor choose a folder that has not
/// answered; one that has is listed as before, however long it takes.
fn start_decision<T>(
    roots: &greycard_library::Roots,
    chosen: &str,
    subfolders: bool,
    open: Option<&str>,
    last: &str,
    list: impl Fn(&Path) -> Option<Vec<T>>,
) -> (Option<PathBuf>, Vec<T>, Option<StartView>) {
    let open = open.filter(|_| subfolders);
    let (chosen, last_file, open_dir) = launch_paths(chosen, last, open.unwrap_or_default());
    let last_dir = last_file.as_deref().and_then(Path::parent);
    let restored = match open {
        Some("") => last_dir,
        Some(_) => open_dir.as_deref(),
        None => None,
    }
    .and_then(|dir| {
        // As the start folder's: roots are kept canonical.
        let dir = dunce::canonicalize(dir).unwrap_or_else(|_| greycard_library::roots::tidy(dir));
        let root = roots.root_of(&dir)?;
        Some(crate::tree::view_for(root, &dir, true))
    });
    // The last folder is listed only when no view is restored.
    let last_dir = last_dir.filter(|_| restored.is_none());
    let (files, view) = start_open(roots, &chosen, subfolders, last_dir, list);
    let view = match view {
        Some(view) => Some(StartView::Chosen(view)),
        None if files.is_empty() => restored.map(StartView::Restored),
        None => None,
    };
    (last_file, files, view)
}

/// The current frame changed to `file` (or went): owed to the last file
/// for the next run, written once it settles (`keep_last_file`). Every
/// way of choosing a frame passes here (`browser::current_moved`): the
/// grid, the lightbox's sheet, the strip, Cull's loupe, Home and End,
/// an open. With a set chosen it is the current frame, the one the
/// loupe shows. A draw of another frame no longer counts: the loupe's
/// draw settles the frame only once it is of this choice
/// (`loupe_drew`).
pub(crate) fn chosen(st: &mut State, file: Option<PathBuf>) {
    if st.culling.drawn != file {
        st.culling.drawn = None;
    }
    st.culling.owed = file;
}

/// A loupe drew the open frame's picture. In Cull (its own view, or
/// the Loupe under the lightbox in Cull) the frame's picture is then up
/// and drawn, past what the open note guards, and the frame owed may be
/// written (`keep_last_file`). Not in Develop, where the camera's
/// picture stands in for a develop not landed yet: the last file moves
/// there as the develop lands (`remember_last_file`), noted as it does.
/// Not noted as opening (`open_note`) in Cull either: the next launch
/// that restores it notes it as it opens.
pub(crate) fn loupe_drew(st: &mut State) {
    if st.culling.cull.is_none() {
        return;
    }
    st.culling.drawn = st.current.and_then(|i| st.path_at(i)).cloned();
}

/// The frame chosen, written as the last file if it is owed: from the
/// timer that keeps the panel's choices (so a run of arrow keys writes
/// once a tick at most, and the frame it rests on is in the file a
/// second after at most), at the loop's exit, and after the loop
/// returns (a lost device's way out, which may skip the exit's hook):
/// the owe is spent by the first, so the file is written once. Only
/// while it is still the open frame: one left since (another folder,
/// Develop on another frame) is no longer what the user sees, and the
/// owe goes. And only where nothing the open note guards (`open_note`)
/// is still to come for it: in Cull, from a sheet of tiles (the
/// Library's grid, the lightbox's) at once, since Cull develops nothing
/// and a sheet puts up no full picture, and in the loupe once it has
/// drawn the frame since it was chosen. A frame chosen on a sheet in
/// Cull is so written before its camera picture is fetched, which runs
/// on threads that catch a panic. In Develop, the grid or not, a
/// develop of the frame is running, and the last file waits for it to
/// land (`remember_last_file`), noted as it does. Until then the owe
/// waits.
///
/// A develop's file held back by `remember_last_file` goes first: it
/// landed before the frame owed was chosen, or no frame is owed.
pub(crate) fn keep_last_file(st: &mut State, app: &App) {
    keep_landed(st);
    let Some(owed) = st.culling.owed.clone() else {
        return;
    };
    if st.current.and_then(|i| st.path_at(i)) != Some(&owed) {
        st.culling.owed = None;
        return;
    }
    // A run the command line owns writes no frame chosen
    // (`Launch::owned`); Develop's own path keeps its narrower guard.
    if leaves_settings_alone(st) || st.launch.owned {
        st.culling.owed = None;
        return;
    }
    let settled = st.culling.cull.is_some()
        && (app.get_grid_open() || st.culling.drawn.as_ref() == Some(&owed));
    if !settled {
        return;
    }
    st.culling.owed = None;
    // Gone since it was chosen (moved, deleted): the file keeps the
    // last it had, and a launch falls back from a file gone.
    let Ok(path) = dunce::canonicalize(&owed) else {
        return;
    };
    let path = path.to_string_lossy().into_owned();
    settings::Settings::change(|s| s.shared.last_file = path);
}

/// The panel's names for a profile that is the system's, and for one
/// that is a file.
pub(crate) const SYSTEM: &str = "System";

pub(crate) const FILE: &str = "File";

/// What a frame starts from: the develop that landed since the last,
/// if one did, whether the frame is drawn by the culling loupe, and
/// the kind the view finishes the picture on the GPU as.
pub(crate) struct Landing {
    pub(crate) pending: Option<crate::panel::deliver::Landed>,
    /// Culling, or a camera picture standing in for a develop:
    /// `cull_frame` draws the frame, not the develop view.
    pub(crate) loupe: bool,
    pub(crate) kind: finish::Source,
}

/// The start of every frame: a develop that has landed goes up.
///
/// The camera picture standing in for it comes down — for that
/// develop, or a later one of the same frame, and never the other way
/// about; a develop asked for before the frame on the panel was chosen
/// is a picture of another frame and leaves it standing. The picture
/// goes onto the GPU with its kind and, drawn as the develop view's
/// own frame, its size, its turn, the crop it opens under and its
/// white become the open frame's.
pub(crate) fn land_pending(st: &mut State, app: &App) -> Landing {
    let pending = st.develop.pending.take();
    if let Some(landed) = &pending {
        develop_landed(st, app, landed.generation);
        picture_up(&mut st.develop, landed);
        crate::panel::original::went_up(st, landed);
    }
    // A pick on a share with nothing of its own in hand draws empty,
    // through the loupe, rather than the develop of the frame before.
    let loupe = crate::panel::cull::loupe_draws(st);
    if !loupe && let Some(landed) = &pending {
        let (w, h) = (landed.image.width(), landed.image.height());
        st.develop.source_size = (w, h);
        // A turn pressed since its delivery stands it on end again.
        settle_source_size(st);
        // A panel over a copy that waited on the frame's shape (§724):
        // this develop measures the frame, or something did meanwhile,
        // and the panel takes its state as measured.
        crate::panel::browser::panel_settled(st, app);
        crate::panel::crop::start_landed(st, app);
        app.set_shot_size(size_text(w, h).into());
        st.develop.base_white = Some(landed.white);
        st.develop.white_cache = None;
    }
    Landing {
        pending,
        loupe,
        kind: drawn_kind(st),
    }
}

/// The edit the viewport draws the picture on the GPU under: the held
/// one while that picture is an earlier frame's, the frame's Original
/// while it shows, a history or snapshot row's while one is under the
/// pointer, else the panel's.
pub(crate) fn view_edit(st: &State, panel: &Edit) -> Edit {
    st.develop
        .held
        .clone()
        .or_else(|| crate::panel::original::shown(st).cloned())
        .or_else(|| st.develop.peek.clone())
        .unwrap_or_else(|| panel.clone())
}

/// A launch with no path: the frames to open as a folder, or else the
/// view of the library to open once its index is. The chosen start
/// folder with no frames of its own opens as a click on its row in the
/// folder tree does, when it is a root or under one: its folders as
/// tiles, or with `subfolders` the frames under it. One under no root
/// gives way to the last folder, `last`, as one gone does.
fn start_open<T>(
    roots: &greycard_library::Roots,
    chosen: &str,
    subfolders: bool,
    last: Option<&Path>,
    list: impl Fn(&Path) -> Option<Vec<T>>,
) -> (Vec<T>, Option<crate::roots::View>) {
    let folder = match settings::start_listing(chosen, last, &list) {
        settings::Start::Frames(files) => return (files, None),
        settings::Start::Nothing => return (Vec::new(), None),
        settings::Start::Bare(folder) => folder,
    };
    // Roots are kept canonical, as the index keeps its folders; the
    // chosen folder is taken as written, and is there.
    let folder =
        dunce::canonicalize(&folder).unwrap_or_else(|_| greycard_library::roots::tidy(&folder));
    if let Some(root) = roots.root_of(&folder) {
        tracing::info!("start folder {chosen} has no frames of its own; its view in the library");
        return (
            Vec::new(),
            Some(crate::tree::view_for(root, &folder, subfolders)),
        );
    }
    tracing::info!(
        "start folder {chosen} has no frames and is under no root; the last folder, if any"
    );
    match settings::start_listing("", last, &list) {
        settings::Start::Frames(files) => (files, None),
        settings::Start::Bare(_) | settings::Start::Nothing => (Vec::new(), None),
    }
}

/// The picture's size for the panel: "6000 \u{d7} 4000 \u{b7} 24 MP".
/// The megapixels are rounded to the nearest whole one, as a camera
/// is named, and to a tenth below ten, where a whole one would be
/// coarse.
pub(crate) fn size_text(width: u32, height: u32) -> String {
    let mp = width as f64 * height as f64 / 1e6;
    let mp = if mp < 10.0 {
        format!("{mp:.1}")
    } else {
        format!("{}", mp.round() as u64)
    };
    format!("{width} \u{d7} {height} \u{b7} {mp} MP")
}

/// The variable that says when the viewport builds its shader's
/// variants: a diagnostic, for a driver that might not take them.
const SHADER_VARIANTS: &str = "GREYCARD_SHADER_VARIANTS";

/// [`SHADER_VARIANTS`]'s value read: `Ok(None)` unset, `Ok(Some(_))`
/// the build it names, whatever its case, and `Err(())` a value it
/// does not know.
fn shader_variants(value: Option<&str>) -> Result<Option<crate::render::VariantBuild>, ()> {
    use crate::render::VariantBuild;
    let Some(value) = value else {
        return Ok(None);
    };
    match value.trim().to_ascii_lowercase().as_str() {
        "off" => Ok(Some(VariantBuild::Off)),
        "at-once" => Ok(Some(VariantBuild::AtOnce)),
        "behind" => Ok(Some(VariantBuild::Behind)),
        _ => Err(()),
    }
}

/// The window's variant build: behind the frames unless
/// [`SHADER_VARIANTS`] says otherwise, read here once and said in the
/// log.
fn variant_build_said() -> crate::render::VariantBuild {
    use crate::render::VariantBuild;
    let value = std::env::var_os(SHADER_VARIANTS).map(|v| v.to_string_lossy().into_owned());
    let (build, chosen) = match shader_variants(value.as_deref()) {
        Ok(Some(build)) => (build, true),
        Ok(None) => (VariantBuild::Behind, false),
        Err(()) => {
            tracing::warn!(
                "{SHADER_VARIANTS}={:?} is not off, at-once, or behind; left at behind",
                value.unwrap_or_default()
            );
            (VariantBuild::Behind, false)
        }
    };
    let how = match build {
        VariantBuild::Off => "off, every draw through the full shader",
        VariantBuild::AtOnce => "built at once, the frame waiting for them",
        VariantBuild::Behind => "built behind the frames",
    };
    if chosen {
        tracing::info!("viewport: shader variants {how} ({SHADER_VARIANTS})");
    } else {
        tracing::info!("viewport: shader variants {how}");
    }
    build
}

/// The variable that says whether a held Detail slider is drawn from a
/// reduced picture at fit, whatever the adapter: a diagnostic, for a
/// driver that computes it wrongly.
const HELD_REDUCE: &str = "GREYCARD_HELD_REDUCE";

/// Whether a held Detail slider is developed in full, from
/// [`HELD_REDUCE`]'s value and whether the adapter is known to be
/// `faulty` at the reduced size, and whether the value chose it: 0 is in
/// full, 1 is reduced, and unset or anything else is the adapter's.
fn held_in_full(value: Option<&str>, faulty: bool) -> (bool, bool) {
    match value.map(str::trim) {
        Some("0") => (true, true),
        Some("1") => (false, true),
        _ => (faulty, false),
    }
}

/// [`held_in_full`] on the engine's adapter, the variable read here once
/// and said in the log where either changes anything.
fn held_in_full_said(info: &greycard_gpu::wgpu::AdapterInfo) -> bool {
    let value = std::env::var_os(HELD_REDUCE).map(|v| v.to_string_lossy().into_owned());
    let faulty = greycard_gpu::held_reduce_faulty(info);
    let (full, chosen) = held_in_full(value.as_deref(), faulty);
    let how = if full {
        "developed in full"
    } else {
        "drawn reduced at fit"
    };
    if chosen {
        tracing::info!("held Detail sliders {how} ({HELD_REDUCE})");
    } else {
        if let Some(value) = value {
            tracing::warn!("{HELD_REDUCE}={value:?} is not 0 or 1; left to the adapter");
        }
        if full {
            tracing::info!(
                "held Detail sliders {how}: {} (vendor {:#x}) may compute the reduced picture \
                 wrongly (issue 739; {HELD_REDUCE}=1 draws it all the same)",
                info.name,
                info.vendor
            );
        }
    }
    full
}

#[cfg(test)]
mod tests {
    /// `GREYCARD_HELD_REDUCE` has the last word both ways; unset, or a
    /// value it does not know, leaves it to the adapter.
    #[test]
    fn held_reduce_overrides_the_adapter_both_ways() {
        use super::held_in_full as read;
        for faulty in [false, true] {
            assert_eq!(read(Some("0"), faulty), (true, true));
            assert_eq!(read(Some(" 1 "), faulty), (false, true));
            for unknown in [None, Some(""), Some("off")] {
                assert_eq!(read(unknown, faulty), (faulty, false), "{unknown:?}");
            }
        }
    }

    /// The quit returns only off Windows, its worker finished and no
    /// model opened; every other case ends at once (issue 844).
    #[test]
    fn quit_ends_at_once_on_windows_and_after_a_model_or_a_job() {
        use super::ends_at_once;
        for worker_finished in [false, true] {
            for model_loaded in [false, true] {
                for windows in [false, true] {
                    assert_eq!(
                        ends_at_once(worker_finished, model_loaded, windows),
                        !(worker_finished && !model_loaded && !windows),
                        "finished {worker_finished}, model {model_loaded}, windows {windows}"
                    );
                }
            }
        }
        assert!(!ends_at_once(true, false, false));
        assert!(ends_at_once(true, false, true));
    }

    /// `GREYCARD_SHADER_VARIANTS`: unset and unknown leave the window's
    /// choice, each value names its build, whatever its case.
    #[test]
    fn shader_variants_reads_its_values() {
        use super::shader_variants as read;
        use crate::render::VariantBuild;
        assert_eq!(read(None), Ok(None));
        assert_eq!(read(Some("off")), Ok(Some(VariantBuild::Off)));
        assert_eq!(read(Some("at-once")), Ok(Some(VariantBuild::AtOnce)));
        assert_eq!(read(Some("behind")), Ok(Some(VariantBuild::Behind)));
        assert_eq!(read(Some("OFF")), Ok(Some(VariantBuild::Off)));
        assert_eq!(read(Some(" At-Once ")), Ok(Some(VariantBuild::AtOnce)));
        assert_eq!(read(Some("on")), Err(()));
        assert_eq!(read(Some("")), Err(()));
    }
    /// Slint's defaults ask for a transparent window; the hook we hand
    /// it takes that back and leaves the rest.
    #[test]
    fn the_window_is_asked_for_opaque() {
        use slint::winit_030::winit::window::WindowAttributes;
        let slints = WindowAttributes::default()
            .with_transparent(true)
            .with_visible(false)
            .with_title("greycard");
        let ours = super::opaque_window(slints);
        assert!(!ours.transparent);
        assert!(!ours.visible);
        assert_eq!(ours.title, "greycard");
    }
    /// The viewport lays a fitted table on a raw under our curve and
    /// not under a camera profile's own; a general table under both;
    /// a picture's look whatever the switch says.
    #[test]
    fn the_viewport_sets_a_fitted_look_aside_under_the_profiles_curve() {
        use greycard_render::finish::Source;
        let table = |comment: &str| {
            let cube = format!("{comment}LUT_3D_SIZE 2\n{}", "0 0 0\n".repeat(8));
            let lut = greycard_core::lut::Lut3d::from_cube(&cube).unwrap();
            Some(greycard_core::lut::Look::new(std::sync::Arc::new(lut), 1.0).unwrap())
        };
        let (fitted, general) = (table("# display_curve: channels\n"), table(""));
        let curve = std::sync::Arc::new(
            greycard_core::tone_curve::ToneCurve::new(&[[0.0, 0.0], [1.0, 1.0]]).unwrap(),
        );
        let tone = greycard_render::profile_tone::ProfileTone::new(curve, None);
        assert!(
            look_shown(fitted.clone(), None, Source::SCENE).is_some(),
            "our curve"
        );
        assert!(
            look_shown(fitted.clone(), Some(&tone), Source::SCENE).is_none(),
            "set aside"
        );
        assert!(
            look_shown(general, Some(&tone), Source::SCENE).is_some(),
            "a general one"
        );
        assert!(
            look_shown(fitted.clone(), Some(&tone), Source::Display).is_some(),
            "a picture"
        );
        assert!(
            look_shown(fitted, None, Source::Film(Default::default())).is_none(),
            "a film's print"
        );
    }

    use super::*;
    use crate::sheet::{ExportPreset, Sheet};
    use greycard_core::image::WorkingImage;
    use greycard_edit::{Preset, Sidecar};
    use greycard_engine::headless::batch_settings;

    fn remembered_with_presets(dir: &Path) -> settings::Settings {
        let png = crate::testing::bar_png(dir, 40);
        settings::Settings {
            shared: settings::Shared {
                export: Sheet {
                    size: "Full".into(),
                    ..Sheet::default()
                },
                export_presets: vec![
                    ExportPreset {
                        name: "Web 2048".into(),
                        sheet: Sheet {
                            format: "PNG".into(),
                            size: "2048".into(),
                            metadata: "None".into(),
                            mark: "Image".into(),
                            mark_image: png.to_string_lossy().into_owned(),
                            mark_position: "Top left".into(),
                            mark_size: 25.0,
                            mark_margin: 2.0,
                            mark_opacity: 100.0,
                            on_exists: "Overwrite".into(),
                            ..Sheet::default()
                        },
                    },
                    ExportPreset {
                        name: "Print".into(),
                        sheet: Sheet::default(),
                    },
                ],
                export_preset: "Print".into(),
                ..Default::default()
            },
            ..settings::Settings::default()
        }
    }

    /// The last session's filter with ISO and focal picks opens a
    /// folder with the same picks, the held-out values dropped; over a
    /// named file, nothing.
    #[test]
    fn kept_iso_picks_open_as_the_same_picks() {
        let dir = crate::testing::scratch_dir("startup-kept-chips");
        let file = dir.join("settings.json");
        std::fs::write(
            &file,
            r#"{"filter": {"stars": 0, "exact": false, "flags": [], "labels": [],
                "text": "harbor", "facets": {"iso": ["3200", "200"], "lens": ["RF 50"]},
                "not_facets": {"iso": ["6400"], "focal": ["50"]}}}"#,
        )
        .unwrap();
        let remembered = settings::Settings::load_from(&file);
        let frame = dir.join("a.tif");
        std::fs::write(&frame, b"").unwrap();
        let cli =
            |path: &Path| Cli::try_parse_from(["greycard-ui".as_ref(), path.as_os_str()]).unwrap();
        let (filter, wanted) = opening_filter(&cli(&dir), &remembered);
        assert!(wanted.is_empty());
        assert_eq!(filter.text, "harbor");
        assert_eq!(filter.chosen(filter::Facet::Iso), ["3200", "200"]);
        assert_eq!(filter.chosen(filter::Facet::Lens), ["RF 50"]);
        assert!(filter.held_out(filter::Facet::Iso).is_empty());
        assert!(filter.held_out(filter::Facet::Focal).is_empty());
        let (filter, _) = opening_filter(&cli(&frame), &remembered);
        assert!(filter.is_empty());
        crate::testing::remove_dir_retry(&dir);
    }

    #[test]
    fn export_preset_fills_the_sheet_for_a_batch_run() {
        let dir = std::env::temp_dir().join(format!("greycard-cli-preset-{}", std::process::id()));
        crate::testing::remove_dir_retry(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let remembered = remembered_with_presets(&dir);
        let out = dir.join("out.jpg");
        let cli = Cli::try_parse_from([
            "greycard-ui".as_ref(),
            "frame.cr3".as_ref(),
            "--export".as_ref(),
            out.as_os_str(),
            "--export-preset".as_ref(),
            "web 2048".as_ref(),
        ])
        .unwrap();
        let (sheet, preset) = opening_sheet(&cli, &remembered).unwrap();
        assert_eq!(preset.as_deref(), Some("Web 2048"));
        assert_eq!(sheet, remembered.shared.export_presets[0].sheet);
        // The path's extension over the preset's format, the rest the
        // preset's, as the batch run hands it to the worker.
        let settings = batch_settings(&out, sheet.settings());
        assert_eq!(settings.format, export::Format::Jpeg);
        assert_eq!(settings.long_edge, Some(2048));
        assert_eq!(settings.metadata, export::Metadata::None);
        assert!(settings.watermark.is_some());
        assert_eq!(sheet.on_exists(), export::OnExists::Overwrite);

        // And the file it writes: 2048 on its long side, the mark a
        // quarter of it, 41 px in from the top-left corner.
        let (w, h) = (3000usize, 2000usize);
        let image = WorkingImage {
            width: w,
            height: h,
            data: vec![0.05; w * h * 3],
        };
        let mut rendered = export::render(
            &image,
            &greycard_edit::Edit::default(),
            &greycard_edit_io::Stores::user(),
            (w as u32, h as u32),
            &settings,
            &Default::default(),
            1.0,
            None,
            finish::Source::SCENE,
            None,
            None,
        );
        export::mark(&mut rendered, &settings).unwrap();
        export::write(&rendered, &settings, &out, None, &export::Origin::default()).unwrap();
        let back = image::open(&out).unwrap().into_rgb8();
        assert_eq!(back.dimensions(), (2048, 1365));
        let ground = back.get_pixel(1500, 1000).0[1];
        let lit = |x: u32, y: u32| back.get_pixel(x, y).0[1] > ground.saturating_add(60);
        // The bar is the PNG's middle half: rows 41 + 64 to 41 + 192.
        assert!(lit(41 + 256, 41 + 128));
        assert!(lit(41 + 2, 41 + 128));
        assert!(!lit(41 - 3, 41 + 128));
        assert!(lit(41 + 511 - 2, 41 + 128));
        assert!(!lit(41 + 512 + 3, 41 + 128));
        assert!(!lit(41 + 256, 41 + 20));

        // A flag's size still wins over the preset's.
        let cli = Cli::try_parse_from([
            "greycard-ui",
            "frame.cr3",
            "--export-preset",
            "Web 2048",
            "--long-edge",
            "800",
        ])
        .unwrap();
        let (sheet, _) = opening_sheet(&cli, &remembered).unwrap();
        assert_eq!(sheet.settings().long_edge, Some(800));
        assert!(sheet.settings().watermark.is_some());
        // Without the flag: the sheet as left, and the preset last on.
        let cli = Cli::try_parse_from(["greycard-ui", "frame.cr3"]).unwrap();
        let (sheet, preset) = opening_sheet(&cli, &remembered).unwrap();
        assert_eq!(sheet, remembered.shared.export);
        assert_eq!(preset.as_deref(), Some("Print"));
        // A name the settings do not have is an error that lists them.
        let cli =
            Cli::try_parse_from(["greycard-ui", "frame.cr3", "--export-preset", "Nope"]).unwrap();
        let err = opening_sheet(&cli, &remembered).unwrap_err().to_string();
        assert!(
            err.contains("Nope") && err.contains("Web 2048, Print"),
            "{err}"
        );
        crate::testing::remove_dir_retry(&dir);
    }

    #[test]
    fn size_text_reads_as_a_camera_is_named() {
        assert_eq!(size_text(6000, 4000), "6000 \u{d7} 4000 \u{b7} 24 MP");
        assert_eq!(size_text(8192, 5464), "8192 \u{d7} 5464 \u{b7} 45 MP");
        assert_eq!(size_text(3000, 2000), "3000 \u{d7} 2000 \u{b7} 6.0 MP");
        assert_eq!(size_text(1, 1), "1 \u{d7} 1 \u{b7} 0.0 MP");
    }

    /// `--preset` leaves a sidecar carrying its named step, where the
    /// setting puts it, and none when the run writes no sidecars; a
    /// preset that changes nothing writes nothing.
    #[test]
    fn a_preset_at_start_is_written_with_its_name() {
        let dir =
            std::env::temp_dir().join(format!("greycard-preset-start-{}", std::process::id()));
        crate::testing::remove_dir_retry(&dir);
        std::fs::create_dir_all(&dir).expect("a temp dir");
        let file = dir.join("IMG_0001.CR3");
        let mut edit = Edit::default();
        edit.light.exposure = 0.5;
        let preset = Preset::from_edit("Faded film", &edit, &[greycard_edit::Section::Light]);

        let mut sidecar = Sidecar::default();
        preset_at_start(&mut sidecar, None, &file, &preset, None);
        assert_eq!(sidecar.current().light.exposure, 0.5);
        assert!(Sidecar::find(&file).is_none(), "no sidecars: none written");

        let mut sidecar = Sidecar::default();
        let placement = Some(greycard_edit::Placement::Folder);
        preset_at_start(&mut sidecar, None, &file, &preset, placement);
        let back = Sidecar::load_as_file(&file)
            .unwrap()
            .expect("the step was written");
        assert_eq!(
            Sidecar::find(&file),
            Some(Sidecar::path_in(&file, greycard_edit::Placement::Folder))
        );
        assert_eq!(back.current().light.exposure, 0.5);
        assert_eq!(back.current_label(), Some("Preset: Faded film"));
        assert_eq!(back.describe(1).as_deref(), Some("Preset: Faded film"));

        // Again: on already, so no step and no write.
        let saved = back.saved;
        let mut again = back;
        preset_at_start(&mut again, None, &file, &preset, placement);
        assert_eq!(again.history.len(), 1);
        assert_eq!(Sidecar::load_as_file(&file).unwrap().unwrap().saved, saved);

        // A file that will not say its ISO keeps waiting for its
        // blend rather than being given one made up.
        let mut fresh = Sidecar::default();
        preset_at_start(&mut fresh, None, &dir.join("IMG_0002.CR3"), &preset, None);
        assert_eq!(
            fresh.current().noise.learned_strength,
            Edit::default().noise.learned_strength
        );
        // On a version: its line takes the step, the file's own stays.
        let mut with = Sidecar::default();
        let id = with.new_version(None, Some("Warm")).unwrap();
        assert!(!preset_at_start(
            &mut with,
            Some("none"),
            &file,
            &preset,
            None
        ));
        preset_at_start(&mut with, Some(&id), &file, &preset, None);
        assert_eq!(with.current().light.exposure, 0.0);
        assert_eq!(with.line(Some(&id)).unwrap().current().light.exposure, 0.5);
        assert_eq!(
            with.line(Some(&id)).unwrap().current_label(),
            Some("Preset: Faded film")
        );
        crate::testing::remove_dir_retry(&dir);
    }

    /// A start folder with no frames of its own, a root or under one,
    /// opens as its row in the folder tree does, the switch as it was
    /// left; under no root, the last folder opens; with frames, those.
    #[test]
    fn a_bare_start_folder_under_a_root_opens_its_view_in_the_library() {
        use crate::roots::View;
        let dir = crate::testing::scratch_dir("start-view");
        let root = dir.join("photos");
        let year = root.join("2026");
        let day = year.join("10-30");
        let loose = dir.join("loose");
        let last = dir.join("last");
        for d in [&day, &loose.join("shoot"), &last] {
            std::fs::create_dir_all(d).unwrap();
        }
        // Frames in the day and the last folder only.
        let list = |d: &Path| -> Option<Vec<PathBuf>> {
            Some(if d.ends_with("10-30") || d.ends_with("last") {
                vec![d.join("a.CR3")]
            } else {
                Vec::new()
            })
        };
        let roots = greycard_library::Roots::from_list(vec![root.clone()]);
        let text = |p: &Path| p.to_string_lossy().into_owned();
        let open = |chosen: &str, subfolders: bool| {
            start_open(&roots, chosen, subfolders, Some(&last), list)
        };
        // A folder under the root, the switch off, then on.
        assert_eq!(
            open(&text(&year), false),
            (
                Vec::new(),
                Some(View::Branch {
                    root: root.clone(),
                    folder: year.clone(),
                    deep: false,
                })
            )
        );
        assert_eq!(
            open(&text(&year), true),
            (
                Vec::new(),
                Some(View::Branch {
                    root: root.clone(),
                    folder: year.clone(),
                    deep: true,
                })
            )
        );
        // The root itself, written with a separator at its end.
        let written = format!("{}{}", text(&root), std::path::MAIN_SEPARATOR);
        assert_eq!(
            open(&written, false),
            (
                Vec::new(),
                Some(View::Branch {
                    root: root.clone(),
                    folder: root.clone(),
                    deep: false,
                })
            )
        );
        assert_eq!(
            open(&written, true),
            (Vec::new(), Some(View::Roots(Some(root.clone()))))
        );
        // Under no root: the last folder, or nothing without one.
        let in_last = vec![last.join("a.CR3")];
        assert_eq!(open(&text(&loose), false), (in_last.clone(), None));
        assert_eq!(
            start_open(&roots, &text(&loose), false, None, list),
            (Vec::new(), None)
        );
        // With frames of its own: listed from the disk, root or not.
        assert_eq!(open(&text(&day), true), (vec![day.join("a.CR3")], None));
        // Gone: the last folder.
        assert_eq!(open(&text(&dir.join("gone")), true), (in_last, None));
        crate::testing::remove_dir_retry(&dir);
    }

    /// A last file on a share that does not answer (issue 641): we list
    /// nothing there and restore no file; a start folder that does not
    /// answer gives way to the last folder; a last folder that answers
    /// opens as before.
    #[test]
    fn a_launch_takes_a_silent_last_folder_for_gone() {
        use crate::roots::tests::NOT_ANSWERING;
        use std::cell::RefCell;
        let dir = crate::testing::scratch_dir("start-silent");
        let share = dir.join("share");
        let local = dir.join("local");
        for d in [&share, &local] {
            std::fs::create_dir_all(d).unwrap();
            std::fs::write(d.join("a.CR3"), b"").unwrap();
        }
        let listed: RefCell<Vec<PathBuf>> = RefCell::new(Vec::new());
        let list = |d: &Path| -> Option<Vec<PathBuf>> {
            listed.borrow_mut().push(d.to_path_buf());
            Some(vec![d.join("a.CR3")])
        };
        let roots = greycard_library::Roots::default();
        let text = |p: &Path| p.to_string_lossy().into_owned();
        let on_share = text(&share.join("a.CR3"));

        NOT_ANSWERING.with(|n| n.borrow_mut().push(share.clone()));
        let silent = start_decision(&roots, "", false, None, &on_share, list);
        assert_eq!(silent, (None, Vec::new(), None));
        assert!(listed.borrow().is_empty(), "listed {:?}", listed.borrow());
        // The start folder silent, the last folder local: the last.
        let on_local = local.join("a.CR3");
        assert_eq!(
            start_decision(&roots, &text(&share), false, None, &text(&on_local), list),
            (Some(on_local.clone()), vec![on_local.clone()], None)
        );
        assert_eq!(*listed.borrow(), std::slice::from_ref(&local));
        NOT_ANSWERING.with(|n| n.borrow_mut().clear());

        // The share back: it opens as before.
        listed.borrow_mut().clear();
        let back = share.join("a.CR3");
        assert_eq!(
            start_decision(&roots, "", false, None, &on_share, list),
            (Some(back.clone()), vec![back], None)
        );
        // A last file gone since: none, and nothing listed.
        listed.borrow_mut().clear();
        assert_eq!(
            start_decision(&roots, "", false, None, &text(&local.join("b.CR3")), list),
            (None, Vec::new(), None)
        );
        assert!(listed.borrow().is_empty());
        crate::testing::remove_dir_retry(&dir);
    }

    /// With subfolders left on: the folder that was open comes back with
    /// those under it, a root as its own view, though the last file is
    /// in a folder below. One gone, silent, or under no root is the last
    /// file's folder from the disk, and so is every launch with the
    /// switch off or run by a script; a file that names no folder opened
    /// restores the last file's. The start folder still comes first.
    #[test]
    fn a_launch_with_subfolders_on_restores_the_folder_that_was_open() {
        use super::StartView;
        use crate::roots::View;
        use crate::roots::tests::NOT_ANSWERING;
        use std::cell::Cell;
        let dir = crate::testing::scratch_dir("start-deep");
        let root = dir.join("photos");
        let year = root.join("2026");
        let day = year.join("10-30");
        let loose = dir.join("loose");
        for d in [&day, &loose] {
            std::fs::create_dir_all(d).unwrap();
        }
        let photo = day.join("a.CR3");
        std::fs::write(&photo, b"").unwrap();
        let roots = greycard_library::Roots::from_list(vec![root.clone()]);
        let text = |p: &Path| p.to_string_lossy().into_owned();
        let listed = Cell::new(0);
        let start = |chosen: &str, subfolders: bool, open: Option<&str>| {
            listed.set(0);
            start_decision(&roots, chosen, subfolders, open, &text(&photo), |d| {
                listed.set(listed.get() + 1);
                Some(if d.ends_with("10-30") || d.ends_with("loose") {
                    vec![d.join("a.CR3")]
                } else {
                    Vec::new()
                })
            })
        };
        let deep = |folder: &Path| {
            let view = View::Branch {
                root: root.clone(),
                folder: folder.to_path_buf(),
                deep: true,
            };
            (
                Some(photo.clone()),
                Vec::new(),
                Some(StartView::Restored(view)),
            )
        };
        let from_disk = (Some(photo.clone()), vec![photo.clone()], None);

        assert_eq!(start("", true, Some(&text(&year))), deep(&year));
        assert_eq!(listed.get(), 0, "no folder listed for a view");
        let whole = StartView::Restored(View::Roots(Some(root.clone())));
        assert_eq!(
            start("", true, Some(&text(&root))),
            (Some(photo.clone()), Vec::new(), Some(whole))
        );
        assert_eq!(start("", true, Some("")), deep(&day));

        assert_eq!(start("", false, Some(&text(&year))), from_disk);
        assert_eq!(start("", true, None), from_disk);
        assert_eq!(start("", true, Some(&text(&loose))), from_disk);
        assert_eq!(start("", true, Some(&text(&root.join("gone")))), from_disk);
        NOT_ANSWERING.with(|n| n.borrow_mut().push(root.clone()));
        assert_eq!(
            start("", true, Some(&text(&year))),
            (None, Vec::new(), None)
        );
        NOT_ANSWERING.with(|n| n.borrow_mut().clear());

        // The start folder: its own frames, or its view.
        let (_, files, view) = start(&text(&loose), true, Some(&text(&year)));
        assert_eq!((files, view), (vec![loose.join("a.CR3")], None));
        let (_, files, view) = start(&text(&year), true, Some(&text(&root)));
        assert!(files.is_empty());
        assert!(matches!(view, Some(StartView::Chosen(_))), "{view:?}");
        crate::testing::remove_dir_retry(&dir);
    }

    /// A flag that acts on the list or its first frame keeps the start
    /// on the last folder from the disk.
    #[test]
    fn a_run_with_flags_for_its_list_restores_no_folder() {
        use clap::Parser;
        let restores = |args: &[&str]| {
            let all = std::iter::once("greycard").chain(args.iter().copied());
            super::restores_folder(&crate::Cli::try_parse_from(all).unwrap())
        };
        assert!(restores(&[]));
        assert!(restores(&["--grid"]));
        for args in [
            ["--preset", "Film"].as_slice(),
            &["--also", "1"],
            &["--filter", "camera:R5"],
            &["--keys", "g"],
            &["--cull"],
            &["--move-rejects"],
        ] {
            assert!(!restores(args), "{args:?}");
        }
    }

    /// What a start finds of the index.
    #[derive(Debug, Clone, Copy, PartialEq)]
    enum Index {
        /// Opened, with the frames in it.
        Full,
        /// Opened, with nothing in it.
        Empty,
        /// Opened by the indexer, and not by the window's reader.
        Unread,
        /// Failed to open.
        Failed,
        /// None: no data folder, or no thread to index on.
        None,
    }

    /// Starts one after another over the same settings: a year of two
    /// days under a root, and its index.
    struct Starts {
        dir: crate::testing::Scratch,
        year: PathBuf,
        frames: [PathBuf; 3],
        roots: greycard_library::Roots,
        settings: PathBuf,
    }

    type Session = (crate::App, Rc<crate::Shared>, Rc<Worker>);

    impl Starts {
        fn new(name: &str) -> Starts {
            use greycard_library::fixture::{R5, write_frame};
            let dir = crate::testing::scratch_dir(name);
            let root = dir.join("photos");
            let year = root.join("2026");
            let (one, two) = (year.join("a-day"), year.join("b-day"));
            for d in [&one, &two] {
                std::fs::create_dir_all(d).unwrap();
            }
            let frames = [one.join("1.tif"), two.join("2.tif"), two.join("3.tif")];
            for (i, f) in frames.iter().enumerate() {
                write_frame(f, &R5, i as u16);
            }
            greycard_library::Library::open(&dir.join("full").join("library.sqlite"))
                .unwrap()
                .index_tree(&root, &mut |_| {})
                .unwrap();
            let empty = dir.join("empty").join("library.sqlite");
            drop(greycard_library::Library::open(&empty).unwrap());
            let settings = dir.join("settings.json");
            settings::use_file(Some(settings.clone()));
            let roots = greycard_library::Roots::from_list(vec![root]);
            Starts {
                dir,
                year,
                frames,
                roots,
                settings,
            }
        }

        fn root(&self) -> &Path {
            &self.roots.list()[0]
        }

        /// The settings of a run that left the year open with those
        /// under it, on the last frame.
        fn leave_the_year_open(&self) {
            let text = |p: &Path| p.to_string_lossy().into_owned();
            // As 0.15 wrote it: on Windows, with the `\\?\` prefix.
            let last = std::fs::canonicalize(&self.frames[2]).unwrap();
            settings::Settings::change(|s| {
                s.folder_tree_subfolders = true;
                s.open_folder = text(&self.year);
                s.shared.last_file = text(&last);
            });
        }

        /// A session as `run` starts it, its list landed.
        fn run(&self, index: Index) -> Session {
            use crate::library::Told;
            let kept = settings::Settings::load();
            let (last, files, view) = start_decision(
                &self.roots,
                "",
                kept.folder_tree_subfolders,
                Some(&kept.open_folder),
                &kept.shared.last_file,
                |d| crate::files::list_files(d, false).ok(),
            );
            let select = super::start_select(!files.is_empty(), view.as_ref(), last.as_deref());
            let skip =
                crate::open_note::start_in(&self.dir.join("notes"), super::restoring(&select));
            let app = crate::testing::window(0);
            let (state, worker) = crate::testing::state_for(&app, Vec::new());
            let db = match index {
                Index::Full => Some("full"),
                Index::Empty => Some("empty"),
                Index::Unread => Some("not-there"),
                Index::Failed | Index::None => None,
            }
            .map(|d| self.dir.join(d).join("library.sqlite"));
            let instead = {
                let mut st = state.borrow_mut();
                st.window.settings_file = Some(self.settings.clone());
                st.views.library.roots = self.roots.clone();
                st.views.sort = crate::sort::Kept::by_name();
                st.views.tree = crate::tree::Tree::with_subfolders(kept.folder_tree_subfolders);
                st.launch.setup_ran = true;
                st.launch.not_reopened = skip;
                st.views.index_path = db.clone();
                if let Some(view) = view {
                    super::await_view(&mut st, view, last.as_deref());
                }
                if index == Index::None {
                    st.views.library.wanted = None;
                }
                super::folder_instead(&mut st, !files.is_empty())
            };
            if !files.is_empty() {
                let files = crate::roots::Listing::Files(files);
                crate::roots::open_listing(&state, &app, &worker, files, select);
            } else if let Some(dir) = instead {
                crate::panel::browser::open_folder(&state, &app, &worker, &dir);
            }
            match (index, db) {
                (Index::None, _) => {}
                (_, Some(db)) => crate::library::told(&app, Told::Opened(db)),
                (_, None) => crate::library::told(&app, Told::failed("no index".into())),
            }
            while crate::roots::land_sent(&state, &app, &worker) > 0 {}
            (app, state, worker)
        }

        /// The session gone as a death leaves it, its open note where it
        /// is. Its index closed with it, or the folder could not be
        /// removed.
        fn die(&self, (app, state, worker): Session) {
            crate::open_note::forget();
            state.borrow_mut().views.index_reader = None;
            crate::STATE.with(|s| *s.borrow_mut() = None);
            crate::WORKER.with(|w| *w.borrow_mut() = None);
            drop((app, state, worker));
        }

        /// The session closed.
        fn end(&self, session: Session) {
            crate::open_note::quit();
            self.die(session);
        }
    }

    impl Drop for Starts {
        fn drop(&mut self) {
            crate::open_note::forget();
            settings::use_file(None);
            crate::testing::remove_dir_retry(&self.dir);
        }
    }

    fn current(state: &Rc<crate::Shared>) -> Option<PathBuf> {
        let st = state.borrow();
        st.current.and_then(|i| st.path_at(i)).cloned()
    }

    /// A last file kept with Windows' `\\?\` prefix, as 0.15 wrote it,
    /// is read without it, so the folder listed from it is plain too.
    #[test]
    fn a_last_file_kept_verbatim_is_read_plain() {
        let dir = crate::testing::scratch_dir("start-verbatim");
        let photo = dir.join("a.CR3");
        std::fs::write(&photo, b"").unwrap();
        let kept = std::fs::canonicalize(&photo).unwrap();
        #[cfg(windows)]
        assert!(kept.to_string_lossy().starts_with(r"\\?\"), "{kept:?}");
        let last = super::launch_paths("", &kept.to_string_lossy(), "").1;
        assert_eq!(last, Some(photo));
        crate::testing::remove_dir_retry(&dir);
    }

    /// The window over a start: the last run left a folder open with
    /// those under it, on a photo in one of them, and the next opens the
    /// same list on the same photo with the switch on. An index with
    /// nothing under the folder, one the window cannot read, one that
    /// fails, and none at all give way to the photo's own folder from
    /// the disk.
    #[test]
    fn a_start_opens_the_folder_and_photo_left_with_subfolders_on() {
        use crate::roots::View;
        use crate::settings::Settings;
        let starts = Starts::new("start-window");
        let frames = &starts.frames;
        let year_deep = crate::tree::view_for(starts.root(), &starts.year, true);

        // The run before: the year opened with those under it.
        Settings::change(|s| s.folder_tree_subfolders = true);
        let (app, state, worker) = starts.run(Index::Full);
        let open = |view: View| {
            crate::roots::open_view(&state, &app, &worker, view);
            crate::roots::land_sent(&state, &app, &worker);
            PathBuf::from(Settings::load().open_folder)
        };
        assert_eq!(open(year_deep.clone()), starts.year);
        assert_eq!(state.borrow().files, *frames);
        // The whole root is no folder of Recently opened's, and is kept;
        // every root is no one folder.
        let root = starts.root().to_path_buf();
        assert_eq!(open(View::Roots(Some(root.clone()))), root);
        assert_eq!(open(View::Roots(None)), Path::new(""));
        assert_eq!(open(year_deep.clone()), starts.year);
        starts.end((app, state, worker));
        starts.leave_the_year_open();

        // The next.
        let (app, state, worker) = starts.run(Index::Full);
        assert_eq!(state.borrow().views.view, year_deep);
        assert_eq!(state.borrow().files, *frames);
        assert_eq!(current(&state).as_ref(), Some(&frames[2]));
        assert!(app.get_folder_tree_subfolders(), "the switch shows on");
        assert_eq!(state.borrow().launch.restored, None);
        assert_eq!(state.borrow().launch.last_folder, None);
        starts.end((app, state, worker));

        // The switch off: the photo's own folder, from the disk.
        Settings::change(|s| s.folder_tree_subfolders = false);
        let (app, state, worker) = starts.run(Index::Full);
        assert_eq!(state.borrow().views.view, View::Folder);
        assert_eq!(state.borrow().files, frames[1..]);
        assert_eq!(current(&state).as_ref(), Some(&frames[2]));
        assert!(!app.get_folder_tree_subfolders());
        starts.end((app, state, worker));

        // On, with no index to open the folder from.
        for index in [Index::Empty, Index::Unread, Index::Failed, Index::None] {
            starts.leave_the_year_open();
            let (app, state, worker) = starts.run(index);
            assert_eq!(state.borrow().views.view, View::Folder, "{index:?}");
            assert_eq!(state.borrow().files, frames[1..], "{index:?}");
            assert_eq!(current(&state).as_ref(), Some(&frames[2]), "{index:?}");
            assert_eq!(state.borrow().launch.restored, None, "{index:?}");
            assert_eq!(app.get_open_folder_name(), "b-day", "{index:?}");
            starts.end((app, state, worker));
        }
    }

    /// The photo the last launch died opening is not opened again when
    /// its folder comes back with those under it, nor when the last
    /// folder opens in its place: the list shows in the grid with no
    /// photo open, once.
    #[test]
    fn a_folder_restored_goes_round_the_photo_the_last_launch_died_opening() {
        let starts = Starts::new("start-died");
        let year_deep = crate::tree::view_for(starts.root(), &starts.year, true);
        for index in [Index::Full, Index::Empty, Index::Failed, Index::None] {
            starts.leave_the_year_open();
            let session = starts.run(index);
            assert_eq!(current(&session.1).as_ref(), Some(&starts.frames[2]));
            starts.die(session);

            starts.leave_the_year_open();
            let (app, state, worker) = starts.run(index);
            assert_eq!(current(&state), None, "{index:?}");
            assert!(app.get_grid_open(), "{index:?}");
            let restored = state.borrow().views.view == year_deep;
            assert_eq!(restored, index == Index::Full, "{index:?}");
            let count = if restored { 3 } else { 2 };
            assert_eq!(state.borrow().files.len(), count, "{index:?}");
            starts.end((app, state, worker));

            starts.leave_the_year_open();
            let session = starts.run(index);
            assert_eq!(current(&session.1).as_ref(), Some(&starts.frames[2]));
            starts.end(session);
        }
    }

    /// The window holds no words of its own for the adjustments' list
    /// or the lens picker; the start puts them there, through `tr!`,
    /// before any frame is open.
    #[test]
    fn the_start_shows_the_lists_words_before_a_frame_is_open() {
        use super::show_unopened;
        use crate::App;
        use slint::{Model, ModelRc};
        crate::testing::backend();
        let app = App::new().expect("the window builds");
        let words = |m: ModelRc<slint::SharedString>| -> Vec<String> {
            m.iter().map(|s| s.to_string()).collect()
        };
        assert!(words(app.get_adjustment_names()).is_empty());
        assert!(words(app.get_lens_choice_labels()).is_empty());
        show_unopened(&app);
        assert_eq!(words(app.get_adjustment_names()), ["Global"]);
        assert_eq!(
            words(app.get_lens_choice_labels()),
            [crate::panel::assets::FROM_THE_FILE]
        );
        assert_eq!(words(app.get_lens_choice_keys()), [""]);
        assert_eq!(app.get_lens_choice_index(), 0);
    }
}
