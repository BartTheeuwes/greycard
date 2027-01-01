//! The editor: Slint for the panels, wgpu for the viewport, the
//! engine on a worker thread, the edit as `greycard-edit` defines it,
//! kept in a sidecar beside each file.

// No console window behind the editor. Windows gives every
// console-subsystem binary one whether or not it wants it, so the
// Start menu would open a black box beside the window; the GUI
// subsystem is what a windowed application asks for. The log is
// unaffected, since it is a file sink and not the terminal, and
// greycard, the command line, stays a console binary. A terminal
// that launches this still receives what it prints, on the handles
// it passes down, but does not wait for it.
//
// Not the tests' binary: the test harness prints to a console, and
// under the GUI subsystem a failing test said nothing in a terminal
// (rust-lang/rust#67159; issue 140). CI pipes the output, so it never
// showed there.
#![cfg_attr(all(windows, not(test)), windows_subsystem = "windows")]

mod adapter;
mod backend_env;
mod capture;
mod carry;
mod cells;
mod chooser;
mod clipboard;
#[cfg(test)]
mod data_for_tests;
mod edited;
mod entry;
mod finder;
mod gpu_errors;
mod gpu_lost;
mod headless;
mod jobs;
mod keys;
#[cfg(target_os = "macos")]
mod layer_space;
mod library;
mod lightbox;
#[cfg(test)]
mod name_tips;
#[cfg(test)]
mod newer_tests;
mod open_note;
mod owners;
mod panel;
mod panes;
mod picture_tip;
mod preparing;
mod report;
mod roots;
mod rows;
mod runners;
mod scope;
mod settings;
mod shared;
mod sidebars;
mod sidecar_list;
mod sidecars;
mod software_start;
#[cfg(test)]
mod spoken_names;
mod stacks;
mod sync;
#[cfg(test)]
pub(crate) mod testing;
mod toast;
#[cfg(test)]
mod toggles;
mod tree;
mod update;
mod versions;
mod web;
mod window_fit;

// The modules with no window in them, in the library beside this
// binary; named here as they were when they were the binary's own.
pub(crate) use greycard_ui::{
    archive, carried, collections, cull, delete, display, edit_in, export_menu, export_name,
    export_queue, files, filter, focus_points, gpu_marker, grid, i18n, import, instance, log, look,
    move_frames, naming, outline, placeholder, preset_fit, regroup, scrolling, selection, sort,
    strip, tags, tool_results, wheel, zoom,
};

// The window's words: `crate::tr!` here as in the library, and the
// marker for a shown table's strings.
pub(crate) use greycard_ui::{marked, tr};

// What renders a developed frame into a picture or a file, in a crate
// of its own below the window; named here as the modules were.
pub(crate) use greycard_render::{detail, export, finish, watermark};

// The viewport's renderer, in a crate of its own below the window;
// named here as the module was.
pub(crate) use greycard_viewport::render;

// The develop below the window, the worker and what it holds, in the
// engine's crate; named here as the modules were.
pub(crate) use greycard_engine::{
    ai, edited_pictures, previews, queue, sheet, thumbpool, version_key, worker,
};

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;

use anyhow::Result;
use clap::Parser;
use slint::wgpu_30::wgpu;
use slint::{ComponentHandle, VecModel};

use greycard_edit::geometry::Guiding;
use greycard_edit::{Edit, Sidecar};

// Named by these paths in the crop tests.
#[cfg(test)]
pub(crate) use greycard_edit::geometry::{Aspect, Crop, Geometry};

use crate::panel::cull::deliver_preview;
use panel::startup::main;
pub(crate) use shared::Shared;
use worker::{LensReport, Worker};
// The window and its panels, compiled from `.slint` in greycard-slint.
pub(crate) use greycard_slint::*;

#[derive(Parser)]
#[command(
    name = "greycard-ui",
    version = greycard_version::LABEL,
    about = "RAW editor: open a file or a folder, develop it, export it"
)]
struct Cli {
    /// A RAW, JPEG, PNG, TIFF, or JPEG XL file to open, or a directory of them.
    /// Without one: the last file's folder if the settings remember
    /// one that still exists, else the desktop's folder chooser.
    path: Option<PathBuf>,
    /// Write the viewport to this PNG once the first develop is on screen, then quit
    #[arg(long)]
    screenshot: Option<PathBuf>,
    /// Write the whole window, panel included, to this PNG once the
    /// first develop is on screen, then quit
    #[arg(long)]
    snapshot: Option<PathBuf>,
    /// Scroll the panel down this many logical pixels before a
    /// snapshot, so it can show a section below the fold
    #[arg(long, value_name = "PX")]
    panel_scroll: Option<f32>,
    /// Exposure to open with, in stops, over the edit's: 0 included,
    /// which resets it; without the flag, the edit's own
    #[arg(long, value_name = "EV", allow_negative_numbers = true)]
    exposure: Option<f32>,
    /// Open with AgX as the display curve, Blender's formation with
    /// its Punchy look, in place of the curve per channel: the LIGHT
    /// section's switch, for a comparison from the command line; on
    /// the frame opened only, as --exposure is (with --export --all,
    /// on every frame)
    #[arg(long)]
    agx: bool,
    /// Set the panel's temperature after opening, without a develop: the
    /// preview path alone (for checking it against --develop-temperature)
    #[arg(long)]
    preview_temperature: Option<f32>,
    /// Develop at this temperature from the start: the exact path
    #[arg(long)]
    develop_temperature: Option<f32>,
    /// Do not read or write sidecars
    #[arg(long)]
    no_sidecars: bool,
    /// Write the meta to an `.xmp` beside the frame as well, for
    /// Lightroom, Bridge and darktable, for this run; the Settings
    /// sheet's choice otherwise. An XMP that is there is read either way.
    #[arg(long)]
    xmp_sidecars: bool,
    /// Write sidecars under a hidden `.greycard` folder in the
    /// frame's folder rather than beside it, for this run; the
    /// Settings sheet's choice otherwise. A sidecar in either place is
    /// read either way.
    #[arg(long)]
    sidecar_folder: bool,
    /// The monitor's ICC profile to open with, over the panel's
    /// remembered choice (the system's profile for the primary display
    /// unless changed)
    #[arg(long)]
    display_profile: Option<PathBuf>,
    /// Open with plain sRGB output, no monitor profile
    #[arg(long)]
    no_display_profile: bool,
    /// Open at this zoom, display pixels per image pixel (0: fit)
    #[arg(long, default_value_t = 0.0)]
    zoom: f32,
    /// Open on the grid of the folder rather than on the picture
    #[arg(long)]
    grid: bool,
    /// Open with the panels, the strip and the status plate put away,
    /// as Tab does, for a snapshot of the picture alone; not kept for
    /// the next run
    #[arg(long)]
    hide_panels: bool,
    /// The grid's cell, logical pixels (96 to 512); without it,
    /// whichever size it was left at
    #[arg(long, value_name = "PX")]
    grid_cell: Option<f32>,
    /// Open the window at this size in logical pixels, WxH, for a
    /// capture; the screen's fit still applies
    #[arg(long, value_name = "WxH", value_parser = parse_window_size, hide = true)]
    window: Option<(f32, f32)>,
    /// Say more on the terminal: once, what the log file keeps;
    /// twice, debug lines from greycard's own crates in both.
    /// RUST_LOG, when set, decides instead
    #[arg(short, long, action = clap::ArgAction::Count)]
    verbose: u8,
    /// Export the first file under its edit to this path, with no
    /// window, then quit: `greycard export`, which this flag gives way
    /// to in a later release. A folder (one that is there, or a path
    /// ending in a separator) takes the set instead, the first file
    /// and the --also rows (or with --all, every frame), each frame
    /// under its own edit and its own name. Exits 0 when every frame
    /// was written as its edit asks (or left, as --on-exists skip
    /// asks); 2 when every frame was written
    /// but some without something the edit names that this machine
    /// has not got (a look, a learned model) or could not run, or
    /// --all --version-name left some of a folder's frames out, each
    /// named on stderr; 1, with the reason, when a frame was not
    /// written or the run could not begin
    #[arg(long)]
    export: Option<PathBuf>,
    /// With --export: export this version of each frame, by the name
    /// the user gave it, rather than the file's own edit; a name two
    /// versions share takes the first by position and says so. When
    /// a frame has no version of that name, the run stops before
    /// writing anything and exits 1 naming it; with --all, a frame a
    /// folder brought in is left out instead, and said, and the run
    /// stops only when none has it. (--version prints the
    /// build's version, so
    /// this flag is --version-name)
    #[arg(long, requires = "export")]
    version_name: Option<String>,
    /// Measure the camera match under each display curve on the same
    /// frames, with no window, and write a report (report.json and
    /// report.md) into this folder: the library's groups (--library,
    /// --roots), the sheet's sample of each, every frame developed once
    /// and finished under per channel and under AgX, each curve fitted
    /// and held out. Writes no look, no sidecar and nothing in the
    /// library; a frame's numbers are kept under the folder, so a second
    /// run redoes only the analysis
    #[arg(long, value_name = "DIR")]
    match_compare: Option<PathBuf>,
    /// With --match-compare, sample each group down to this many frames
    /// rather than the sheet's 40
    #[arg(long, value_name = "N", requires = "match_compare")]
    match_frames: Option<usize>,
    /// With --match-compare, only the groups whose look name contains
    /// this; repeatable
    #[arg(long, value_name = "TEXT", requires = "match_compare")]
    match_group: Vec<String>,
    /// With --match-compare, take the frames' numbers kept by this
    /// other build of the editor (as a report's "Build" line names it)
    /// rather than develop them again; repeatable, and the report lists
    /// the builds its records came from. Only for a change to the
    /// analysis: after a change to the develop, let them be made again
    #[arg(long, value_name = "BUILD", requires = "match_compare")]
    match_reuse_records: Vec<String>,
    /// Measure the default develop's brightness against the camera's
    /// own JPEG per body, with no window, and write a report
    /// (report.md, report.json, frames.jsonl) into this folder: per
    /// body a sample spread over ISO, folders and dates, from the
    /// library (--library, --roots) or from the folder given as the
    /// path, each frame laid under its camera's JPEG and matched in
    /// lightness as the camera match matches it, and under the body's
    /// fitted look where the store has one. Writes nothing else
    #[arg(long, value_name = "DIR")]
    measure_baseline: Option<PathBuf>,
    /// With --measure-baseline, sample each body down to this many
    /// frames rather than 32
    #[arg(long, value_name = "N", requires = "measure_baseline")]
    baseline_frames: Option<usize>,
    /// With --measure-baseline, only the bodies whose name contains
    /// this; repeatable
    #[arg(long, value_name = "TEXT", requires = "measure_baseline")]
    baseline_body: Vec<String>,
    /// With --measure-baseline, measure every body at the one baseline
    /// every body had before the table of bodies, as that build
    /// rendered them
    #[arg(long, requires = "measure_baseline")]
    baseline_before: bool,
    /// Measure how close the Lightroom import's mapping lands on
    /// Lightroom's own exports of this catalog, with no window, and
    /// print the report: each image paired with its export (by the
    /// export history's time, else by name), its raw developed under
    /// the catalog's settings as the import maps them, through the
    /// camera's fitted look where the profile is the camera's own, and
    /// compared block by block in Oklab. Writes nothing but --out
    #[arg(long, value_name = "CATALOG")]
    measure_lightroom: Option<PathBuf>,
    /// With --measure-lightroom, or --lightroom for its sheet: where a
    /// root folder of the catalog is now, as `library import-lightroom
    /// --root` takes it (on the sheet, as if chosen there)
    #[arg(long, value_name = "CATALOG=HERE", value_parser = root_mapping)]
    root: Vec<(String, PathBuf)>,
    /// With --measure-lightroom: another folder to look for exports
    /// in, beside the export folders found near the raws; repeatable
    #[arg(long, value_name = "DIR", requires = "measure_lightroom")]
    exports: Vec<PathBuf>,
    /// With --measure-lightroom: measure this many pairs, spread
    /// through the catalog, rather than all
    #[arg(long, value_name = "N", requires = "measure_lightroom")]
    limit: Option<usize>,
    /// With --measure-lightroom or --fit-lightroom: write the report as
    /// JSON here too
    #[arg(long, value_name = "FILE")]
    out: Option<PathBuf>,
    /// With --measure-lightroom: keep each measured frame's blocks (what
    /// the finish read over each kept block and what both sides came
    /// out as, no pixels) under this folder, for --fit-lightroom
    #[arg(long, value_name = "DIR", requires = "measure_lightroom")]
    blocks: Option<PathBuf>,
    /// With --measure-lightroom: leave the bodies' exposure offsets off,
    /// so the measurement reads where Lightroom sits against the
    /// engine's own default; the report says which offset was not
    /// applied
    #[arg(long, requires = "measure_lightroom")]
    no_body_offset: bool,
    /// With --measure-lightroom: map the settings with this scale at
    /// this value rather than the shipped one (NAME=VALUE, a name as
    /// --fit-lightroom's scale table prints it), to measure an earlier
    /// or a proposed mapper; the report says so. Repeatable
    #[arg(long, value_name = "NAME=VALUE", requires = "measure_lightroom")]
    scale: Vec<String>,
    /// Fit the Lightroom mapper's scales and its per-body exposure
    /// offsets to Lightroom's own exports, from the blocks
    /// --measure-lightroom --blocks kept under these folders (one a
    /// catalog; repeatable), with no window, and print the report:
    /// the error before and after by body and profile, held out by
    /// catalog, body and pasted edit, and each scale's profile.
    /// Writes nothing but --out
    #[arg(long, value_name = "DIR")]
    fit_lightroom: Vec<PathBuf>,
    /// With --fit-lightroom: rounds of the search over the parameters
    #[arg(
        long,
        value_name = "N",
        default_value_t = 4,
        requires = "fit_lightroom"
    )]
    fit_rounds: usize,
    /// With --fit-lightroom: fit the bodies' offsets alone, the scales
    /// left as shipped
    #[arg(long, requires = "fit_lightroom")]
    offsets_only: bool,
    /// With --fit-lightroom: skip the hold-outs (a fit each), for a
    /// quick look at the scales
    #[arg(long, requires = "fit_lightroom")]
    no_hold_out: bool,
    /// With --fit-lightroom: start from this scale at this value rather
    /// than the shipped one (NAME=VALUE, a name as the report's scale
    /// table prints it); the "before" numbers are then at it too.
    /// Repeatable
    #[arg(long, value_name = "NAME=VALUE", requires = "fit_lightroom")]
    fit_scale: Vec<String>,
    /// With --match-compare: write each fitted group's tables under
    /// this folder, as the sheet would write them into the look store
    /// (both curves), so a refit can run with no window and nothing
    /// in the store touched
    #[arg(long, value_name = "DIR", requires = "match_compare")]
    match_write: Option<PathBuf>,
    /// With --measure-lightroom: measure the import's crop rather than
    /// its color. Each cropped pair's raw is developed under the edit
    /// the import writes, its crop with it, finished at the export's
    /// long edge, and the export registered onto it: the sizes, the
    /// scale, the shift and the farthest corner in the export's pixels
    #[arg(long, requires = "measure_lightroom")]
    crops: bool,
    /// Fill the export sheet from this export preset, by name, for
    /// this run: its size, format, metadata and watermark. The format
    /// is still the --export path's extension when it names one, and
    /// --long-edge and --on-exists still win over it
    #[arg(long, value_name = "NAME")]
    export_preset: Option<String>,
    /// The export's long edge in pixels, over the sheet's remembered
    /// size; never enlarges
    #[arg(long)]
    long_edge: Option<u32>,
    /// What an export does when a file of that name is there already:
    /// increment, overwrite, overwrite-if-changed, or skip; without it,
    /// the sheet's choice
    #[arg(long, value_name = "WHAT", value_parser = on_exists_named)]
    on_exists: Option<export::OnExists>,
    /// Paint this adjustment's mask over the picture (its index, from
    /// one), for a screenshot
    #[arg(long)]
    show_mask: Option<usize>,
    /// Choose this repair patch on opening (its index, from one), for
    /// a screenshot of its shape on the Retouch tab
    #[arg(long)]
    patch: Option<usize>,
    /// Open this sheet once the picture is up, for a snapshot:
    /// export, preset, fetch (the model sheet, with sample text),
    /// lenses (the lens profiles' first-launch offer), settings, sync
    /// (over the frames selected), synced (the sync applied on its
    /// defaults at once, the sheet never drawn), preset-onto-set
    /// (the first stored preset clicked over the frames selected, no
    /// sheet involved), preset-remove (the first stored preset's bin
    /// clicked, its Remove waiting), preset-report (the preset
    /// import's report over sample presets; nothing imported), paste
    /// (the first frame's settings copied and the paste sheet opened
    /// over the frames selected), pasted (that
    /// paste applied at once, the sheet never drawn), import (the
    /// import sheet, its source --import's when given, else a card
    /// looked for), imported (the same, its import started once the
    /// source is read), match (the camera match's sheet, as the Look
    /// section's button opens it), matched (the same, its Fit
    /// pressed once the scope is read), refit (the same sheet as the
    /// Look section's refit opens it, over the chosen look's group),
    /// look-remove (the remove-a-look sheet over the chosen look, or
    /// the first in the directory; never answered), look-rename (the
    /// rename-a-look sheet the same way; a capture never renames),
    /// root-name (the library's
    /// first root's name, as its row's Rename... opens it), delete
    /// (the delete sheet over the selection; never answered), archive
    /// (the grid header's Back up or Bring back; never answered),
    /// archive-rejects (Remove rejects from the first archive, over the
    /// open folder's rejects folder; never answered), parts (the
    /// masks panel's People menu, over the mask --show-mask chooses),
    /// landscape (the masks panel's Landscape button pressed on the
    /// mask --show-mask chooses, its menu of what was found), lightroom
    /// (the Lightroom catalog import's sheet over --lightroom's
    /// catalog, at its roots), lightroom-report (the same at its dry
    /// run's report), lightroom-written (the same, written as its
    /// Write button writes it: point it at a scratch catalog),
    /// rawtherapee-offer (the offer of the RawTherapee profiles beside
    /// the open folder's frames, answered or not), rawtherapee (their
    /// import's sheet over the open folder, at its dry run's report),
    /// rawtherapee-written (the same, written as its Write button
    /// writes it: point it at a scratch folder), sort (the grid's
    /// Sort menu, open; with --grid), keys (the keys sheet, as ?
    /// opens it), help (the Help menu, open), jobs (the jobs list,
    /// open over a sample of jobs), export-menu (the top bar's
    /// Export menu, open), zoom (the Fit
    /// button's menu of zooms, open), wb-presets (the white
    /// balance's presets, open off Auto), strip-filter (the strip
    /// bar's filter popover, open), or strip-marks (the strip bar's
    /// marks of the selection, up as under the pointer)
    #[arg(long, value_name = "NAME", value_parser = capture::Shown::sheet, conflicts_with = "tool")]
    sheet: Option<capture::Shown>,
    /// Open the frame menu over this row of the strip (from 0), or of
    /// the grid with --grid, once the picture is up, for a snapshot
    #[arg(long, value_name = "ROW", conflicts_with_all = ["sheet", "tool"])]
    menu: Option<usize>,
    /// Press this meta key (0 to 9, p, x or u: a rating, a color label
    /// or a flag) over the selection once the picture is up, for a
    /// snapshot of what follows it
    #[arg(long, value_name = "KEY", conflicts_with_all = ["sheet", "tool", "menu"])]
    press: Option<char>,
    /// Keys sent to the window once what --sheet, --tool or --menu
    /// asked for is up, a fifth of a second apart, before the
    /// snapshot: names (down, up, left, right, home, end, enter, esc,
    /// tab) or single characters, separated by spaces
    #[arg(long, value_name = "KEYS")]
    keys: Option<String>,
    /// Put this Crop-tab tool in hand once the picture is up, for a
    /// snapshot: crop, level, or guide; or retouch or effects, that tab
    /// with no tool in hand
    #[arg(long, value_name = "NAME", value_parser = capture::Shown::tool)]
    tool: Option<capture::Shown>,
    /// Choose this part from the masks panel's People menu (its label,
    /// as Iris or Top) once the picture is up, into the mask
    /// --show-mask chooses on the Masks tab, for a snapshot of what
    /// follows it: the part made, or the people to pick among
    #[arg(long, value_name = "LABEL", value_parser = capture::Shown::part,
        conflicts_with_all = ["sheet", "tool", "menu"])]
    part: Option<capture::Shown>,
    /// Paint the capture sharpening's mask over the picture, for a
    /// screenshot
    #[arg(long)]
    sharpen_mask: bool,
    /// Paint where the output sharpen acts over the picture, for a
    /// screenshot
    #[arg(long)]
    output_sharpen_mask: bool,
    /// The scope the panel opens on: RGB, Wave, Parade or Vector.
    /// Without it, whichever was on last time
    #[arg(long)]
    scope: Option<String>,
    /// Weigh the scopes by the chosen adjustment's mask from the
    /// start (the panel's Mask toggle), for a screenshot with
    /// --show-mask
    #[arg(long)]
    scope_selection: bool,
    /// Paint the clipping warnings over the picture, the shadows and
    /// the highlights both, for a screenshot
    #[arg(long)]
    clipping: bool,
    /// Soft proof through this profile from the start: sRGB, Display
    /// P3, Rec.2020 or an ICC file's path
    #[arg(long)]
    proof: Option<String>,
    /// The proof's intent: Perceptual or Relative
    #[arg(long)]
    proof_intent: Option<String>,
    /// Mark what the proof's profile cannot hold
    #[arg(long)]
    gamut_warning: bool,
    /// The panel's tab to show: Develop, Crop, Masks or Retouch
    #[arg(long)]
    tab: Option<String>,
    /// Lay this preset (by name, or a preset file's path) over the
    /// edit of the frame opened (the file given, or in a folder the
    /// one last open there), as a step in its history; with --import,
    /// over every frame imported. Not with --export --all
    #[arg(long, value_name = "NAME")]
    preset: Option<String>,
    /// Run the engine's ops on the CPU even where the GPU could take
    /// them, for checking the one against the other
    #[arg(long)]
    cpu_ops: bool,
    /// Started again after a model lost the GPU: a loss in this run
    /// starts no other. Read from the arguments themselves by
    /// `gpu_lost::start_again`, which hands them on; here so the
    /// parser takes it.
    #[arg(long = "after-model-loss", hide = true)]
    _after_model_loss: bool,
    /// Started again on the CPU after the GPU was lost: the window
    /// offers the GPU again (`gpu_lost::offer_gpu_again`).
    #[arg(long = "after-device-loss", hide = true)]
    after_device_loss: bool,
    /// Started by Attempt to Re-Enable GPU, or again by a loss in such
    /// a run: the banner offers no other retry (`gpu_lost::GPU_RETRIED`).
    #[arg(long = "gpu-retried", hide = true)]
    gpu_retried: bool,
    /// Once the first develop is on screen, move the sharpen's radius
    /// this many times, logging the time from each move to its frame,
    /// then quit with the mean
    #[arg(long, value_name = "N", hide = true)]
    time_sharpen: Option<u32>,
    /// Once the first develop is on screen, move Clarity this many
    /// times, logging the time from each move to its frame, then quit
    /// with the mean
    #[arg(long, value_name = "N", hide = true)]
    time_clarity: Option<u32>,
    /// Once the first develop is on screen, move Dehaze this many
    /// times, logging the time from each move to its frame, then quit
    /// with the mean
    #[arg(long, value_name = "N", hide = true)]
    time_dehaze: Option<u32>,
    /// Once the first develop is on screen, move Texture this many
    /// times with Dehaze held at +50, logging the time from each move
    /// to its frame, then quit with the mean
    #[arg(long, value_name = "N", hide = true)]
    time_texture: Option<u32>,
    /// Once the first develop is at rest, drag each of these sliders as
    /// a hand does, logging the pictures the drag showed, the gap
    /// between its frames, and the time from its release to the picture
    /// at rest, then quit
    #[arg(long, value_name = "SLIDERS", value_delimiter = ',', hide = true)]
    time_drag: Vec<panel::time_drag::Slider>,
    /// Open with the before and after view on (Y), side by side, or
    /// split: for the timing runs, a slider timed with the view open
    /// against the same run without it
    #[arg(long, value_name = "LAYOUT", value_parser = ["side", "split"], hide = true)]
    before_after: Option<String>,
    /// Once the first develop is on screen, step to the next frame
    /// this many times, a tenth of a second apart, logging the time
    /// from each step to the frame that develops it, then quit with
    /// the mean
    #[arg(long, value_name = "N", hide = true)]
    time_select: Option<u32>,
    /// Once the rows on screen have their thumbnails, move the grid (with
    /// --grid) or the strip this many times by --time-scroll-by, one
    /// move a frame and back at either end, logging the time from
    /// each move to the end of the frame that draws it, then quit
    #[arg(long, value_name = "N", hide = true)]
    time_scroll: Option<u32>,
    /// How far each of --time-scroll's moves goes, logical pixels: a
    /// fling's 1,000, or a wheel's notch
    #[arg(long, value_name = "PX", default_value_t = 1000.0, hide = true)]
    time_scroll_by: f32,
    /// Step to the next frame once the first develop is on screen,
    /// and take the snapshot as soon as that frame's camera picture
    /// stands in for its develop, rather than waiting for the develop
    #[arg(long, hide = true)]
    snapshot_placeholder: bool,
    /// Open in culling mode: the camera's JPEG in the viewport, no
    /// develop until Enter
    #[arg(long)]
    cull: bool,
    /// Open the Loupe in Cull with its Developed switch on: each frame
    /// developed, beside VIEW and METADATA, with no edit panel
    #[arg(
        long,
        conflicts_with_all = [
            "cull",
            "cull_compare",
            "cull_key",
            "ask_rejects",
            "move_rejects",
            "cull_develop",
            "time_cull",
        ]
    )]
    cull_developed: bool,
    /// Open the culling mode's compare view with this many frames, 2
    /// or 4 (implies --cull)
    #[arg(long, value_name = "N")]
    cull_compare: Option<usize>,
    /// The browser's filter to open with: All, Picks, or "No rejects",
    /// or terms of the filter language, one argument, spaces
    /// between them (`'camera:R6 iso>=3200 rating>=3'`). A camera,
    /// lens, style, date, or keyword term with `:` or `=`
    /// turns on the chips it names once the folder is indexed, and a
    /// kind term (`kind:raw`) its chip at once; the rest go in the
    /// text field
    #[arg(long, value_name = "WHAT")]
    filter: Option<String>,
    /// Keep the library index in this database rather than the
    /// user's (greycard/library.sqlite under the data directory)
    #[arg(long, value_name = "PATH")]
    library: Option<PathBuf>,
    /// The library's roots for this run, in place of the ones kept in
    /// roots.json beside the library, which are left alone; opens on
    /// the all-roots view. Comma-separated
    #[arg(long, value_name = "DIR,DIR", value_delimiter = ',')]
    roots: Vec<PathBuf>,
    /// Open on the all-roots view: every file under the library's
    /// roots
    #[arg(long)]
    all_roots: bool,
    /// In culling mode, step to the next frame this many times, a
    /// tenth of a second apart, logging the time from each step to
    /// the frame that shows it, then quit with the mean (implies
    /// --cull)
    #[arg(long, value_name = "N", hide = true)]
    time_cull: Option<u32>,
    /// In culling mode, press Enter once the first picture shows, so
    /// a snapshot or a screenshot catches the develop the leaving
    /// asks for (implies --cull)
    #[arg(long, hide = true)]
    cull_develop: bool,
    /// Turn the selected frame this many quarter turns clockwise
    /// once its first picture shows — the culling preview with
    /// --cull, the develop otherwise — for a snapshot of it
    #[arg(long, value_name = "N", hide = true)]
    turn: Option<i32>,
    /// In culling mode, press this culling key (a star, P, X, U or a
    /// label key) once the first picture shows, for a snapshot of
    /// the frame's badge and the word for the key (implies --cull)
    #[arg(long, value_name = "KEY", hide = true)]
    cull_key: Option<String>,
    /// Put these browser rows (from 0, comma-separated) in the
    /// selection beside the frame opened, as Ctrl+clicks would, for
    /// a snapshot of a set, `--sheet sync`, or `--export DIR` over
    /// the set
    #[arg(long, value_name = "ROWS", value_delimiter = ',')]
    also: Vec<usize>,
    /// With --export into a folder: export every frame of the folder
    /// opened, in its order, rather than the first file and the --also
    /// rows; the frames are the ones --also could name. The path must
    /// name the folder, and --preset is refused with it
    #[arg(long, requires = "export", conflicts_with = "also")]
    all: bool,
    /// In culling mode, open the move-rejects sheet once the first
    /// picture shows, for a snapshot of it (implies --cull)
    #[arg(long, hide = true)]
    ask_rejects: bool,
    /// As --ask-rejects, and answer the sheet with yes: the rejects
    /// are moved, for a snapshot of the browser after it
    #[arg(long, hide = true)]
    move_rejects: bool,
    /// Import the frames under this folder (a card's DCIM, or any
    /// folder of them) into --to, verified, then quit, with no window.
    /// With --sheet import, the import sheet's source instead
    #[arg(long, value_name = "SRC")]
    import: Option<PathBuf>,
    /// The Lightroom catalog `--sheet lightroom` (and its -report and
    /// -written steps) opens the import's sheet on, as the pane's
    /// button would after the catalog is chosen
    #[arg(long, value_name = "CATALOG")]
    lightroom: Option<PathBuf>,
    /// Where --import copies the frames
    #[arg(long, value_name = "DEST")]
    to: Option<PathBuf>,
    /// A second copy of every file --import copies, verified the same
    /// way
    #[arg(long, value_name = "DIR")]
    backup: Option<PathBuf>,
    /// The names --import gives, a pattern of {date}, {yyyy}, {mm},
    /// {dd}, {hours}, {mins}, {secs}, {ms}, {name}, {num}, {camera},
    /// {seq}, {total}, {date-seq}, and {folder} with any text
    /// between; {name} without it
    #[arg(long, value_name = "PATTERN")]
    name: Option<String>,
    /// The folders under --to that --import makes, a pattern as --name
    /// takes, `/` between levels; {folder}, the frame's folder under
    /// --import, keeps the source's subfolders; none without it
    #[arg(long, value_name = "PATTERN")]
    subfolder: Option<String>,
    /// With --import, compare a frame already in the destination with
    /// the card byte for byte, rather than by its size and its first
    /// and last 64 KiB; reads the whole card again on a re-run
    #[arg(long)]
    verify: bool,
}

/// What the UI thread holds between events.
/// What the download sheet can offer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Fetch {
    Model(&'static greycard_ai::Model),
    /// A Subject model, offered for a Whole person's finer edge rather
    /// than for a Subject shape: declined, the edge offer is not made
    /// again this session, and a Subject shape is still offered its own.
    Edge(&'static greycard_ai::Model),
    /// The lens database.
    Lenses,
    /// Microsoft's CPU-only ONNX Runtime, where the processor cannot
    /// run greycard's own or greycard ships none for the platform: why
    /// the AI features are off (a fetchable
    /// [`greycard_ai::runtime::Unavailable`]), and what was asked for
    /// that it holds up.
    Runtime(
        &'static greycard_ai::runtime::Unavailable,
        panel::assets::AfterRuntime,
    ),
    /// Every model this machine runs, at once, asked once unprompted
    /// (`panel::models::offer_once`).
    Every,
    /// Intel's OpenVINO provider, for the learned denoiser on this
    /// machine's NPU, offered after a develop that ran the denoiser
    /// (`panel::assets::offer_npu_once`): declined, the denoiser stays
    /// where it ran, and it is not offered again this session.
    Npu(&'static greycard_ai::Runtime),
}

/// A change to one frame's sidecar, by its number in the list, made
/// once when the launch's list lands: see `Launch::tweak_at_start`.
pub(crate) type Tweak = Box<dyn FnOnce(&mut State, usize)>;

pub(crate) struct State {
    /// Every file listed, once each, in the list's order. What is a
    /// fact about a file (its sidecar, its row, its seed) is kept by
    /// this number; what the browser shows is a cell (`cells`).
    pub(crate) files: Vec<PathBuf>,
    /// The browser's list: a cell for each file's own frame and one
    /// for each version its sidecar keeps, in display order
    /// (`versions`). `current`, `picked`, `shown`, `menu_file` and the
    /// thumbnail vectors are by cell.
    pub(crate) cells: Vec<versions::Cell>,
    /// The cell on screen.
    pub(crate) current: Option<usize>,
    /// Every file's sidecar: its current edit and history. A frame the
    /// index listed holds a stand-in from its row until something needs
    /// the whole sidecar; see `rows`.
    pub(crate) sidecars: sidecar_list::Sidecars,
    /// Whether each file's sidecar was read from disk, and what its
    /// row stands in for while it was not (`rows::FromRow`).
    pub(crate) from_row: Vec<rows::FromRow>,
    /// The camera match's sheet: its scope, what the survey found and
    /// a run under way.
    pub(crate) camera_match: panel::camera_match::Sheet,
    /// The import sheet's folders and what the source holds, and the
    /// import running.
    pub(crate) import: panel::import::Sheet,
    /// The Lightroom catalog import's sheet.
    pub(crate) lightroom: panel::lightroom::Sheet,
    /// The RawTherapee profiles' offer and their import's sheet.
    pub(crate) rawtherapee: panel::rawtherapee::Sheet,
    /// The archive roots: the sheet's question, a copy under way, the
    /// header's count (`panel::archive`).
    pub(crate) archive: panel::archive::Archive,
    /// What the command line asked of this run: see [`owners::Launch`].
    pub(crate) launch: owners::Launch,
    /// The window and the session's policies: see [`owners::Window`].
    pub(crate) window: owners::Window,
    /// The sheets without a struct of their own: see [`owners::Sheets`].
    pub(crate) sheets: owners::Sheets,
    /// The exports and the archive copies' writes: see [`owners::Work`].
    pub(crate) work: owners::Work,
    /// Culling, the lightbox and the camera's pictures: see [`owners::Culling`].
    pub(crate) culling: owners::Culling,
    /// The library views: see [`owners::Views`].
    pub(crate) views: owners::Views,
    /// The open frame and its develop: see [`owners::Develop`].
    pub(crate) develop: owners::Develop,
}

impl State {
    /// What is known of the mosaic of the file the panel is for.
    pub(crate) fn open_mosaic(&self) -> crate::panel::browser::OpenMosaic {
        self.develop
            .panel_mosaic
            .as_ref()
            .map_or(crate::panel::browser::OpenMosaic::Unknown, |(_, m)| *m)
    }

    /// A blank state for `files`, on `app`'s window: no picture
    /// chosen, no sidecar read, nothing running or remembered. The
    /// one place every field is named. The launch builds from it and
    /// assigns what the command line and the settings choose, and a
    /// test builds from it and assigns only the handful a callback
    /// under test reads. Add a field once, here, and both stay whole.
    pub(crate) fn empty(files: Vec<PathBuf>, app: &App) -> Self {
        let count = files.len();
        Self {
            cells: (0..count)
                .map(|file| versions::Cell {
                    file,
                    version: None,
                })
                .collect(),
            files,
            current: None,
            sidecars: vec![Sidecar::default(); count].into(),
            from_row: vec![rows::FromRow::read(); count],
            camera_match: Default::default(),
            import: panel::import::Sheet::default(),
            lightroom: panel::lightroom::Sheet::default(),
            rawtherapee: panel::rawtherapee::Sheet::default(),
            archive: panel::archive::Archive::default(),
            launch: owners::Launch {
                tweak_at_start: None,
                time_sharpen: None,
                time_clarity: None,
                time_dehaze: None,
                time_texture: None,
                time_cull: None,
                time_select: None,
                time_scroll: None,
                cull_develop: false,
                snapshot_placeholder: false,
                turn_at_start: None,
                awaiting_turn: false,
                cull_key_at_start: None,
                ask_rejects: false,
                move_rejects: false,
                cull_at_start: None,
                developed_at_start: false,
                scripted: false,
                owned: false,
                facets_wanted: Vec::new(),
                awaiting_index: false,
                last_folder: None,
                restored: None,
                select_at_start: None,
                not_reopened: None,
                overrides_at_start: None,
                overridden: None,
                setup_ran: false,
                also_at_start: Vec::new(),
                preview_temperature: None,
                show_mask: None,
                show_patch: None,
                opened: false,
                zoom_stands: false,
                grid_wait_over: false,
                screenshot: None,
                snapshot: None,
                panel_scroll: None,
                snapshot_shown: None,
                failed: false,
            },
            window: owners::Window {
                write_sidecars: false,
                xmp_sidecars: false,
                placement: greycard_edit::Placement::Beside,
                lens_on_new: true,
                default_preset: String::new(),
                starts: Default::default(),
                author: String::new(),
                copyright: String::new(),
                deletes_allowed: false,
                settings_file: None,
                batch: false,
                app: app.as_weak(),
                toasts: Default::default(),
            },
            sheets: owners::Sheets {
                delete_asked: None,
                version_delete: None,
                trash_refused: std::collections::HashSet::new(),
                look_remove: None,
                look_remove_generation: 0,
                look_removing: false,
                look_rename: None,
                look_rename_generation: 0,
                look_renaming: None,
                time_shift: Default::default(),
                position: Default::default(),
                deleting: None,
                moving: None,
                move_confirm: None,
                fetch: None,
                fetching: false,
                runtime_next: None,
                declined: Vec::new(),
                remove_offered: false,
                edge_declined: false,
                edge_offer_due: false,
                edge_loaded: false,
                fetch_failed: Vec::new(),
                lenses_declined: false,
                lenses_asked: false,
                lenses_wanted: false,
                lenses_retry: slint::Timer::default(),
                models: Default::default(),
                film: Default::default(),
                local_previews: Default::default(),
                preset_checks: carry::Checks::new(Vec::new(), |_| false).for_presets(),
                preset_rows: carry::Shown::default(),
                sync_checks: carry::Checks::new(Vec::new(), |_| false),
                sync_rows: carry::Shown::default(),
                sync_asked: None,
                paste_asked: None,
                sync_last: None,
                frame_sync_waiting: Default::default(),
                sync_source: None,
                clipboard: None,
                mask_clipboard: None,
            },
            work: owners::Work {
                exporting: None,
                export_held: Vec::new(),
                export_gathered: Vec::new(),
                export_choosing: false,
                export_checks: 0,
                export_looking: None,
                export_one_line: None,
                export_reveal: Default::default(),
                export_said: None,
                export_pending: None,
                export_pending_policy: export::OnExists::Overwrite,
                export_pending_there: Vec::new(),
                export_queue: Vec::new(),
                export_queue_file: None,
                queue_run: None,
                queue_probes: 0,
                queue_busy: None,
                export_presets: Vec::new(),
                export_last_folder: None,
                export_profiles: Vec::new(),
                edit_in: Default::default(),
                merge_relist: false,
                merge_edits: HashMap::new(),
                brackets: Default::default(),
                sync: sync::Sync::default(),
                saves: Default::default(),
                unsaved: Default::default(),
                jobs: Default::default(),
            },
            culling: owners::Culling {
                cull: None,
                cull_move_on: false,
                rating_key_clears: false,
                loupe_cull: false,
                show_developed: false,
                developed: None,
                badge_timer: slint::Timer::default(),
                tags: tags::History::default(),
                hold: None,
                left: None,
                placeholder: None,
                // Previews come back to the UI thread as the worker's do.
                prefetch: {
                    let app_weak = app.as_weak();
                    cull::Prefetcher::new(move |loaded| {
                        let app_weak = app_weak.clone();
                        let _ = slint::invoke_from_event_loop(move || {
                            if let Some(app) = app_weak.upgrade() {
                                deliver_preview(&app, loaded);
                            }
                        });
                    })
                },
                lightbox: None,
                lightbox_fetch: None,
                compare_tiles: Rc::new(VecModel::default()),
                drawn: None,
                owed: None,
                landed: None,
                landed_kept: None,
                // A test's landings are kept at once; one asks for more.
                landed_every: if cfg!(test) {
                    std::time::Duration::ZERO
                } else {
                    panel::startup::CHOICES_EVERY
                },
                laid: None,
                // The scopes come back as the previews do.
                scope: {
                    let app_weak = app.as_weak();
                    cull::scope::Binner::new(move |key, bins, asked| {
                        let app_weak = app_weak.clone();
                        let _ = slint::invoke_from_event_loop(move || {
                            if let Some(app) = app_weak.upgrade() {
                                crate::panel::cull::scope_landed(&app, key, bins, asked);
                            }
                        });
                    })
                },
            },
            views: owners::Views {
                companions: HashMap::new(),
                jpegs_apart: false,
                collection_frames: None,
                queue_listed: None,
                grid_heads: Vec::new(),
                queued_open: None,
                queue_relist_due: false,
                before_queue: None,
                back_on_land: None,
                queue_cell_ids: Vec::new(),
                cells_by_file: None,
                stacks_listed: Vec::new(),
                stacks: stacks::Store::default(),
                picked: Vec::new(),
                shown: (0..count).collect(),
                pictured: [(0, 0); 2],
                filter: filter::Filter::default(),
                filter_columns: panel::filter_columns::FIRST.to_vec(),
                date_open: Default::default(),
                filter_saved: Default::default(),
                index: None,
                index_reader: None,
                index_ids: vec![None; count],
                titles: Vec::new(),
                index_passed: vec![true; count],
                index_generation: 0,
                index_of: String::new(),
                index_progress: None,
                index_path: None,
                index_error: None,
                index_failed: None,
                index_tries: 0,
                index_pass_ready: false,
                narrowed: RefCell::default(),
                library: roots::Library::default(),
                collections: collections::Store::default(),
                collections_held: Default::default(),
                recent: panel::recent::Recent::default(),
                visited: panel::visited::Visited::default(),
                tree: tree::Tree::default(),
                view: roots::View::Folder,
                sort: sort::Kept::default(),
                sort_reveal: false,
                view_generation: 0,
                loads: rows::Loads::default(),
                pick_pending: None,
                go_to: None,
                reading_line: None,
                panel_stand_in: None,
                thumb_base: vec![None; count],
                thumb_shown: vec![None; count],
                thumb_made: vec![0; count],
                thumb_failed: vec![false; count],
                pictures: Default::default(),
                saved_since: Default::default(),
                asked_again: Default::default(),
                answer_began: Default::default(),
                thumb_asked: vec![worker::THUMB_WIDTH; count],
                thumb_want: worker::THUMB_WIDTH,
                reframed: Default::default(),
                thumb_run: None,
                making_said: None,
                near_rows: None,
                fill_clock: None,
                fill_over: false,
                selected_at: None,
                grid_shown: None,
                strip_shown: None,
                menu_file: None,
                words: Default::default(),
            },
            develop: owners::Develop {
                edit: Edit::default(),
                pending: None,
                base_white: None,
                frame: None,
                panel_mosaic: None,
                mosaics: HashMap::new(),
                monochromes: Default::default(),
                drawn_kind: finish::Source::SCENE,
                drawn_guide: Arc::new(finish::Guide::NONE),
                drawn_generation: 0,
                drawn_planes: None,
                picture_asked: None,
                corners: Default::default(),
                as_shot_white: None,
                before_as_shot: None,
                white_cache: None,
                shown_white: None,
                debounce: slint::Timer::default(),
                held_pause: slint::Timer::default(),
                live: None,
                send_now: false,
                held_reduced: Default::default(),
                film_waits: Vec::new(),
                film_mask_landed: false,
                held_in_full: false,
                save_timer: slint::Timer::default(),
                moving: None,
                checked: Vec::new(),
                image_size: (1, 1),
                opened_sizes: Vec::new(),
                zoom: 0.0,
                fill: false,
                crop_mode: false,
                mat: false,
                center: (0.0, 0.0),
                seen_told: None,
                settle_for: None,
                laid: None,
                zoom_back: None,
                zoom_glide: None,
                stood_view: None,
                arriving: None,
                places: HashMap::new(),
                placed: None,
                centered_in: (0, 0),
                scrolled: None,
                carried_stand_in: None,
                zoom_free: false,
                renderer: None,
                gpu: None,
                start_note: None,
                bins: None,
                scope: scope::Scope::default(),
                curve_drag: None,
                para_drag: None,
                hover: None,
                hover_shown: None,
                readouts: Vec::new(),
                readouts_luma_only: false,
                // Nothing until a develop says so: a turn pressed
                // before one lands must not measure the frame by the
                // last frame's shape, or by a square.
                source_size: (0, 0),
                shown_size: (0, 0),
                shown_turn: None,
                drawn_camera: None,
                drawn_focus: None,
                focus_pending: None,
                turn_pressed: None,
                crop_drag: None,
                crop_draw: None,
                crop_turn: None,
                crop_start: Default::default(),
                crop_last: "Free".into(),
                crop_last_portrait: None,
                crop_start_due: false,
                crop_fit_due: None,
                fill_choice: None,
                target: None,
                fresh_mask: None,
                fresh_learned: None,
                object_fine: false,
                subject_fine: false,
                placing: None,
                brush_row_cuts: false,
                choosing: None,
                part_pending: None,
                landscape_pending: None,
                people_asked: false,
                landscape_asked: false,
                landscape_offer: None,
                part_asks: HashMap::new(),
                part_dismissed: Default::default(),
                people_all: Default::default(),
                picking: None,
                wheel_rest: None,
                curve_rest: RefCell::new(None),
                mask_drag: None,
                rasters: HashMap::new(),
                refined: HashMap::new(),
                retouching: None,
                patch_stroke: None,
                straight: None,
                painted: Default::default(),
                fill_resized: false,
                fill_engines: HashMap::new(),
                fills_missed: Default::default(),
                patch_drag: None,
                patch_handles: Rc::new(VecModel::default()),
                patch_shape: None,
                lit_shape: None,
                fills_pending: Vec::new(),
                highlight_pending: false,
                fill_takes: None,
                pending_shapes: HashMap::new(),
                guiding: Guiding::default(),
                guide_kept: Rc::new(VecModel::default()),
                stances: HashMap::new(),
                learned: HashMap::new(),
                so_far: HashMap::new(),
                depth: None,
                depth_in_store: false,
                lens_depth: None,
                lens_depth_pending: false,
                focus_shown: None,
                asked: HashMap::new(),
                sent_from: HashMap::new(),
                tried: HashMap::new(),
                masks_failed: HashMap::new(),
                mask_tries: HashMap::new(),
                retries: HashMap::new(),
                learned_of: None,
                learned_version: None,
                reasks: Default::default(),
                quiet: Default::default(),
                opened_shapes: HashMap::new(),
                preset_shapes: HashMap::new(),
                none_found: Vec::new(),
                sought: Default::default(),
                store: None,
                lens: LensReport::NoDatabase,
                lens_options: Vec::new(),
                lens_options_held: None,
                lens_frame: None,
                lens_search_maker: None,
                profiles: Vec::new(),
                profiles_kept: Default::default(),
                camera: (String::new(), String::new()),
                other_names: Vec::new(),
                looks: Vec::new(),
                looks_kept: Default::default(),
                by_name: Default::default(),
                look: None,
                look_for: None,
                profile_tone: None,
                profile_tone_for: None,
                look_groups_open: Default::default(),
                profile_groups_open: Default::default(),
                look_hover: Default::default(),
                white_profile: None,
                mask_handles: Rc::new(VecModel::default()),
                mask_line_angles: Rc::new(VecModel::default()),
                mask_line_curves: Rc::new(VecModel::default()),
                mask_boxes: Rc::new(VecModel::default()),
                mask_picks: Rc::new(VecModel::default()),
                person_boxes: Rc::new(VecModel::default()),
                monitors: Vec::new(),
                lut_for: None,
                encoded_lut_for: None,
                presets: Vec::new(),
                preset_store: None,
                preset_favorites: Vec::new(),
                preset_folds: Vec::new(),
                preset_group_asked: None,
                status_after_develop: None,
                plate: Default::default(),
                hint: None,
                peek: None,
                original: Default::default(),
                beside: Default::default(),
                held: None,
                held_masks: Default::default(),
                status_kept: None,
                view_kept: None,
                show_mask_kept: None,
                look_seen: RefCell::new(None),
                planes_wants: Default::default(),
                planes_asked: Default::default(),
                generation: 0,
                open_sent: None,
                moved_from: None,
                reopen_due: false,
                neighbors_sent: None,
                walk: Default::default(),
            },
        }
    }
}

/// A `--root` as typed: the catalog's side up to the first `=`, the
/// folder here after it. The `greycard` command parses its own the
/// same way; the two binaries share no crate for it.
fn root_mapping(text: &str) -> Result<(String, PathBuf), String> {
    match text.split_once('=') {
        Some((from, to)) if !from.trim().is_empty() && !to.trim().is_empty() => {
            Ok((from.trim().to_string(), PathBuf::from(to.trim())))
        }
        _ => Err(format!(
            "want <catalog path>=<folder here>, as A:/Photos=/photos, not {text}"
        )),
    }
}

/// A policy named on the command line.
fn on_exists_named(name: &str) -> Result<export::OnExists, String> {
    export::OnExists::from_name(name).ok_or_else(|| {
        format!("want increment, overwrite, overwrite-if-changed, or skip, not {name}")
    })
}

pub(crate) fn install_callbacks(app: &App, state: Rc<Shared>, worker: Rc<Worker>) {
    entry::install(app);
    keys::install(app);
    sidebars::show(app);
    keys::install_sheet(app, &state);
    window_fit::full_screen::install(app);
    window_fit::title_bar::install(app);
    window_fit::menu_bar::install(app, &state);
    window_fit::install_quit(app);
    panel::cull::install(app, &state, &worker);
    panel::filter_columns::install(app, &state);
    panel::filter_presets::install(app, &state);
    panel::delete::install(app, &state, &worker);
    panel::look_remove::install(app, &state);
    panel::look_rename::install(app, &state);
    panel::time_shift::install(app, &state, &worker);
    panel::position::install(app, &state, &worker);
    panel::geotag::install(app, &state, &worker);
    panel::look_preview::install(app, &state);
    panel::archive::install(app, &state, &worker);
    sync::install(app, &state);
    panel::mask::install(app, &state, &worker);
    panel::straight::install(app, &state);
    panel::parts::install(app, &state);
    panel::parts_all::install(app, &state, &worker);
    panel::landscape::install(app, &state);
    panel::browser::install(app, &state, &worker);
    panel::words::install(app, &state, &worker);
    panel::fields::install(app, &state, &worker);
    panel::color::install(app, &state, &worker);
    panel::viewport::install(app, &state, &worker);
    panel::deliver::install(app, &state, &worker);
    panel::export_profiles::install(app, &state);
    panel::export_menu::install(app, &state, &worker);
    panel::export_queue::install(app, &state, &worker);
    panel::export_reveal::install(app, &state);
    panel::queue_view::install(app, &state, &worker);
    panel::edit::install(app, &state, &worker);
    panel::order::install(app);
    panel::assets::install(app, &state, &worker);
    panel::preset_list::install(app, &state);
    panel::crop::install(app, &state, &worker);
    panel::curve::install(app, &state, &worker);
    panel::history::install(app, &state, &worker);
    panel::reset::install(app, &state, &worker);
    panel::section_reset::install(app, &state, &worker);
    panel::retouch::install(app, &state, &worker);
    panel::original::install(app, &state, &worker);
    panel::beside::install(app, &state);
    panel::prefs::install(app, &state, &worker);
    panel::sync::install(app, &state, &worker);
    panel::menu::install(app, &state, &worker);
    panel::strip_bar::install(app, &state, &worker);
    panel::strip_look::install(app, &state);
    panel::grid_look::install(app, &state);
    panel::pop_menu::install(app);
    picture_tip::install(app, &state);
    toast::install(app, &state.borrow().window.toasts);
    panel::edit_in::install(app, &state, &worker);
    panel::versions::install(app, &state, &worker);
    panel::import::install(app, &state, &worker);
    panel::lightroom::install(app, &state);
    panel::rawtherapee::install(app, &state);
    panel::recent::install(app, &state, &worker);
    panel::visited::install(app, &state, &worker);
    panel::camera_match::install(app, &state);
    roots::install(app, &state, &worker);
    panel::collections::install(app, &state, &worker);
    panel::choices::install(app);
    panel::stacks::install(app, &state, &worker);
    panel::sort::install(app, &state, &worker);
    lightbox::install(app, &state, &worker);
    app.on_tab_panes(panes::tab);
    tree::install(app, &state, &worker);
    panel::local_previews::install(app, &state, &worker);
    report::install(app, &state);
    update::install(app, &state);

    // A neighbor in a folder on a network mount or an automount not yet
    // mounted is not read ahead: the check handed over from the start,
    // so a folder opened outside the roots, or before the roots' look
    // lands, is asked of too.
    worker.set_remote_check(greycard_ui::mounts::not_to_peek);
    // Deliveries from the worker need the state and the worker too.
    STATE.with(|s| *s.borrow_mut() = Some(state));
    WORKER.with(|w| *w.borrow_mut() = Some(worker));
}

thread_local! {
    static STATE: RefCell<Option<Rc<Shared>>> = const { RefCell::new(None) };
    static WORKER: RefCell<Option<Rc<Worker>>> = const { RefCell::new(None) };
}

// The wgpu types by one short name.
pub(crate) use wgpu as gpu;

/// `WxH` in logical pixels, each 200 to 16384.
fn parse_window_size(s: &str) -> Result<(f32, f32), String> {
    let (w, h) = s
        .split_once(['x', 'X'])
        .ok_or_else(|| "expected WxH, such as 1500x950".to_string())?;
    let read = |p: &str| -> Result<f32, String> {
        let v: f32 = p
            .trim()
            .parse()
            .map_err(|_| format!("{p:?} is not a number"))?;
        if !(200.0..=16384.0).contains(&v) {
            return Err(format!("{v} is outside 200 to 16384"));
        }
        Ok(v)
    };
    Ok((read(w)?, read(h)?))
}
