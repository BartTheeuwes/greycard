use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use crate::tr;
use greycard_edit::mask::Shape;
use greycard_edit::retouch::Method as RetouchMethod;
use greycard_edit::{Edit, WhiteBalance};
use slint::{ComponentHandle, ModelRc, VecModel};

use crate::panel::assets::{
    another_lens_frame, offer_lenses_once, offer_model, show_lens_opened, show_looks_again,
    show_profiles,
};
use crate::panel::browser::{
    chosen_frames, count_thumb, end_thumb_turn, file_name, release_thumbnails, show_no_thumb,
    show_thumb, thumb_turns,
};
use crate::panel::cull::develop_landed;
use crate::panel::edit::{current_turn, read_edit, take_sources};
use crate::panel::history::show_history;
use crate::panel::startup::remember_last_file;
use crate::panel::viewport::picking_hint;
use crate::sheet::{self, ExportPreset, Sheet};
use crate::worker::{
    Developed, Job, LearnedReport, LensReport, Outcome, SourceKind, WhiteBase, Worker,
};
use crate::{
    App, STATE, Shared, State, WORKER, chooser, export, export_name, finish, grid, queue, settings,
};

/// A develop the worker sent, waiting for the frame that puts it on
/// the GPU.
///
/// It carries the generation it was asked for as well as the picture:
/// by the time the frame runs, the selection may have moved on again,
/// and a camera picture standing in for the newer frame's develop
/// must not be taken down by this one.
pub(crate) struct Landed {
    pub(crate) image: Developed,
    /// What the picture is, which goes up with it as the drawn
    /// picture's kind (`Develop::drawn_kind`).
    pub(crate) kind: finish::Source,
    /// The tone equalizer's guide plane for it.
    pub(crate) guide: Arc<finish::Guide>,
    /// The masks' detail planes for it, when a mask asks for them.
    pub(crate) planes: Option<Arc<crate::detail::DetailPlanes>>,
    /// The white balance it was developed at.
    pub(crate) white: WhiteBase,
    pub(crate) generation: u64,
    /// For a texture that went up before, reduced to fit the device's
    /// textures (`Renderer::developed_size`): the picture's own size,
    /// which its texture's is not. None for a develop just landed.
    pub(crate) full: Option<(u32, u32)>,
}

/// The mask at a key `is` says was answered: the film on show is printed
/// again where it was printed without it.
fn film_mask_landed(st: &mut State, is: impl Fn(crate::ai::Key) -> bool) {
    if st.develop.film_waits.iter().any(|k| is(*k)) {
        st.develop.film_mask_landed = true;
    }
}

/// A tool's hint on the status line, remembered so that putting the
/// tool down takes off this and nothing else.
pub(crate) fn show_hint(app: &App, st: &mut State, hint: &str) {
    app.set_status(hint.into());
    st.develop.hint = Some(hint.to_string());
}

/// The tool's hint taken off the status line as the tool is put down,
/// while the line still says it: whatever has been written over it
/// since, a develop's or a worker's word, stays.
pub(crate) fn drop_hint(app: &App, st: &mut State) {
    if st
        .develop
        .hint
        .take()
        .is_some_and(|h| app.get_status() == h)
    {
        app.set_status("".into());
    }
}

/// The thumbnails' pool's making on the status line, "making 12
/// pictures...", or taken off it when it is over. Like a tool's hint
/// it is remembered, and written only over an empty line or its own
/// last word: what the user did, or a develop, says more than a count,
/// and whatever was written over it since stays.
pub(crate) fn show_making(app: &App, st: &mut State, making: crate::thumbpool::Making) {
    let ours = st.views.making_said.take();
    let now = app.get_status();
    if !now.is_empty() && ours.as_deref() != Some(now.as_str()) {
        return;
    }
    // Never over the picture in Develop, whose line is clear after a
    // develop: over the grid, culling, and the lightbox only. Its own
    // word left there from the grid is taken off.
    let develop_view = !app.get_grid_open() && !app.get_cull_mode() && !app.get_lightbox();
    let line = if develop_view {
        String::new()
    } else {
        making_line(making)
    };
    app.set_status(line.as_str().into());
    st.views.making_said = (!line.is_empty()).then_some(line);
}

/// "making 12 pictures...", "making 1 picture...", "making
/// pictures..." while how many is not known, or nothing once it is
/// over.
pub(crate) fn making_line(making: crate::thumbpool::Making) -> String {
    use crate::thumbpool::Making;
    match making {
        Making::Over | Making::Left(0) => String::new(),
        Making::Left(n) => tr!("making {n} thumbnail..." | "making {n} thumbnails..." % n),
        Making::Uncounted => tr!("making thumbnails..."),
    }
}

/// Names in a sentence: "Fill 1", "Fill 1 and Fill 2", "Fill 1,
/// Fill 2 and Fill 3".
pub(crate) fn listed(names: &[String]) -> String {
    match names {
        [] => String::new(),
        [one] => one.clone(),
        [first @ .., last] => tr!("{first} and {last}", first = first.join(", "), last = last),
    }
}

/// Whether the learned highlight fill runs on the frame opened, a raw's
/// `frame` or a picture's none, as the engine's list has it
/// (`Facts::highlight_fill_skip`); why not goes to the log.
pub(crate) fn highlight_fill_takes(frame: Option<&greycard_core::raw::RawFrame>) -> bool {
    let why = match frame {
        Some(f) => greycard_engine::stages::Facts::raw(f, 0).highlight_fill_skip(),
        None => Some("the highlight fill is a raw's, and this is a rendered picture"),
    };
    if let Some(why) = why {
        tracing::debug!("{why}");
    }
    why.is_none()
}

/// What the status line says while the fill model makes `name`, the
/// `made`th of `of`, from the click on Generate until the fill is made
/// or refused; `lesser` where LaMa makes a removal too large for the
/// remove ([`Outcome::Filling`]).
pub(crate) fn filling_words(name: &str, made: usize, of: usize, lesser: bool) -> String {
    if lesser {
        // Status line: a Best or Fast fill made by Patch's model
        // instead: a long thin stroke across a window past the remove's
        // largest, or a window past it the remove cannot make here.
        tr!(
            "developing... {name} is too large for remove, using Patch instead",
            name = name
        )
    } else if of > 1 {
        tr!(
            "developing... the fill model is at work on {name}, {at} of {of}",
            name = name,
            at = made + 1,
            of = of
        )
    } else {
        tr!(
            "developing... the fill model is at work on {name}",
            name = name
        )
    }
}

/// The status line's words while the highlight fill is to come.
pub(crate) fn fill_pending_words() -> String {
    // Status line: the highlight fill's picture to come
    tr!("developing... the highlight fill is at work")
}

/// The pending fill's words on the status line, last, while `shown`,
/// and taken off it otherwise, the rest of the line as it was: the
/// worker pauses the fill's round while the editor is left (Cull, the
/// grid, the lightbox) and goes on when the frame is shown again.
pub(crate) fn show_fill_pending(app: &App, shown: bool) {
    let words = fill_pending_words();
    let status = app.get_status().to_string();
    let rest = status
        .strip_suffix(words.as_str())
        .map(|r| r.strip_suffix("; ").unwrap_or(r).to_string());
    let line = match (shown, rest) {
        (true, None) if status.is_empty() => words,
        (true, None) => format!("{status}; {words}"),
        (false, Some(rest)) => rest,
        _ => return,
    };
    app.set_status(line.into());
}

/// The export sheet's choices as the panel holds them.
pub(crate) fn read_sheet(app: &App) -> Sheet {
    Sheet {
        format: app.get_export_format().into(),
        quality: app.get_export_quality(),
        size: app.get_export_size().into(),
        custom: app.get_export_custom().into(),
        enlarge: app.get_export_enlarge().into(),
        space: app.get_export_space().into(),
        embed: app.get_export_embed(),
        sharpen: app.get_export_sharpen().into(),
        on_exists: app.get_export_on_exists().into(),
        subfolder: app.get_export_subfolder().into(),
        place: app.get_export_place().into(),
        name: app.get_export_name().into(),
        metadata: app.get_export_metadata().into(),
        mark: app.get_export_mark().into(),
        mark_text: app.get_export_mark_text().into(),
        mark_image: app.get_export_mark_image().into(),
        mark_color: app.get_export_mark_color().into(),
        mark_position: app.get_export_mark_position().into(),
        mark_size: app.get_export_mark_size(),
        mark_margin: app.get_export_mark_margin(),
        mark_opacity: app.get_export_mark_opacity(),
        border: app.get_export_border(),
        border_width: app.get_export_border_width(),
        border_color: app.get_export_border_color().into(),
    }
}

/// Whether Embed profile stands down: the file the sheet writes is not
/// sRGB, or is a JPEG XL, so its color goes in whatever the switch says. Read from
/// the sheet's own settings, as the export reads them, so a space this
/// build does not know (taken as sRGB) leaves the switch free.
pub(crate) fn show_embed(app: &App) {
    let settings = read_sheet(app).settings();
    app.set_export_embed_forced(settings.forces_profile());
}

/// Put a sheet's choices on the panel.
pub(crate) fn show_sheet(app: &App, s: &Sheet) {
    app.set_export_format(s.format.as_str().into());
    app.set_export_quality(s.quality);
    app.set_export_size(s.size.as_str().into());
    app.set_export_custom(s.custom.as_str().into());
    app.set_export_enlarge(s.enlarge.as_str().into());
    app.set_export_space(s.space.as_str().into());
    app.set_export_embed(s.embed);
    app.set_export_sharpen(s.sharpen.as_str().into());
    app.set_export_on_exists(s.on_exists.as_str().into());
    app.set_export_subfolder(s.subfolder.as_str().into());
    app.set_export_place(s.place().into());
    app.set_export_name(s.name.as_str().into());
    app.set_export_metadata(s.metadata.as_str().into());
    app.set_export_mark(s.mark.as_str().into());
    app.set_export_mark_text(s.mark_text.as_str().into());
    app.set_export_mark_image(s.mark_image.as_str().into());
    app.set_export_mark_image_name(file_name(Path::new(&s.mark_image)).into());
    app.set_export_mark_color(s.mark_color.as_str().into());
    app.set_export_mark_position(s.mark_position.as_str().into());
    app.set_export_mark_size(s.mark_size);
    app.set_export_mark_margin(s.mark_margin);
    app.set_export_mark_opacity(s.mark_opacity);
    app.set_export_border(s.border);
    app.set_export_border_width(s.border_width);
    app.set_export_border_color(s.border_color.as_str().into());
    show_embed(app);
}

/// The picker's word for no preset. A preset cannot take it as a
/// name, in any case.
pub(crate) const NO_PRESET: &str = sheet::NO_PRESET;

/// The preset the panel has chosen, none for `NO_PRESET`.
pub(crate) fn chosen_preset(app: &App) -> Option<String> {
    let name = app.get_export_preset();
    (!name.is_empty() && !sheet::reserved(&name)).then(|| name.to_string())
}

/// The export preset an export is written under, for the frame's
/// history: the one chosen, when the sheet is still that preset as
/// saved. An edited sheet is not the preset, and says nothing.
pub(crate) fn preset_in_use(app: &App) -> Option<String> {
    chosen_preset(app).filter(|_| !app.get_export_preset_edited())
}

/// The picker's entries and the one chosen, and whether the sheet has
/// moved from it: the presets as `presets` has them.
pub(crate) fn show_presets_picker(app: &App, presets: &[ExportPreset], chosen: Option<&str>) {
    // A preset an older file named "none" in some case is never listed:
    // choosing it would read as the picker's None, and no lookup finds
    // it, so it could not be deleted either.
    let names: Vec<slint::SharedString> = std::iter::once(NO_PRESET.into())
        .chain(
            presets
                .iter()
                .filter(|p| !sheet::reserved(&p.name))
                .map(|p| p.name.as_str().into()),
        )
        .collect();
    // The picker shows no preset's word in the window's language (the
    // plain entry, marked for the catalog in `filter`) and the names as
    // they are; it chooses by place, so the key is never the word.
    let labels: Vec<slint::SharedString> = std::iter::once(crate::i18n::text(NO_PRESET).into())
        .chain(names.iter().skip(1).cloned())
        .collect();
    let chosen = chosen.and_then(|n| sheet::find(presets, n));
    let key = chosen.map_or(NO_PRESET, |p| p.name.as_str());
    let index = names.iter().position(|n| n == key).unwrap_or(0);
    app.set_export_presets(ModelRc::new(VecModel::from(names)));
    app.set_export_preset_labels(ModelRc::new(VecModel::from(labels)));
    app.set_export_preset_index(index as i32);
    app.set_export_preset(key.into());
    show_edited(app, presets);
}

/// "(edited)" beside the name when the sheet writes another file than
/// the preset does.
pub(crate) fn show_edited(app: &App, presets: &[ExportPreset]) {
    let edited = chosen_preset(app)
        .and_then(|n| sheet::find(presets, &n).cloned())
        .is_some_and(|p| !p.sheet.same(&read_sheet(app)));
    if app.get_export_preset_edited() != edited {
        app.set_export_preset_edited(edited);
    }
}

/// The export sheet as the panel shows it.
#[cfg(test)]
pub(crate) fn read_export_settings(app: &App) -> export::Settings {
    read_sheet(app).settings()
}

/// Keep the presets in the settings file now, not at the window's
/// close: a preset is worth keeping even from a session that ends
/// badly. Not from a snapshot or a batch run, which have no file to
/// write (`Window::settings_file`).
fn keep_presets(st: &State, app: &App) {
    let Some(path) = &st.window.settings_file else {
        return;
    };
    settings::Settings::change_at(path, |s| {
        s.shared.export_presets = st.work.export_presets.clone();
        s.shared.export_preset = chosen_preset(app).unwrap_or_default();
        s.shared.export = read_sheet(app);
    });
}

/// The one folder an export with `sheet` writes to, and the Output
/// folder row shows: the last chosen, when the sheet goes to a folder.
/// None when each frame goes beside its own original, as it does until a
/// folder is chosen.
pub(crate) fn output_folder(st: &State, sheet: &Sheet) -> Option<PathBuf> {
    st.work
        .export_last_folder
        .clone()
        .filter(|_| sheet.takes_folder())
}

/// The folder a chooser opens on with `raw` on screen: the one last
/// chosen, else the folder of `raw`. The disk is not asked here, on the
/// window's thread: whether the folder still takes files is looked at
/// where it is about to be written to (`check_folder`), and a chooser
/// opened on one gone since opens on its nearest parent (`export::ask`).
pub(crate) fn sheet_folder(st: &State, raw: &Path) -> PathBuf {
    st.work
        .export_last_folder
        .clone()
        .or_else(|| raw.parent().map(Path::to_path_buf))
        .unwrap_or_default()
}

/// A chooser answered with `folder`: exports go there and the next
/// chooser opens there, in this run and, written at once as a preset
/// is, in the next; the sheet's Folder row reads it again. Not
/// written from a snapshot or a batch run (`Window::settings_file`).
pub(crate) fn remember_export_last_folder(st: &mut State, app: &App, folder: &Path) {
    st.work.export_last_folder = Some(folder.to_path_buf());
    app.set_export_folder_turn(app.get_export_folder_turn().wrapping_add(1));
    let Some(path) = &st.window.settings_file else {
        return;
    };
    settings::Settings::change_at(path, |s| {
        s.export_last_folder = folder.to_string_lossy().into_owned();
    });
}

/// Whether an export has gone out from the sheet, here or in an
/// earlier run: what Ctrl+E asks before it sends the selection as the
/// sheet stands rather than open it. Never from a snapshot or a batch
/// run, which have no file (`Window::settings_file`).
pub(crate) fn exported_before(st: &State) -> bool {
    st.window
        .settings_file
        .as_deref()
        .is_some_and(|path| settings::Settings::load_from(path).exported)
}

/// An export from the sheet under way: written at once, as the last
/// folder is, so a run that ends badly still has it.
fn remember_exported(st: &State) {
    let Some(path) = &st.window.settings_file else {
        return;
    };
    settings::Settings::change_at(path, |s| s.exported = true);
}

/// The worker's answer for `frame`, begun at `began`, is the answer to
/// its latest ask again (`rows::ask_shown`) only when the worker began it
/// after that ask: one begun before (in hand when a save came) is of
/// what was there then, a picture or a failure, and the ask still waits
/// on its own, which a renumber would drop.
fn answered(st: &mut State, frame: &crate::versions::Key, began: std::time::Instant) {
    if st
        .views
        .asked_again
        .get(frame)
        .is_some_and(|&asked| began >= asked)
    {
        st.views.asked_again.remove(frame);
    }
}

/// Whether the worker's answer for `frame` in cell `index`, begun at
/// `began`, is newer than the last one taken for that cell, noted as the
/// last when it is (a frame queued twice is two cells, and one's answer
/// is not the other's). The
/// pool begins a frame's next answer only once the one in hand is made
/// (`thumbpool::serve`), so the one begun later knows more, its edit's
/// pictures above all; but a thread put off between its making and its
/// delivery can land after it. The older one's picture and marks would
/// then stand for good, nothing asking again (an hourglass over the
/// edit's picture, or over a look that cannot be made).
fn newest(
    st: &mut State,
    frame: &crate::versions::Key,
    index: usize,
    began: std::time::Instant,
) -> bool {
    if older(st, frame, index, began) {
        return false;
    }
    st.views.answer_began.insert((frame.clone(), index), began);
    true
}

/// Whether an answer for `frame` in cell `index`, begun at `began`, is
/// older than the last one taken for that cell ([`newest`]), not noted.
fn older(
    st: &State,
    frame: &crate::versions::Key,
    index: usize,
    began: std::time::Instant,
) -> bool {
    st.views
        .answer_began
        .get(&(frame.clone(), index))
        .is_some_and(|&last| last > began)
}

/// One picture from the thumbnails' pool, or word that none could be
/// made, put on its file's row.
pub(crate) fn take_thumbnail(st: &mut State, app: &App, outcome: Outcome) {
    match outcome {
        Outcome::Thumbnail {
            index,
            frame,
            size,
            width,
            height,
            rgb,
            cached,
            seconds,
            began,
            picture,
        } => {
            // A thumbnail of a list since replaced by another folder's,
            // or renumbered under it, would land on a stranger's cell:
            // only its own frame's.
            if st.key_of(index) != Some(frame.clone()) || !newest(st, &frame, index, began) {
                return;
            }
            // What it is of, for the tile's marks: the picture that
            // came is the frame's as it stands, behind it or not.
            st.views.saved_since.remove(&frame);
            answered(st, &frame, began);
            if picture == crate::edited_pictures::Picture::Camera {
                st.views.pictures.remove(&frame);
            } else {
                st.views.pictures.insert(frame.clone(), picture);
            }
            tracing::debug!(
                "thumbnail {}: {} in {:.1} ms",
                frame.said(),
                if cached { "from the cache" } else { "made" },
                seconds * 1000.0
            );
            count_thumb(st, index, Some(cached), seconds);
            st.views.thumb_base[index] = Some((width, height, rgb));
            st.views.thumb_made[index] = size;
            st.views.thumb_failed[index] = false;
            // The pool makes at the size wanted when it begins, not when
            // it was asked: a picture asked for large and begun after the
            // cells shrank lands small. What was asked is brought back to
            // what is in hand, or a later growth would find it asked for
            // already and leave the small picture up for good.
            if grid::asks_again(size, st.views.thumb_asked[index]) {
                st.views.thumb_asked[index] = size;
            }
            // One that was being made when the cells grew, the grid's
            // or the strip's, comes back at the old size. Nothing else
            // would ask for it again until the view next moved, and a
            // snapshot waiting on the grid would wait for ever, so ask
            // here, once at each size.
            let shown = if app.get_grid_open() {
                st.views.grid_shown
            } else {
                st.views.strip_shown
            };
            if grid::wants_bigger(size, st.views.thumb_want)
                && grid::asks_again(st.views.thumb_asked[index], st.views.thumb_want)
                && shown.is_some_and(|(f, l)| (f..=l).contains(&(index as i32)))
            {
                st.views.thumb_asked[index] = st.views.thumb_want;
                if let Some(worker) = WORKER.with(|w| w.borrow().clone()) {
                    crate::rows::ask_shown(st, &worker, index);
                }
            }
            // Shown as its edit turns it: the open file's as the panel
            // has it, another's as its sidecar does.
            let (turns, flip) = thumb_turns(st, app, index);
            show_thumb(st, app, index, turns, flip);
            crate::panel::browser::show_picture_marks(st, app, index);
            // Redraw Compare tiles after the pool updates their develop standing.
            if (st.culling.cull.as_ref()).is_some_and(|c| c.edit_tiles.contains(&index)) {
                app.window().request_redraw();
            }
        }
        Outcome::NoThumbnail {
            index,
            frame,
            began,
        } if st.key_of(index).as_ref() == Some(&frame) => {
            // Under a root that is offline a miss says only that the
            // file could not be reached: it never outranks a picture,
            // and one begun before it (made from the file as the root
            // went, landing after the cache's miss) is still taken.
            let stale = if crate::rows::is_offline(st, index) {
                older(st, &frame, index, began)
            } else {
                !newest(st, &frame, index, began)
            };
            if stale {
                return;
            }
            count_thumb(st, index, None, 0.0);
            // Nothing larger came: what was asked is what is in hand,
            // so the next look at a larger cell asks again.
            st.views.thumb_asked[index] =
                st.views.thumb_made[index].max(crate::worker::THUMB_WIDTH);
            show_no_thumb(st, app, index);
            // Its answer came, a file that cannot be read: nothing of it
            // is on its way. A failure begun before the latest ask (a read
            // of a file half written by another app's save) is not that
            // ask's answer: the tile keeps the picture it has, so only the
            // note brings the ask back after a renumber.
            st.views.saved_since.remove(&frame);
            answered(st, &frame, began);
            st.views.pictures.remove(&frame);
            crate::panel::browser::show_picture_marks(st, app, index);
        }
        _ => {}
    }
}

/// The least time a turn of the window's event loop takes pictures
/// in for, before it lets the window draw and hear its input: the
/// first turn's, which serves the files on screen.
pub(crate) const THUMB_TURN: Duration = Duration::from_millis(8);

/// The most: how long input can wait on the pictures, on top of the
/// frame it was already waiting on.
pub(crate) const THUMB_TURN_MOST: Duration = Duration::from_millis(100);

/// How many pictures are taken from the outbox at a time, between
/// looks at the clock.
const THUMBS_AT_ONCE: usize = 32;

/// How long a turn takes pictures in for, when the window spent
/// `between` on the frame and the input since the last: as long
/// again, within [`THUMB_TURN`] and [`THUMB_TURN_MOST`], so half the
/// window's time goes to the pictures however dear a frame is. When
/// the strip and the grid had a cell for every row, a frame over a
/// folder of twenty thousand cost 45 to 200 ms, and a fixed 8 ms, with
/// a frame after each, took a warm folder of that size 12 to 28 s to
/// fill. They have cells for the screen alone now (`cells.rs`), and a
/// frame is cheap, but a dear one still gets its half.
pub(crate) fn thumb_turn(between: Option<Duration>) -> Duration {
    between.map_or(THUMB_TURN, |b| b.clamp(THUMB_TURN, THUMB_TURN_MOST))
}

/// The pictures waiting in the pool's outbox, taken in for `budget`,
/// the files on screen first. What is left is taken on a timer rather
/// than a call on the event loop: the loop takes in every call queued
/// before it draws, and a timer's turn comes after the frame and the
/// input.
pub(crate) fn take_thumbnails(
    app: &App,
    state: &Rc<Shared>,
    batch: crate::thumbpool::Batch,
    budget: Duration,
) {
    let started = Instant::now();
    let left = {
        let mut st = state.borrow_mut();
        let left = loop {
            let (outcomes, left) = batch.take(THUMBS_AT_ONCE);
            for outcome in outcomes {
                take_thumbnail(&mut st, app, outcome);
            }
            if !left || started.elapsed() >= budget {
                break left;
            }
        };
        end_thumb_turn(&mut st, app, started, left);
        left
    };
    if left {
        let (app_weak, ended) = (app.as_weak(), Instant::now());
        slint::Timer::single_shot(Duration::ZERO, move || {
            let (Some(app), Some(state)) = (app_weak.upgrade(), STATE.with(|s| s.borrow().clone()))
            else {
                return;
            };
            take_thumbnails(&app, &state, batch, thumb_turn(Some(ended.elapsed())));
        });
    }
}

/// Why the learned denoiser's tiers rest on a raw, or nothing: it lost
/// this graphics card while it ran (on record for this card, driver,
/// and build). The section says so and its tiers rest, while the
/// profiled denoise works as on any raw. An X-Trans raw takes each
/// tier's X-Trans network, as a Bayer raw takes its own.
pub(crate) fn learned_unavailable(off_card: bool) -> String {
    if off_card {
        tr!("learned: not on this graphics card")
    } else {
        String::new()
    }
}

/// [`learned_unavailable`] for the raw open now, shown: at its open, and
/// again when the card's record may have changed (the models probe has
/// read it, or a develop's run put the denoiser off the card). Not on a
/// picture, whose tiers rest as "raw only" whatever the card.
pub(crate) fn show_learned_unavailable(app: &App) {
    if !app.get_raw_input() {
        return;
    }
    // As known now: the first read of the record loads ONNX Runtime,
    // which is the worker's to do, not this thread's.
    let off_card = crate::ai::learned_off_card_known();
    app.set_learned_unavailable(learned_unavailable(off_card).into());
    app.set_learned_retry(off_card);
}

/// The Noise section's words for a develop whose edit asks for the
/// learned denoiser and had none of it (`learned`, the develop's
/// report): the runtime or the model not there, or a run that failed,
/// the engine's own denoise in its place, or a mosaic it has no network
/// for. Said for as long as it is so: every develop of the frame says
/// it again, a kept one included (the engine reports a base that stood
/// in as the stand-in it is). "" where it ran, its answer was kept, it
/// was not asked for, or the card is the reason, which
/// [`learned_unavailable`] says. Why is the log's.
pub(crate) fn learned_missed(learned: &LearnedReport) -> String {
    match learned {
        LearnedReport::Missing(_) | LearnedReport::Failed(_) => {
            tr!("learned: failed to run")
        }
        LearnedReport::Unavailable(why) if *why != greycard_engine::stages::OFF_CARD => {
            tr!("learned: failed to run")
        }
        _ => String::new(),
    }
}

/// Whether the raw open now is an X-Trans one, whose tiers are their
/// X-Trans networks.
fn open_xtrans(st: &State) -> bool {
    st.develop.frame.as_ref().is_some_and(
        |(f, _)| matches!(&f.layout, greycard_core::raw::SensorLayout::Cfa(p) if p.is_xtrans()),
    )
}

/// A result from the worker, on the UI thread.
pub(crate) fn deliver(app: &App, outcome: Outcome) {
    let Some(state) = STATE.with(|s| s.borrow().clone()) else {
        return;
    };
    match outcome {
        outcome @ (Outcome::Thumbnail { .. } | Outcome::NoThumbnail { .. }) => {
            let started = Instant::now();
            let mut st = state.borrow_mut();
            take_thumbnail(&mut st, app, outcome);
            end_thumb_turn(&mut st, app, started, false);
        }
        Outcome::Thumbnails(batch) => take_thumbnails(app, &state, batch, thumb_turn(None)),
        Outcome::Opened {
            generation,
            as_shot,
            frame,
            profile,
            lens,
            lens_options,
            kind,
            shot,
            taken,
            blend,
        } => {
            let mut st = state.borrow_mut();
            // What the open says of the frame is taken while the frame
            // is the one chosen, though a develop asked as it decoded
            // (a slider's, the Original's, an undo) moved the
            // generation on: that develop's picture lands at its own.
            if !crate::panel::browser::opened_is_current(&st, generation) {
                return;
            }
            let behind = generation != st.develop.generation;
            // The last file's fills to come are not this one's.
            st.develop.fills_pending.clear();
            st.develop.highlight_pending = false;
            app.set_fill_fraction(-1.0);
            // A fresh raw's learned-denoiser blend from its ISO: into
            // the open cell's line (and that line alone: a version at
            // its own strength keeps it, one still at the default waits
            // for its own open), the edit under develop and the panel,
            // once.
            // A frame of the export queue's view takes it on its queued
            // edit alone, its sidecar left as it is (`State::line_mut`
            // refuses it there).
            let frozen = crate::panel::queue_view::frozen(&st);
            // The frame's capture lift is its line's from the line's read
            // (`on_disk::lift_unrecorded`); the frame decoded only agrees.
            if let (Some(f), Some(i)) = (frame.as_ref(), st.current)
                && let Some(line) = st.line(i)
                && !line.recorded()
                && line.current().lift != greycard_edit::baseline::FrameStart::of_frame(f).lift
            {
                tracing::warn!(
                    "{}: its line starts at a lift of {:?}, the frame decoded says {:?}",
                    st.path_at(i).map(|p| file_name(p)).unwrap_or_default(),
                    line.current().lift,
                    greycard_edit::baseline::FrameStart::of_frame(f).lift
                );
            }
            if let Some(b) = blend
                && let Some(i) = st.current
                && (frozen || crate::rows::seed_landed(&mut st, i, b))
            {
                // The overrides' edit is the panel's, seed and all.
                let file = st.path_at(i).cloned();
                if let Some((f, e)) = st.launch.overridden.as_mut()
                    && file.as_ref() == Some(f)
                {
                    e.noise.learned_strength = b;
                }
                crate::panel::edit::landed_under_panel(&mut st, |e| {
                    e.noise.learned_strength = b;
                });
                app.set_denoise_learned_strength(b);
                // The develop asked since was sent before the blend was
                // known: the edit is developed again with it, unless the
                // Original is on show, whose develop is not the edit's,
                // or with the learned denoiser off, which leaves the
                // blend unused.
                if behind && !st.develop.original.on && st.develop.edit.noise.tier().is_some() {
                    develop_again(&mut st, app);
                }
            }
            // The size its develop lands at, for the edit's picture
            // standing in for that develop, which goes up now if it
            // was waiting on it.
            if let Some(c) = st.current {
                let size = frame.as_ref().map(|f| {
                    let (w, h) = greycard_engine::stages::Facts::raw(f, 0).full();
                    (w as u32, h as u32)
                });
                let path = st.path_of(c).clone();
                let opened = &mut st.develop.opened_sizes;
                opened.retain(|(p, _)| *p != path);
                if opened.len() >= 8 {
                    opened.remove(0);
                }
                opened.push((path, size));
                crate::panel::film::panel_frame(&st, Some(c));
                crate::panel::cull::size_opened(&mut st, app);
            }
            // A mosaic's aberration is measured on it, and the
            // profile's switch stands down.
            app.set_lens_ca_measured(
                frame
                    .as_ref()
                    .is_some_and(|f| greycard_engine::stages::Facts::raw(f, 0).measures_ca()),
            );
            // A file that corrects its own shading: Vignetting is Auto
            // there with no profile, and Off leaves it as shot.
            app.set_lens_file_shading(frame.as_ref().is_some_and(|f| {
                greycard_engine::stages::Facts::raw(f, 0)
                    .file_corrects()
                    .vignetting
            }));
            // The highlight fill's switch stands down on a frame the
            // fill does not take, its setting kept; why is the log's.
            let takes = highlight_fill_takes(frame.as_deref());
            st.develop.fill_takes = Some(takes);
            app.set_highlight_fill_takes(takes);
            // The hot pixel choice stands down where the develop has no
            // repair to set (a linear file, a merge, another mosaic),
            // its setting kept.
            app.set_hot_pixels_takes(
                frame.as_ref().is_some_and(|f| {
                    greycard_engine::stages::Facts::raw(f, 0).repairs_hot_pixels()
                }),
            );
            st.develop.frame = frame.zip(profile);
            crate::panel::color::learn_monochrome(&mut st, app);
            // The camera the file names, and what the profile
            // directory holds for it: taken on open, not on develop.
            st.develop.camera = st
                .develop
                .frame
                .as_ref()
                .map(|(f, _)| (f.make.clone(), f.model.clone()))
                .unwrap_or_default();
            st.develop.other_names = st
                .develop
                .frame
                .as_ref()
                .map(|(f, _)| f.other_names.clone())
                .unwrap_or_default();
            // The listing held, never a walk of the directory here.
            crate::panel::assets::profiles_opened(&mut st);
            crate::panel::by_name::frame_opened(&mut st);
            crate::panel::assets::take_looks(&mut st);
            // Looked at on each open, so a look or a profile an edit
            // names, changed by hand since, is caught here too.
            crate::edited::looks_moved(&mut st);
            // Another file, so the embedded profile behind the
            // white balance is another one too.
            st.develop.white_profile = None;
            show_profiles(&st, &st.develop.edit.camera, app);
            crate::panel::assets::profiles_shown(&mut st, app);
            // After the directory is read, not before: `show_edit`
            // ran earlier in this arm, when there was nothing to list.
            show_looks_again(&st, app);
            crate::panel::assets::looks_wanted(&mut st, app);
            app.set_shot_camera(shot.camera.as_str().into());
            app.set_shot_exposure(shot.exposure.as_str().into());
            crate::panel::cull::show_style(&st, app);
            // The camera's time from the decode, for a frame the index
            // does not hold (a folder outside the roots).
            if let (Some(taken), Some(c)) = (taken, st.current) {
                let file = st.file_of(c);
                crate::panel::time_shift::seed(&mut st, file, taken);
            }
            crate::panel::time_shift::show_shot_time(&mut st, app);
            // Another frame: its own develop says which of its fills did
            // not run.
            st.develop.fills_missed = Default::default();
            crate::panel::retouch::show_missed(&st, &st.develop.edit, app);
            match &kind {
                SourceKind::Raw => {
                    app.set_raw_input(true);
                    app.set_source_note("".into());
                    show_learned_unavailable(app);
                    // Another frame: its own develop says whether its
                    // learned denoiser ran.
                    app.set_learned_missed("".into());
                    // The raw's mosaic, now known from its pixels: the
                    // menu, if the worker's read ahead had not said.
                    let mosaic = match st.develop.frame.as_ref().map(|(f, _)| &f.layout) {
                        Some(greycard_core::raw::SensorLayout::Cfa(p)) => {
                            crate::panel::browser::OpenMosaic::Known(p.mosaic())
                        }
                        Some(_) => crate::panel::browser::OpenMosaic::NotMosaic,
                        None => crate::panel::browser::OpenMosaic::Unknown,
                    };
                    if let Some(path) = st.current.and_then(|c| st.path_at(c)).cloned() {
                        crate::panel::browser::learn_mosaic(&mut st, app, &path, mosaic);
                    }
                }
                SourceKind::Picture { space, bits } => {
                    app.set_raw_input(false);
                    // The profiled denoise runs on a picture; the learned
                    // one wants a mosaic.
                    app.set_learned_unavailable(tr!("learned: raw only").into());
                    app.set_learned_retry(false);
                    app.set_learned_missed("".into());
                    app.set_source_note(
                        tr!(
                            "{bits}-bit {kind} read as {space}; already rendered",
                            bits = bits,
                            kind = st
                                .current
                                .and_then(|i| st.path_at(i))
                                .and_then(|f| f.extension())
                                .map(|e| e.to_string_lossy().to_ascii_uppercase())
                                // Export status: the picture's kind when its file has no extension
                                .unwrap_or_else(|| tr!("picture")),
                            space = space
                        )
                        .into(),
                    );
                }
            }
            // Another frame than the last: the lens filter is
            // cleared and the Maker row follows the edit's lens.
            let another = another_lens_frame(&mut st);
            let chosen = &st.develop.edit.lens.chosen;
            show_lens_opened(&lens, &lens_options, chosen, app, another);
            st.develop.lens_options = lens_options;
            st.develop.lens_options_held = None;
            // No database on the machine: the first time a picture
            // is up, the download is offered without being asked for.
            // Every model at once is offered first, once ever; the
            // lens offer then waits for a later picture.
            crate::panel::models::offer_once(&mut st, app);
            if matches!(lens, LensReport::NoDatabase) {
                offer_lenses_once(&mut st, app);
            }
            st.develop.lens = lens;
            st.develop.white_cache = None;
            // Show the frame's own white balance on the sliders, so a
            // custom setting starts from it; and keep it, for As shot
            // switched back on.
            // A picture's sliders are an offset from its own white, so
            // its As shot is the offset of zero.
            let camera = match kind {
                SourceKind::Raw => (as_shot.0 as f32, as_shot.1 as f32),
                SourceKind::Picture { .. } => {
                    // Its "as shot" is its own white: the offset sliders
                    // reach from there to the ends of the panel's lights.
                    let ((m0, m1), (d0, d1)) =
                        greycard_edit::white::picture_offset_range(greycard_core::TempTint {
                            cct: as_shot.0,
                            duv: as_shot.1,
                        });
                    app.set_picture_mired_min(m0 as f32);
                    app.set_picture_mired_max(m1 as f32);
                    app.set_picture_tint_min(d0 as f32);
                    app.set_picture_tint_max(d1 as f32);
                    (0.0, 0.0)
                }
            };
            st.develop.as_shot_white = Some(camera);
            if st.develop.edit.white_balance == WhiteBalance::AsShot {
                app.set_temperature(camera.0);
                app.set_tint(camera.1);
            }
            if let Some(t) = st.launch.preview_temperature.take() {
                app.set_as_shot(false);
                app.set_temperature(t);
            }
            // A file read again under the Original on show: its
            // Original of the new bytes in place of the edit's develop,
            // unless a develop asked since, which the Original gives
            // way to, is the one waited on.
            if !behind {
                crate::panel::original::reread_opened(&mut st, app, generation);
            }
        }
        Outcome::Developed {
            generation,
            turn,
            image,
            kind,
            guide,
            planes,
            white,
            seconds,
            sharpen,
            sources,
            learned,
            fills,
            settles,
        } => {
            release_thumbnails();
            let mut st = state.borrow_mut();
            // The Original beside the edit, under a generation of its
            // own: neither the edit's develop nor stale for one.
            if crate::panel::beside::is_ours(generation) {
                let landed = Landed {
                    image,
                    kind,
                    guide,
                    planes,
                    white,
                    generation,
                    full: None,
                };
                crate::panel::beside::landed(&mut st, app, generation, &landed);
                return;
            }
            if generation != st.develop.generation {
                return;
            }
            app.set_edit_unmade(false);
            st.develop.settle_for = settles.then_some(generation);
            st.develop.film_waits = fills.film_waits.clone();
            st.develop.film_mask_landed &= !fills.film_waits.is_empty();
            // In full, whatever was asked: nothing is owed after it.
            if !matches!(image, crate::worker::Developed::Reduced { .. }) {
                st.develop.held_reduced.owed = None;
            }
            if st.culling.cull.is_some() {
                // Culling takes the develop and not its planes: a mask's
                // Detail asks again when the panel is back.
                st.develop.planes_asked = Default::default();
                return;
            }
            // The Original's own, or the edit's, which the Original
            // gives way to.
            let original = crate::panel::original::landing(&mut st, app, generation);
            // The saved edit's pictures, from this develop: from the
            // settle, when one follows.
            if !original && !settles {
                crate::edited::landed(&st, turn);
            }
            // Sources the engine chose go into the edit, and beside the
            // sidecar's states (§724): they finish a step, they are not
            // one, and no state changes.
            if take_sources(&mut st, &sources) {
                show_history(&st, app);
            }
            // A zoom chosen on this frame's picture standing in stays,
            // on the same place, when the develop's frame is laid out.
            st.develop.stood_view = crate::panel::cull::stood_view(&st, generation);
            // The picture held from the last file gives way, fitted,
            // unless this frame was zoomed into since, or the zoom is
            // kept between frames, and the frame left's view carried to
            // this one waits to be placed (`viewport::frame_on_show`).
            let held = st.develop.held.is_some();
            crate::panel::mask::held_let_go(&mut st);
            if held && st.develop.stood_view.is_none() {
                let open = st.current;
                let carried = open
                    .and_then(|c| crate::panel::viewport::arriving_for(&st, c))
                    .map(|a| (a.zoom, a.free));
                match carried {
                    Some((zoom, free)) => {
                        st.develop.zoom = zoom;
                        st.develop.zoom_free = free;
                    }
                    None => st.develop.zoom = 0.0,
                }
            }
            // A new source, or a fit view, is centered on the next
            // frame, by the render, which knows the frame's size (the
            // crop's, not the source's); a zoomed view of the same
            // source keeps its place.
            if st.develop.zoom == 0.0 || st.develop.source_size != (image.width(), image.height()) {
                st.develop.image_size = (0, 0);
            }
            // The sharpen's measure, for its section. The develop's own
            // facts (size, time, radii, coverage) go to the log only.
            if let Some(s) = sharpen.filter(|_| !original) {
                app.set_sharpen_measured_radius(s.radius);
                app.set_sharpen_measured_threshold(s.threshold);
            }
            // What the edit went without: the only words a develop's
            // landing has of its own for the status line.
            let mut without: Vec<String> = Vec::new();
            // The learned denoiser answered the develop: ran, read back
            // from the disk cache, or kept from the develop before.
            let denoised = matches!(
                learned,
                LearnedReport::Ran { .. } | LearnedReport::Cached { .. } | LearnedReport::Kept
            );
            // The learned denoiser or a fill failed where the AI
            // features are off until the CPU-only runtime is fetched
            // (their models are not even asked for there): the runtime
            // is offered, then the model if it is still to fetch, and
            // the develop runs again once both are had.
            let denoise_failed = matches!(learned, LearnedReport::Failed(_));
            if (denoise_failed || !fills.failed.is_empty())
                && greycard_ai::runtime::fetchable().is_some()
            {
                use crate::panel::assets::AfterRuntime;
                let have =
                    |m: &greycard_ai::Model| st.develop.store.as_ref().is_some_and(|s| s.have(m));
                let xtrans = open_xtrans(&st);
                let tier = st
                    .develop
                    .edit
                    .noise
                    .learned
                    .tier()
                    .and_then(|t| greycard_ai::denoiser_for(t, xtrans));
                let next = match tier {
                    Some(model) if denoise_failed && !have(model) => {
                        AfterRuntime::Model(model, false)
                    }
                    _ if !fills.failed.is_empty() && !have(&greycard_ai::FILL) => {
                        AfterRuntime::Model(&greycard_ai::FILL, false)
                    }
                    _ => AfterRuntime::Nothing,
                };
                crate::panel::assets::runtime_first(&mut st, app, next);
            }
            // A run that lost the card in this develop put the denoiser
            // off it: its tiers rest from now.
            show_learned_unavailable(app);
            // The Original's develop is not the edit's: the section
            // keeps what the edit's last said.
            let missed = learned_missed(&learned);
            let newly = !missed.is_empty() && app.get_learned_missed().is_empty();
            if !original {
                app.set_learned_missed(missed.into());
            }
            match learned {
                LearnedReport::Off
                | LearnedReport::Kept
                | LearnedReport::Ran { .. }
                | LearnedReport::Cached { .. } => {}
                LearnedReport::Missing(model) => {
                    if st.sheets.fetch.is_none()
                        && !st.sheets.fetching
                        && !st.sheets.declined.contains(&model.id)
                    {
                        offer_model(&mut st, app, model, false);
                    }
                    without.push(tr!("the engine's denoise until the model is fetched"));
                }
                LearnedReport::Failed(message) => {
                    // Every develop of the frame reports it: the log
                    // warns once, as the section starts to say it.
                    if newly {
                        tracing::warn!("learned denoiser failed: {message}; the engine's denoise");
                    } else {
                        tracing::debug!("learned denoiser failed: {message}; the engine's denoise");
                    }
                    without.push(tr!("learned denoise failed"));
                }
                LearnedReport::Unavailable(why) => {
                    without.push(tr!("no denoise: {why}", why = why));
                }
            }
            // The fills left as they were, and why. A missing model is
            // offered, as the denoiser's is.
            if !fills.missing.is_empty() {
                let names: Vec<String> = fills.missing.iter().map(|(n, _)| n.clone()).collect();
                without.push(tr!(
                    "{names} left as it was until the fill model is fetched"
                        | "{names} left as they were until the fill model is fetched" % names.len(),
                    names = listed(&names)
                ));
                // The first model waited on that can be had here: the
                // generative remove, or its four steps, not on a
                // machine without WebGPU or a card under its need.
                let removes = crate::ai::FillHaves::of(st.develop.store.as_ref())
                    .why_not(greycard_edit::retouch::FillChoice::Best)
                    .is_none();
                let model = fills.missing.iter().map(|(_, m)| *m).find(|m| {
                    (m.id != greycard_ai::REMOVE.id && m.id != greycard_ai::REMOVE_FAST.id)
                        || removes
                });
                if let Some(model) = model
                    && st.sheets.fetch.is_none()
                    && !st.sheets.fetching
                    && !st.sheets.declined.contains(&model.id)
                {
                    offer_model(&mut st, app, model, false);
                }
            }
            // The fills the worker makes after this picture: outlined
            // while they wait, the bar ready for the first of them.
            st.develop.fills_pending = fills.pending.clone();
            app.set_fill_fraction(if fills.pending.is_empty() { -1.0 } else { 0.0 });
            // The learned highlight fill to come, the picture without
            // it until then: said on the status line (below), until a
            // develop lands that waits on none.
            st.develop.highlight_pending = fills.highlight_pending;
            // Which engine made each Fill, for its row's "Another".
            if crate::panel::retouch::took_engines(&mut st, &fills.engines) {
                crate::panel::retouch::show_patches(&st, &st.develop.edit, app);
            }
            for name in &fills.no_gpu {
                without.push(tr!(
                    "{name} left as it was: the remove needs a GPU",
                    name = name
                ));
            }
            // The lens blur without its depth: the model offered where
            // it is not here, as the denoiser's is. Why, in the log.
            let lens_blur = st.develop.edit.lens_blur.options().is_some();
            if !original {
                st.develop.lens_depth = fills.depth_given.clone();
                st.develop.lens_depth_pending =
                    lens_blur && fills.depth == crate::worker::DepthReport::Pending;
            }
            // Said only where the model is what is missing: a run that
            // failed with it in the store is the log's alone.
            if lens_blur && let crate::worker::DepthReport::Missing(why) = &fills.depth {
                tracing::info!("lens blur: the depth map: {why}");
                let model = &greycard_ai::DEPTH;
                if !st.develop.store.as_ref().is_some_and(|s| s.have(model)) {
                    without.push(tr!("Lens blur needs the Depth model"));
                    if st.sheets.fetch.is_none()
                        && !st.sheets.fetching
                        && !st.sheets.declined.contains(&model.id)
                    {
                        offer_model(&mut st, app, model, false);
                    }
                }
            }
            // Each Fill that did not run, signed at its row for as long
            // as the develops say so; the Original's develop is not the
            // edit's, and the rows keep what the edit's last said.
            let was: Vec<u64> = (st.develop.edit.retouch.patches.iter())
                .filter(|p| st.develop.fills_missed.get(&st, p.id).is_some())
                .map(|p| p.id)
                .collect();
            if !original {
                let missed = crate::panel::retouch::missed(&st, &st.develop.edit, &fills);
                let of = crate::panel::edit::develop_of(&st);
                st.develop.fills_missed = crate::panel::retouch::FillsMissed::of(of, missed);
            }
            crate::panel::retouch::show_missed(&st, &st.develop.edit, app);
            for (name, why) in &fills.failed {
                // Every develop of the frame reports it: the log warns
                // once, as its row starts to say it.
                let signed = st
                    .develop
                    .edit
                    .retouch
                    .patches
                    .iter()
                    .any(|p| p.name() == *name && was.contains(&p.id));
                if signed {
                    tracing::debug!("fill {name} failed: {why}");
                } else {
                    tracing::warn!("fill {name} failed: {why}");
                }
                // A removal the card was short of is said once, below.
                if fills.short.iter().any(|(n, ..)| n == name) {
                    continue;
                }
                without.push(if fills.no_memory.contains(name) {
                    // Status line: a Fill refused for the system's memory
                    tr!(
                        "{name} left as it was: not enough memory for the fill",
                        name = name
                    )
                } else if fills.cut_short.contains(name) {
                    // Status line: a Fill greycard ended in the making of
                    tr!(
                        "{name} left as it was: the fill was stopped before it finished",
                        name = name
                    )
                } else {
                    // Why is the log's.
                    tr!("{name} left as it was: the fill model failed", name = name)
                });
            }
            // A sentence of its own, first on the line (below).
            // Short of what greycard itself holds, said so, not as a
            // card too small or another program's.
            let card_short = fills.short.first().map(|(name, need, free)| {
                if fills.too_large.contains(name) {
                    crate::panel::retouch::card_too_large()
                } else if fills.short_ours.contains(name) {
                    crate::panel::retouch::card_short_ours(*need, *free)
                } else {
                    crate::panel::retouch::card_short(*need, *free)
                }
            });
            // A preset or a sync's own words ("Muted Slide onto 3
            // frames"), left here for the develop this generation is,
            // so its "developing..." does not take them away for good.
            // `take_if` leaves a stash whose generation does not match
            // in place rather than clearing it, but that never
            // misfires: generations only rise, so a stash an earlier
            // develop's landing did not want is for a generation this
            // one will never equal either, and `take_current` clears
            // it outright once a newer develop is asked for, before it
            // can sit and wait for one.
            // A first round leaves them for the settle's landing.
            let said = if settles {
                st.develop
                    .status_after_develop
                    .as_ref()
                    .filter(|(g, _)| *g == generation)
                    .map(|(_, s)| s.clone())
            } else {
                st.develop
                    .status_after_develop
                    .take_if(|(g, _)| *g == generation)
                    .map(|(_, s)| s)
            };
            // A dropper in hand keeps its hint: the defringe's arms
            // itself by asking for a develop, and the instructions
            // must not be what that develop takes away.
            let picking = app.get_picking();
            if picking.is_empty() {
                // The set's own words first, then the start's note
                // that the window draws in software (the run's first
                // landing only), then what the edit went without;
                // none of these, an empty line. The develop's size,
                // time, and values are the log's (the worker's
                // "developed WxH: ..." line).
                let start = if original {
                    None
                } else {
                    st.develop.start_note.take()
                };
                let without = (!without.is_empty()).then(|| without.join(", "));
                // Not while the grid or the lightbox is up: the round
                // waits for the editor, and the words come back with it.
                let left = app.get_grid_open() || st.culling.lightbox.is_some();
                let filling = (st.develop.highlight_pending && !left).then(fill_pending_words);
                // The Fills the worker makes after this picture, said
                // from its landing on: the round's walk comes to the
                // first of them before the model says it is at work
                // (issue 310), and the line is not to stand empty
                // while the bar waits.
                let fills_next = fills
                    .pending
                    .first()
                    .filter(|_| !left && !original)
                    .and_then(|id| st.develop.edit.retouch.patches.iter().find(|p| p.id == *id))
                    .map(|p| filling_words(&p.name(), 0, fills.pending.len(), false));
                // The lens blur's depth, made after this picture.
                let depth_next = (lens_blur
                    && fills.depth == crate::worker::DepthReport::Pending
                    && !left
                    && !original)
                    .then(|| tr!("Making the depth map..."));
                // A frame whose masks wait on a shape nothing has
                // measured yet is read-only, and says so first (§724).
                // So does a frame standing in under a sidecar that
                // could not be read: its warning stands over the
                // picture it developed under the default edit.
                let read_only = st.current.and_then(|c| {
                    st.from_row
                        .get(st.file_of(c))
                        .and_then(|r| r.unread.clone())
                        .or_else(|| {
                            st.line(c)
                                .is_some_and(|l| l.current_waits())
                                .then(|| crate::panel::browser::read_only_words(&st, c))
                        })
                });
                // Said once when a refused turn left the same words.
                let said = said.filter(|s| Some(s.text()) != read_only.as_deref());
                let done = match &said {
                    Some(crate::panel::plate::Said::Done(word)) => Some(word.clone()),
                    _ => None,
                };
                // The line with the action's words and without: a
                // finished action's go down on their own (`plate`),
                // and the line without them stands.
                let line = |said: Option<&str>| {
                    let status: Vec<&str> = (read_only.as_deref().into_iter())
                        .chain(said)
                        .chain(start.as_deref())
                        .chain(without.as_deref())
                        .chain(fills_next.as_deref())
                        .chain(depth_next.as_deref())
                        .chain(filling.as_deref())
                        .collect();
                    let status = status.join("; ");
                    match &card_short {
                        Some(c) if status.is_empty() => c.clone(),
                        Some(c) => format!("{c} {status}"),
                        None => status,
                    }
                };
                let status = line(said.as_ref().map(|s| s.text()));
                let under = line(None);
                crate::panel::plate::landed(&mut st, app, status, under, done);
            } else {
                let hint = picking_hint(&st, picking.as_str());
                show_hint(app, &mut st, &hint);
                crate::panel::plate::unstand(&mut st);
            }
            // Its line goes to the log; the status line says what shows.
            if original {
                tracing::info!(
                    "the Original of the frame: {}x{}, developed in {seconds:.2} s",
                    image.width(),
                    image.height()
                );
                app.set_status(crate::panel::original::word().into());
                crate::panel::plate::stands(&mut st, app);
            } else if st.develop.beside.on {
                // The before and after view's word, where the landing
                // has nothing else to say.
                crate::panel::beside::edit_said(&mut st, app);
            }
            // The picture the viewport draws from the next frame on,
            // whether it takes a camera picture's place or stands
            // where the last frame's develop stood.
            st.develop.shown_size = (image.width(), image.height());
            st.develop.shown_turn = st.current.map(|c| (c, turn % 4));
            st.develop.drawn_camera = st
                .develop
                .frame
                .as_ref()
                .and_then(|(f, _)| crate::panel::viewport::camera_of_frame(f));
            st.develop.drawn_focus = st
                .develop
                .frame
                .as_ref()
                .and_then(|(f, _)| crate::panel::viewport::focus_of_frame(f));
            st.develop.planes_wants = planes.as_ref().map(|p| p.wants).unwrap_or_default();
            st.develop.planes_asked = Default::default();
            // A learned mask that failed may be made now: once the
            // develop is at rest, never between a first round and its
            // settle, whose working set a model's run would take.
            if !original && !settles {
                crate::panel::mask::failed_ask_again(&mut st);
            }
            // The learned denoiser answered where this machine's NPU
            // would run it but Intel's provider for it is not here:
            // offered, its license first, once the develop is at rest
            // and no other offer has the screen; one another sheet held
            // off comes at the next such develop. Never fetched unasked.
            if denoised && !original && !settles {
                crate::panel::assets::offer_npu_once(&mut st, app);
            }
            st.develop.pending = Some(Landed {
                image,
                kind,
                guide,
                planes,
                white,
                generation,
                full: None,
            });
            remember_last_file(&mut st);
            app.set_busy(false);
            app.window().request_redraw();
            // `--turn` outside culling: the key, once there is a
            // developed picture to measure the frame by, from the
            // event loop. Cleared in the callback, so the capture
            // this develop would otherwise be caught by waits for
            // the turn's own develop.
            if let Some(quarters) = st.launch.turn_at_start {
                let app_weak = app.as_weak();
                let state = state.clone();
                slint::Timer::single_shot(std::time::Duration::ZERO, move || {
                    if let Some(app) = app_weak.upgrade() {
                        state.borrow_mut().launch.turn_at_start = None;
                        app.invoke_frame_turned(quarters);
                    }
                });
            } else {
                // This develop is the turn's own (or there was never
                // a turn to wait for): a capture may go.
                st.launch.awaiting_turn = false;
            }
            crate::panel::edit::develop_answered(&mut st, app);
        }
        // By the file, not the generation: a slider moved during the
        // open's develop has moved the generation on.
        Outcome::MergeAgain { path, can } => {
            let st = state.borrow();
            if crate::panel::browser::is_open_file(&st, &path) {
                crate::panel::merge::opened(&st, app, can);
            }
        }
        Outcome::Mosaic { path, mosaic } => {
            use crate::panel::browser::OpenMosaic;
            let known = mosaic.map_or(OpenMosaic::NotMosaic, OpenMosaic::Known);
            let mut st = state.borrow_mut();
            // Read before a move of the file: known by its new path.
            let path = match &st.develop.moved_from {
                Some((at, earlier)) if earlier.contains(&path) => at.clone(),
                _ => path,
            };
            crate::panel::browser::learn_mosaic(&mut st, app, &path, known);
        }
        Outcome::Filling {
            generation,
            name,
            made,
            of,
            lesser,
        } => {
            // The outline on the viewport says where; this says why
            // the picture has not moved yet, and how much of the wait
            // is left when more than one fill is ahead.
            let mut st = state.borrow_mut();
            if generation == st.develop.generation {
                app.set_fill_fraction(0.0);
                app.set_status(filling_words(&name, made, of, lesser).into());
                crate::panel::plate::unstand(&mut st);
            }
        }
        // The bar under way with the fill: how many of its steps are
        // made.
        Outcome::FillStep {
            generation,
            step,
            of,
        } => {
            if generation == state.borrow().develop.generation {
                app.set_fill_fraction((step as f32 / of.max(1) as f32).clamp(0.0, 1.0));
            }
        }
        Outcome::Failed {
            generation,
            message,
        } => {
            release_thumbnails();
            let mut st = state.borrow_mut();
            // Recorded whether or not the develop is still the wanted one.
            tracing::error!("failed: {message}");
            if crate::panel::beside::is_ours(generation) {
                crate::panel::beside::failed(&mut st, app, generation, &message);
                return;
            }
            if generation == st.develop.generation {
                // A frame standing in under an unreadable sidecar
                // keeps its warning beside the failure.
                let unread = st.current.and_then(|c| {
                    st.from_row
                        .get(st.file_of(c))
                        .and_then(|r| r.unread.clone())
                });
                let status = match unread {
                    Some(why) => tr!("failed: {message}; {why}", message = message, why = why),
                    None => tr!("failed: {message}", message = message),
                };
                app.set_status(status.as_str().into());
                // Match Compare by toasting and badging failures in Developed Loupe.
                if st.culling.developed.is_some()
                    && let Some(c) = st.current
                {
                    render_failed_toast(&st, app, st.path_of(c));
                    app.set_edit_unmade(true);
                }
                crate::panel::plate::unstand(&mut st);
                app.set_busy(false);
                // No Original comes over a develop that failed.
                crate::panel::beside::edit_failed(&mut st, app, generation);
                // No fill of it is coming, nor a settle.
                st.develop.fills_pending.clear();
                st.develop.highlight_pending = false;
                st.develop.settle_for = None;
                app.set_fill_fraction(-1.0);
                // An open that failed before it said whether the frame
                // takes the highlight fill leaves the switch free.
                app.set_highlight_fill_takes(st.develop.fill_takes.unwrap_or(true));
                // An open that failed before anything said what the raw
                // is: the demosaic menu stops waiting.
                crate::panel::browser::mosaic_unreadable(&mut st, app);
                // The planes it was asked for are not coming: a mask's
                // Detail moved again asks for them again.
                st.develop.planes_asked = Default::default();
                // Nothing is coming: the old picture shows the panel's
                // look, and a camera picture standing in for a develop
                // that failed comes down with it.
                let stood_in = develop_landed(&mut st, app, generation);
                let held = st.develop.held.is_some();
                crate::panel::mask::held_let_go(&mut st);
                if held || stood_in {
                    app.window().request_redraw();
                }
                // A snapshot, a screenshot or an export waits for a
                // picture that will never arrive; end the run instead
                // of hanging on it.
                if st.window.batch {
                    st.launch.failed = true;
                    let _ = slint::quit_event_loop();
                }
                crate::panel::edit::develop_answered(&mut st, app);
            }
        }
        Outcome::Mask {
            key,
            shape,
            file,
            raster,
            provider,
            seconds,
            note,
            part,
        } => {
            let mut st = state.borrow_mut();
            // A Whole person or an Object run with Subject's edge: the
            // worker has Subject loaded.
            if crate::ai::takes_subject_edge(&shape) && provider.is_some() && note.is_none() {
                st.sheets.edge_loaded = true;
            }
            // Made on a frame opened before this one: that frame's. The
            // key and the shape may well be this frame's too (a mask
            // pasted across), and its own is asked for already.
            if !masks_file(&st, file.as_deref()) {
                tracing::debug!(
                    "mask: a {} raster of {} is not the open frame's",
                    shape.name(),
                    file.as_deref().map(file_name).unwrap_or_default()
                );
                return;
            }
            let key = crate::panel::mask::answer_row(&mut st, key, &shape);
            // Made for a shape the open frame's edit does not hold
            // (changed since, or another frame's): no find to say, and
            // nothing to draw it for but the same shape clicked on since,
            // until its own mask is made.
            if !crate::panel::mask::holds(&st, key, &shape) {
                let asked = st.develop.asked.get(&key) == Some(&shape);
                let name = shape.name();
                let drawn = crate::panel::mask::landed_late(&mut st, key, shape, raster);
                tracing::debug!(
                    "mask: a {name} raster at {key:?} is of no shape the open edit holds; {}",
                    if drawn {
                        "drawn until its own is made"
                    } else {
                        "let go"
                    }
                );
                if drawn {
                    app.window().request_redraw();
                }
                if asked {
                    st.develop.asked.remove(&key);
                    st.develop.quiet.remove(&key);
                    st.develop.sent_from.remove(&key);
                    st.develop.retries.remove(&key);
                    st.develop.tried.remove(&key);
                    // Stop the status line progress bar when the last pending request clears.
                    app.window().request_redraw();
                }
                return;
            }
            // Not asked for (made again by the worker for a fill over
            // it), or asked again for a raster already drawn across a
            // reopen: the user is not to be shown the mask for either.
            let quiet = st.develop.quiet.remove(&key);
            let asked = st.develop.asked.remove(&key).is_some() && !quiet;
            st.develop.sent_from.remove(&key);
            // Asked for by the user in this open (a shape added or
            // changed, or asked again from its row), not made as the
            // frame opened or again by the worker: only that one's
            // find is said on the status line.
            let sought = asked && crate::panel::mask::sought(&st, key, &shape);
            let from_its_row = st.develop.sought.remove(&key);
            // A preset's, and not asked for again since from its row.
            let laid = !from_its_row && st.develop.preset_shapes.get(&key) == Some(&shape);
            st.develop.masks_failed.remove(&key);
            st.develop.mask_tries.remove(&key);
            // A try again of one that failed: the mask and the picture
            // change, and the log says so, nothing more.
            let retry = st.develop.retries.remove(&key).is_some_and(|s| s == shape);
            if retry {
                tracing::info!(
                    "mask: the {} mask at {key:?} made on a try again",
                    shape.name()
                );
            }
            // A Part asking which person it is of here: the picking,
            // with the people outlined; settled, it asks no more. An
            // ask made on a picture no longer open is that picture's.
            // An unresolved person picker is not a final mask result yet.
            let picking = matches!(part, Some(crate::ai::Unresolved::Ask(_)));
            match part {
                Some(crate::ai::Unresolved::Ask(ask))
                    if file
                        .as_deref()
                        .is_none_or(|f| crate::panel::browser::is_open_file(&st, f)) =>
                {
                    crate::panel::parts::asked(&mut st, app, key, ask)
                }
                Some(crate::ai::Unresolved::Ask(_)) => {}
                _ => {
                    st.develop.part_asks.remove(&key);
                }
            }
            // Remove a newly added shape if the model found nothing and report why.
            let nothing = !picking && note.is_some() && !raster.data().iter().any(|&v| v > 0);
            if nothing {
                if crate::panel::mask::retract(&mut st, app, key, &shape) {
                    if let Some(note) = note {
                        crate::panel::plate::say_not_found(&mut st, app, note);
                    }
                    drop(st);
                    crate::panel::mask::brush_after_retract(&state, app);
                    app.window().request_redraw();
                    return;
                }
            } else if !picking {
                st.develop.tried.remove(&key);
            }
            let name = shape.name().to_lowercase();
            // The find's red is up already where its mask has no edit
            // (`mask::shape_landed`, at the ask). Show overlay turned off
            // since, by a slider or by hand, stays off as it lands.
            st.develop.so_far.remove(&key);
            st.develop.learned.insert(key, (shape, raster));
            film_mask_landed(&mut st, |k| k == key);
            // A sky the gate did not find is said every time, cached or
            // not: the empty mask is the answer, not a failure.
            if retry {
                if let Some(note) = note {
                    tracing::info!("mask: {note}");
                }
            } else if let Some(note) = note {
                // Keep pre-existing empty shapes on the status line so stepping
                // through frames does not raise toasts on every photo.
                if nothing && laid {
                    if !st.develop.none_found.contains(&note) {
                        st.develop.none_found.push(note);
                    }
                    app.set_status(st.develop.none_found.join("; ").into());
                } else if nothing && sought {
                    crate::panel::plate::say_not_found(&mut st, app, note);
                } else {
                    app.set_status(note.into());
                }
            } else if let Some(p) = provider {
                let of = file.as_deref().map(file_name).unwrap_or_default();
                if sought {
                    tracing::info!(
                        "mask: {name} at {key:?} of {of} found on {p}, asked for by the user"
                    );
                    app.set_status(
                        tr!(
                            "{name} found on {provider} in {seconds} s",
                            name = name,
                            provider = p,
                            seconds = format!("{seconds:.2}")
                        )
                        .into(),
                    );
                } else {
                    tracing::info!(
                        "mask: {name} at {key:?} of {of} found on {p} in {seconds:.2} s, {}",
                        if asked {
                            "made as the frame opened"
                        } else {
                            "made again by the worker"
                        }
                    );
                }
            }
            app.window().request_redraw();
        }
        Outcome::Landscape { file, offers } => {
            crate::panel::landscape::found(&mut state.borrow_mut(), app, file, offers);
        }
        Outcome::MaskPicture {
            generation,
            picture: Some(picture),
        } => {
            // For the develop still drawn: its refined masks are made
            // against it on the next frame.
            let mut st = state.borrow_mut();
            if st.develop.drawn_generation == generation && st.develop.drawn_guide.picture.is_none()
            {
                st.develop.drawn_guide =
                    Arc::new(st.develop.drawn_guide.with_picture(Some(picture)));
                app.window().request_redraw();
            }
        }
        Outcome::MaskPicture { picture: None, .. } => {}
        Outcome::Edges {
            generation,
            reach,
            edges,
        } => {
            crate::panel::corners::landed(&mut state.borrow_mut(), app, generation, reach, edges);
        }
        Outcome::People { file, people } => {
            let changed =
                crate::panel::parts::people_found(&mut state.borrow_mut(), app, file, people);
            if changed {
                app.invoke_view_changed();
            }
        }
        Outcome::PersonOn {
            batch,
            frame,
            found,
        } => {
            let landed =
                crate::panel::parts_all::landed(&mut state.borrow_mut(), app, batch, frame, found);
            if landed == crate::panel::parts_all::Landed::Open {
                app.invoke_view_changed();
            }
        }
        Outcome::MaskSoFar {
            key,
            shape,
            file,
            raster,
            whole,
        } => {
            let mut st = state.borrow_mut();
            if masks_file(&st, file.as_deref())
                && crate::panel::mask::landed_so_far(&mut st, key, shape, raster, whole)
            {
                app.window().request_redraw();
            }
        }
        // The card short of a learned mask asked for: it runs on the
        // CPU, which takes a while, and the line says so as a part's
        // run there does.
        Outcome::MaskOnCpu { key, file, status } => {
            let st = state.borrow();
            // Of a frame opened before this one: not this one's to say.
            if !masks_file(&st, file.as_deref()) {
                return;
            }
            let d = &st.develop;
            let asked = key.is_none_or(|key| {
                d.asked
                    .keys()
                    .any(|k| *d.sent_from.get(k).unwrap_or(k) == key && !d.quiet.contains(k))
            });
            if asked {
                app.set_status(status.into());
            }
        }
        Outcome::Depth {
            key,
            file,
            map,
            made_for,
            provider,
            seconds,
        } => {
            let mut st = state.borrow_mut();
            if !masks_file(&st, file.as_deref()) {
                tracing::debug!("mask: a depth map of another frame");
                return;
            }
            // Another copy's (another version of the file, or another
            // lens or turns), answered late: not this one's to draw. Its
            // own ask is out, or the worker asks again once the develop
            // of this copy settles.
            let edit = st.develop.edit.clone();
            if made_for != crate::panel::mask::depth_wanted(&st, &edit) {
                tracing::debug!("mask: a depth map of another copy of the frame");
                return;
            }
            // One depth map resolves all pending Depth shapes (including
            // moved ones) without touching non-Depth shapes at `key`. Report
            // on the status line only when requested by the user.
            let answered: Vec<crate::ai::Key> = st
                .develop
                .asked
                .iter()
                .filter(|(_, s)| s.is_depth())
                .map(|(k, _)| *k)
                .collect();
            let mut asked = false;
            let mut sought = false;
            for k in answered {
                st.develop.asked.remove(&k);
                st.develop.sent_from.remove(&k);
                st.develop.mask_tries.remove(&k);
                st.develop.retries.remove(&k);
                if !st.develop.quiet.remove(&k) {
                    asked = true;
                    sought |= crate::panel::mask::sought(&st, k, &Shape::DEPTH);
                }
                st.develop.sought.remove(&k);
            }
            // Every Depth shape reads this map: none of them failed now.
            let failed: Vec<crate::ai::Key> = st
                .develop
                .masks_failed
                .iter()
                .filter(|(_, (s, _))| s.is_depth())
                .map(|(k, _)| *k)
                .collect();
            for k in failed {
                st.develop.masks_failed.remove(&k);
                st.develop.mask_tries.remove(&k);
            }
            st.develop.depth = Some(map);
            // One map serves every Depth shape.
            let depths: Vec<crate::ai::Key> = edit
                .adjustments
                .iter()
                .flat_map(|a| a.mask.live().map(|(i, c)| (a.id, i, c.shape.is_depth())))
                .filter_map(|(id, i, depth)| depth.then_some((id, i)))
                .collect();
            film_mask_landed(&mut st, |k| depths.contains(&k));
            if let Some(p) = provider {
                let name = Shape::DEPTH.name().to_lowercase();
                let of = file.as_deref().map(file_name).unwrap_or_default();
                if sought {
                    tracing::info!(
                        "mask: {name} at {key:?} of {of} found on {p}, asked for by the user"
                    );
                    app.set_status(
                        tr!(
                            "{name} found on {provider} in {seconds} s",
                            name = name,
                            provider = p,
                            seconds = format!("{seconds:.2}")
                        )
                        .into(),
                    );
                } else {
                    tracing::info!(
                        "mask: {name} at {key:?} of {of} found on {p} in {seconds:.2} s, {}",
                        if asked {
                            "made as the frame opened"
                        } else {
                            "made again by the worker"
                        }
                    );
                }
            }
            app.window().request_redraw();
        }
        Outcome::MaskFailed {
            key,
            shape,
            file,
            message,
        } => {
            let mut st = state.borrow_mut();
            tracing::error!("mask: {message}");
            if !masks_file(&st, file.as_deref()) {
                return;
            }
            let key = crate::panel::mask::answer_row(&mut st, key, &shape);
            // The shape at `key` was requested from a different row, so
            // ignore this failure.
            if st.develop.sent_from.contains_key(&key) {
                return;
            }
            if st.develop.asked.get(&key) == Some(&shape) {
                if !crate::panel::mask::holds(&st, key, &shape) {
                    st.develop.asked.remove(&key);
                    st.develop.quiet.remove(&key);
                    st.develop.retries.remove(&key);
                    st.develop.tried.remove(&key);
                    app.window().request_redraw();
                    return;
                }
                st.develop.quiet.remove(&key);
                let retry = st.develop.retries.remove(&key).is_some();
                // Said once: a try again that fails too is the log's.
                // An ask from the warning in its row is the user's own,
                // so its failure is said.
                let (tries, why) = st.develop.mask_tries.entry(key).or_default();
                if !retry {
                    app.set_status(tr!("mask: {message}", message = message).into());
                }
                *why = message;
                // The last try: its row says so from here on, and the
                // log once.
                if *tries >= crate::panel::mask::MASK_TRIES {
                    tracing::info!(
                        "mask: the mask at {key:?} failed on every try of this open; its row says so"
                    );
                }
                let file = st.develop.learned_of.clone();
                st.develop.masks_failed.insert(key, (shape, file));
                // A capture waiting on this shape is waiting no more.
                app.window().request_redraw();
            }
        }
        Outcome::Fetching {
            name,
            file,
            done,
            total,
        } => {
            crate::panel::models::progress(&mut state.borrow_mut(), app, name, file, done, total);
            let short = name.split(',').next().unwrap_or(name);
            app.set_status(
                tr!(
                    "downloading {name}: {done} of {total} MB",
                    name = short,
                    done = done / 1_000_000,
                    total = total / 1_000_000
                )
                .into(),
            );
        }
        Outcome::Fetched { model } => {
            let mut st = state.borrow_mut();
            st.sheets.fetching = false;
            crate::panel::mask::depth_offered_now(&mut st, app);
            st.develop.asked.clear();
            st.develop.sent_from.clear();
            st.develop.masks_failed.clear();
            crate::panel::mask::tries_afresh(&mut st);
            st.sheets.fetch_failed.retain(|id| *id != model.id);
            crate::panel::mask::show_missing(&st, app);
            let short = model.name.split(',').next().unwrap_or(model.name);
            crate::panel::plate::say_done(&mut st, app, tr!("{name} is ready", name = short));
            if model.id == greycard_ai::SAM3.id {
                crate::panel::parts::model_answered(&mut st, app, true);
            }
            // A Landscape press waiting on this download, or on the
            // sheet it held, goes on.
            crate::panel::landscape::resume(&mut st, app);
            // Either Subject file arriving means the worker's loaded
            // one, if any, may no longer be the one to use: drop it,
            // so the next Subject mask picks up the new choice rather
            // than running on the session's first one until restart.
            if model.id == greycard_ai::SUBJECT.id || model.id == greycard_ai::SUBJECT_WEBGPU.id {
                // A Whole person or an Object made meanwhile with SAM's
                // edge is asked for again, for Subject's.
                st.develop
                    .learned
                    .retain(|_, (s, _)| !crate::ai::takes_subject_edge(s));
                st.sheets.edge_loaded = false;
                WORKER.with(|w| {
                    if let Some(w) = &*w.borrow() {
                        w.forget_subject();
                    }
                });
            }
            // A learned mask that fell back to its base raster for want
            // of a model may be had now.
            WORKER.with(|w| {
                if let Some(w) = &*w.borrow() {
                    w.models_arrived();
                }
            });
            // A denoiser the edit is waiting for, or the fill model
            // with a fill to make: develop again with it.
            develop_for(&mut st, app, |m| m.id == model.id);
            if model.id == greycard_ai::FILL.id {
                crate::panel::corners::model_landed(&mut st, app);
            }
            // A fetch of every model goes on to the next.
            crate::panel::models::landed(&mut st, app, model.id, None);
            app.window().request_redraw();
        }
        Outcome::RuntimeFetched { runtime } => {
            let mut st = state.borrow_mut();
            st.sheets.fetching = false;
            st.sheets.fetch_failed.retain(|id| *id != runtime.id);
            let short = runtime.name.split(',').next().unwrap_or(runtime.name);
            if greycard_ai::registry::runtime(runtime.id).is_some() {
                app.set_status(
                    tr!(
                        "{name} is ready: the AI features run on the CPU, slower",
                        name = short
                    )
                    .into(),
                );
                runtime_arrived(&mut st, app);
            } else {
                // Intel's provider for the NPU: the learned denoiser is
                // loaded on it at its next develop, and nothing waited.
                // Said as a model's arrival is, a finished action's word.
                crate::panel::plate::say_done(&mut st, app, tr!("{name} is ready", name = short));
            }
            // What runs here is asked again; a fetch of every model goes on.
            crate::panel::models::runtime_landed(&mut st, app, runtime.id, None);
            app.window().request_redraw();
        }
        Outcome::FetchFailed { id, name, message } => {
            let mut st = state.borrow_mut();
            st.sheets.fetching = false;
            // The runtime's fetch failed: what it held up is let go,
            // and the AI features stay off this session.
            if greycard_ai::registry::runtime(id).is_some() {
                st.sheets.runtime_next = None;
                st.develop.part_pending = None;
            }
            tracing::error!("{name} could not be fetched: {message}");
            let status =
                crate::panel::mask::fetch_failed(&mut st.sheets.fetch_failed, id, name, &message);
            app.set_status(status.into());
            if st.develop.landscape_pending.is_some() {
                crate::panel::landscape::resume(&mut st, app);
            }
            // A fetch of every model says it on the line and goes on,
            // or, the runtime it waited on failing, lets its models go;
            // Intel's provider for the NPU failing lets none go.
            if greycard_ai::registry::runtime(id).is_some()
                || st.sheets.models.runtime_coming.is_some_and(|r| r.id == id)
            {
                crate::panel::models::runtime_landed(&mut st, app, id, Some(&message));
            } else {
                crate::panel::models::landed(&mut st, app, id, Some(&message));
            }
            // The masks waiting on it are asked about again, and may
            // now turn to another model.
            app.window().request_redraw();
        }
        Outcome::RuntimeUnusable { id, message } => {
            let mut st = state.borrow_mut();
            st.sheets.fetching = false;
            tracing::error!("{message}");
            // Not offered again this session; what it held up is let
            // go, and the masks waiting meet the same line.
            if !st.sheets.fetch_failed.contains(&id) {
                st.sheets.fetch_failed.push(id);
            }
            st.sheets.runtime_next = None;
            st.develop.part_pending = None;
            st.develop.landscape_pending = None;
            crate::panel::models::runtime_landed(&mut st, app, id, Some(&message));
            app.set_status(message.into());
            app.window().request_redraw();
        }
        Outcome::LensesFetching { done, total } => {
            app.set_status(
                tr!(
                    "downloading the lens profiles: {done} of {total} KB",
                    done = done / 1000,
                    total = total / 1000
                )
                .into(),
            );
        }
        Outcome::EditedKept { frame } => {
            let mut st = state.borrow_mut();
            if let Some(worker) = WORKER.with(|w| w.borrow().clone()) {
                crate::edited::kept(&mut st, &worker, &frame);
            }
        }
        Outcome::MasksWaiting { frames, held } => {
            crate::jobs::masks_waiting(&mut state.borrow_mut(), app, frames, held);
        }
        Outcome::EditedFailed { frame, error } => {
            let st = state.borrow();
            let visible = st.find_cell(&frame).is_some_and(|c| {
                st.culling.cull.as_ref().is_some_and(|cull| {
                    cull.shows_edit(c)
                        && cull
                            .rows(&st.views.shown)
                            .iter()
                            .any(|&r| st.views.shown[r] == c)
                })
            });
            if visible {
                if let Some(reason) = error {
                    let name = file_name(&frame.path);
                    tracing::warn!("compare: {name}: could not render the edit: {reason}");
                    render_failed_toast(&st, app, &frame.path);
                }
                app.window().request_redraw();
            }
        }
        Outcome::Making(making) => {
            let mut st = state.borrow_mut();
            show_making(app, &mut st, making);
            if making == crate::thumbpool::Making::Over {
                crate::panel::browser::thumbs_idle(&mut st, app);
            }
        }
        Outcome::LensOptions {
            generation,
            options,
        } => {
            // A look at the profile folder behind the open found another
            // list: the picker's rows again, for the frame still open.
            let mut st = state.borrow_mut();
            if !crate::panel::browser::opened_is_current(&st, generation) {
                return;
            }
            // While Find a lens is typed in, its rows stay as they are
            // under the typing; the field letting go shows these.
            if app.get_lens_filter_focused() {
                st.develop.lens_options_held = Some(options);
                return;
            }
            st.develop.lens_options = options;
            let d = &st.develop;
            crate::panel::assets::show_lens(&d.lens, &d.lens_options, &d.edit.lens.chosen, app);
        }
        Outcome::LensesFetched => {
            let mut st = state.borrow_mut();
            st.sheets.fetching = false;
            crate::panel::plate::say_done(&mut st, app, tr!("the lens profiles are ready"));
            // A fetch of every model held behind it goes on.
            crate::panel::models::pump(&mut st, app);
            // The develop keys in the index were made with the old
            // database; the next pass over each folder makes them anew.
            if let Some(indexer) = &st.views.index {
                indexer.keys_stale();
            }
            // The worker looks the open file up again on its next
            // open; ask it now, so the panel says what it found. Not
            // in culling, whose leaving opens the file anyway.
            if let Some(i) = st.current.filter(|_| st.culling.cull.is_none()) {
                st.develop.generation += 1;
                app.set_busy(true);
                let edit = st.develop.edit.clone();
                crate::panel::browser::walked_to(&mut st, i);
                let job = crate::panel::browser::open_job(&mut st, app, i, edit);
                if let Some(worker) = WORKER.with(|w| w.borrow().clone()) {
                    worker.send(job);
                    // The open says its frame, under the grid too.
                    crate::edited::note_editing(&mut st, app, &worker);
                }
            }
        }
        Outcome::LensesFetchFailed { message } => {
            let mut st = state.borrow_mut();
            st.sheets.fetching = false;
            tracing::error!("the lens profiles could not be fetched: {message}");
            app.set_status(
                tr!(
                    "the lens profiles could not be fetched: {message}",
                    message = message
                )
                .into(),
            );
            crate::panel::models::pump(&mut st, app);
        }
        Outcome::FilmFetching { done, total } => {
            crate::panel::film_data::progress(&mut state.borrow_mut(), app, done, total);
        }
        Outcome::FilmFetched => {
            let mut st = state.borrow_mut();
            crate::panel::film_data::landed(&mut st, app, None, false);
            // An edit with a film on, developed without it, has it now.
            if st.develop.edit.film.enabled && st.culling.cull.is_none() {
                develop_again(&mut st, app);
            }
        }
        Outcome::FilmFetchFailed { message, stopped } => {
            crate::panel::film_data::landed(&mut state.borrow_mut(), app, Some(&message), stopped);
        }
        Outcome::SetFrameStarted { set, index, name } => {
            let mut st = state.borrow_mut();
            if exporting(&st, &set) {
                let line = crate::panel::export_queue::progress_line(&st, &set, index, &name);
                let (at, total) = crate::panel::export_queue::position(&st, &set, index);
                if let Some(id) = st.work.jobs.of_set(&set) {
                    st.work.jobs.progress(id, index, line.clone());
                    st.work.jobs.show(app);
                }
                app.set_export_line(line.into());
                app.set_export_fraction(share(at, total));
            }
            crate::panel::queue_view::began(&mut st, app, &set, index);
        }
        Outcome::SetFrameDone {
            set,
            index,
            source,
            edit,
            version,
            done,
        } => {
            let at = format!("{} of {}", index + 1, set.total);
            // A frame a Stop passed over did not run: the bar stays.
            if !matches!(done, queue::Done::Canceled) {
                let st = state.borrow();
                if exporting(&st, &set) {
                    let (at, total) = crate::panel::export_queue::position(&st, &set, index);
                    app.set_export_fraction(share(at + 1, total));
                }
            }
            let ran = !matches!(done, queue::Done::Canceled);
            let failed = matches!(done, queue::Done::Failed { .. });
            // Its row on the jobs list: a frame further, the line as
            // the frame's start said it.
            if ran {
                let mut st = state.borrow_mut();
                if let Some(id) = st.work.jobs.of_set(&set) {
                    if failed {
                        st.work.jobs.mark_failed(id);
                    }
                    let line = st
                        .work
                        .jobs
                        .get(id)
                        .map(|j| j.line.clone())
                        .unwrap_or_default();
                    st.work.jobs.progress(id, index + 1, line);
                    st.work.jobs.show(app);
                }
            }
            // Its state no longer held for it: recorded below, or not
            // to be.
            state
                .borrow_mut()
                .work
                .export_held
                .retain(|(of, i, _)| !(Arc::ptr_eq(of, &set) && *i == index));
            {
                // Before Edit in lets go of its set, which is not counted.
                let mut st = state.borrow_mut();
                if exporting(&st, &set) {
                    crate::panel::export_reveal::frame_done(&mut st, &set, &done);
                }
                crate::panel::edit_in::frame_done(&mut st, app, &set, &done);
            }
            match done {
                queue::Done::Exported {
                    path,
                    seconds,
                    note,
                    left_out,
                    proof,
                } => {
                    tracing::info!("exported {at}: {} in {seconds:.2} s", path.display());
                    if let Some(note) = &note {
                        tracing::warn!("exported {}: {note}", path.display());
                    }
                    for item in &left_out {
                        tracing::warn!("{}: {item}", file_name(&source));
                    }
                    // A set of one ends on the file's own line, as the
                    // frame on screen always has: its name, a rename,
                    // what it went without.
                    if set.total == 1 {
                        let line = exported_line(&path, seconds, note.as_deref(), &left_out);
                        // A new name beside the earlier file, or a write
                        // over it, is the policy at work: a success like
                        // any other. Something left out holds the card.
                        let held = !left_out.is_empty();
                        state.borrow_mut().work.export_one_line = Some((set.clone(), line, held));
                    }
                    crate::panel::history::record_export(
                        &mut state.borrow_mut(),
                        app,
                        &source,
                        &edit,
                        version.as_deref(),
                        &path,
                        set.preset.clone(),
                        proof,
                    );
                }
                queue::Done::Skipped { path } => {
                    tracing::warn!("skipped {at}: {} is there already", path.display());
                    if set.total == 1 {
                        let line = tr!(
                            "{name} is there already: nothing exported",
                            name = file_name(&path)
                        );
                        // Nothing exported: the tally's skip holds the card.
                        state.borrow_mut().work.export_one_line = Some((set.clone(), line, false));
                    }
                }
                // One line for the frame; the rest of the set goes on.
                queue::Done::Failed { message } => {
                    tracing::error!("export {at} failed: {}: {message}", source.display());
                }
                queue::Done::Canceled => {}
            }
            crate::panel::export_queue::frame_done(
                &mut state.borrow_mut(),
                &set,
                index,
                ran,
                failed,
            );
            crate::panel::queue_view::marks(&state.borrow(), app);
        }
        Outcome::SetDone { set, tally } => {
            let mut st = state.borrow_mut();
            // Whatever of it was never said done holds nothing now.
            st.work
                .export_held
                .retain(|(of, _, _)| !Arc::ptr_eq(of, &set));
            let one = st
                .work
                .export_one_line
                .take()
                .filter(|(of, _, _)| Arc::ptr_eq(of, &set) && set.total == 1)
                .map(|(_, line, held)| (line, held));
            let held = one.as_ref().is_some_and(|(_, held)| *held);
            let seconds = set.started.elapsed().as_secs_f64();
            let line = one
                .map(|(line, _)| line)
                .unwrap_or_else(|| queue::finished_line(&tally, set.total, &set.place(), seconds));
            // Said on the terminal without -v when not all went.
            if tally.failed.is_empty() && tally.canceled == 0 {
                tracing::info!("export: {line}");
            } else {
                tracing::warn!("export: {line}");
            }
            if exporting(&st, &set) {
                st.work.exporting = None;
                app.set_export_running(false);
                app.set_export_stopping(false);
                // The end is the card's alone. A queue's set: its run
                // says the end, counting this set in it, or begins the
                // next set, the card up between.
                let queued = st
                    .work
                    .queue_run
                    .as_ref()
                    .is_some_and(|r| r.set.as_ref().is_some_and(|s| Arc::ptr_eq(s, &set)));
                if !queued {
                    ended(
                        &mut st,
                        app,
                        &line,
                        held || !plain(&tally),
                        set.is_canceled(),
                    );
                }
            }
            if let Some(id) = st.work.jobs.of_set(&set) {
                // Its row lists the failures under its line, to be read
                // after the card has gone or the next set has ended.
                let said = if tally.failed.is_empty() {
                    line.clone()
                } else {
                    queue::finished_counts(&tally, set.total, &set.place(), seconds)
                };
                st.work.jobs.keep_failures(id, &tally.failed);
                st.work.jobs.finish(id, set.is_canceled(), said);
                st.work.jobs.show(app);
            }
            // The queue's entry: what is left of it kept, and the next
            // begun unless the set was stopped.
            crate::panel::export_queue::set_done(&mut st, app, &set, &tally, &line);
        }
    }
}

/// Whether a set's end is a plain success, which the card may take
/// away by itself: something exported, and nothing skipped, failed,
/// stopped, or gone without a person's part.
pub(crate) fn plain(tally: &queue::Tally) -> bool {
    tally.exported > 0
        && tally.skipped == 0
        && tally.canceled == 0
        && tally.failed.is_empty()
        && tally.parts == (0, 0)
}

/// The export is over: the card stays up with `line`, what came of
/// it, held until Close when `held` (anything beyond a plain success:
/// something left out or failed, nothing exported, or a stop), and
/// going by itself after a few seconds otherwise, a new name or a write
/// over the earlier file said in the line or not. The card is up
/// in every view, so the end is said there alone: the status line's
/// step on the way, and a status line that says the same (a queue's
/// why, taken from it), are taken off. `stopped` when it did not run to
/// its end: what it wrote is then shown only when asked for.
pub(crate) fn ended(st: &mut State, app: &App, line: &str, held: bool, stopped: bool) {
    way_done(st, app);
    if app.get_status() == line {
        app.set_status("".into());
    }
    app.set_export_line(line.into());
    app.set_export_ended_held(held);
    crate::panel::export_reveal::ended(st, app, stopped);
    app.set_export_ended(true);
}

/// Says `line` on the status line as a step on the export's way to a
/// set, to be taken off as the set begins if it is still there.
pub(crate) fn say_on_the_way(st: &mut State, app: &App, line: String) {
    app.set_status(line.as_str().into());
    st.work.export_said = Some(line);
}

/// The set begins: the status line's step on the way, if nothing has
/// said anything since, is done with. Anything else stays.
pub(crate) fn way_done(st: &mut State, app: &App) {
    if let Some(line) = st.work.export_said.take()
        && app.get_status() == line.as_str()
    {
        app.set_status("".into());
    }
}

/// The share of a set done, `done` of `total`, for the job card's bar.
pub(crate) fn share(done: usize, total: usize) -> f32 {
    if total == 0 {
        0.0
    } else {
        (done.min(total) as f32) / (total as f32)
    }
}

/// Push an error toast naming `path` when rendering its edit fails.
fn render_failed_toast(st: &State, app: &App, path: &Path) {
    let name = file_name(path);
    let word = tr!("{name}: could not render the edit", name = name);
    st.window.toasts.push(app, crate::toast::Kind::Error, word);
}

/// Develop again for a model that has become usable, when the edit is
/// waiting on one `arrived` takes: the learned denoiser its tier names,
/// or the fill model with a fill to make. Not while culling.
fn develop_for(st: &mut State, app: &App, arrived: impl Fn(&greycard_ai::Model) -> bool) {
    // A model arrived: the Original kept may have gone without it.
    crate::panel::original::drop_picture(st);
    let xtrans = open_xtrans(st);
    let denoiser = st
        .develop
        .edit
        .noise
        .learned
        .tier()
        .and_then(|t| greycard_ai::denoiser_for(t, xtrans))
        .is_some_and(&arrived);
    // Either fill model: a patch drawn for the remove is LaMa's where
    // it is a thin stroke across a window past the remove's, or a
    // window past it the remove cannot make here.
    let fill = (arrived(&greycard_ai::FILL)
        || arrived(&greycard_ai::REMOVE)
        || arrived(&greycard_ai::REMOVE_FAST))
        && st.develop.edit.retouch.enabled
        && st
            .develop
            .edit
            .retouch
            .patches
            .iter()
            .any(|p| p.method == RetouchMethod::Fill);
    if (denoiser || fill) && st.culling.cull.is_none() && crate::panel::edit::develops_here(st) {
        st.develop.generation += 1;
        app.set_status(tr!("developing...").into());
        app.set_busy(true);
        let turn = current_turn(st);
        // As the panel has it for a develop: a model arriving while
        // a dropper is out must not put the converted picture, or
        // the defringe-on one, up under it.
        WORKER.with(|w| {
            if let Some(w) = &*w.borrow() {
                w.send(Job::Develop {
                    edit: crate::panel::edit::edit_to_develop(app, &st.develop.edit),
                    generation: st.develop.generation,
                    turn,
                    of: crate::panel::edit::develop_of(st),
                });
            }
        });
    }
}

/// Whether a mask the worker made on `file` is of the file the learned
/// masks are of: that file, or the path it was followed from in this
/// visit, which a mask the worker was making when it moved says. One
/// made on no file, or with none open, is taken as ever.
fn masks_file(st: &State, file: Option<&Path>) -> bool {
    let (Some(file), Some(of)) = (file, st.develop.learned_of.as_deref()) else {
        return true;
    };
    file == of || crate::panel::browser::was_at(st, of, file)
}

/// The open frame's edit as the panel has it developed again, at a new
/// generation: what a develop in flight was asked under has changed.
fn develop_again(st: &mut State, app: &App) {
    if !crate::panel::edit::develops_here(st) {
        return;
    }
    st.develop.generation += 1;
    app.set_status(tr!("developing...").into());
    app.set_busy(true);
    let job = Job::Develop {
        edit: crate::panel::edit::edit_to_develop(app, &st.develop.edit),
        generation: st.develop.generation,
        turn: current_turn(st),
        of: crate::panel::edit::develop_of(st),
    };
    WORKER.with(|w| {
        if let Some(w) = &*w.borrow() {
            w.send(job);
        }
    });
}

/// Microsoft's CPU-only runtime has arrived and loaded: what its offer
/// held up goes on. The model offer it stood in for is made now, if
/// the model is still to fetch; the masks are asked again; a part or a
/// landscape waiting is asked for, or its model offered; and an edit
/// asking for the learned denoiser or a fill is developed again.
fn runtime_arrived(st: &mut State, app: &App) {
    st.develop.asked.clear();
    st.develop.sent_from.clear();
    st.develop.masks_failed.clear();
    crate::panel::mask::tries_afresh(st);
    let store = st.develop.store.clone();
    let have = |m: &greycard_ai::Model| store.as_ref().is_some_and(|s| s.have(m));
    match st.sheets.runtime_next.take() {
        Some(crate::panel::assets::AfterRuntime::Model(model, falls_back)) if !have(model) => {
            offer_model(st, app, model, falls_back);
        }
        Some(crate::panel::assets::AfterRuntime::Edge(model)) if !have(model) => {
            crate::panel::assets::offer_edge(st, app, model);
        }
        _ => {}
    }
    if st.develop.part_pending.is_some() {
        if have(&greycard_ai::SAM3) {
            crate::panel::parts::model_answered(st, app, true);
        } else if st.sheets.fetch.is_none() && !st.sheets.declined.contains(&greycard_ai::SAM3.id) {
            offer_model(st, app, &greycard_ai::SAM3, false);
        }
    }
    crate::panel::landscape::resume(st, app);
    // A learned denoiser or a fill the edit asks for: developed again,
    // which runs it, or offers its model where it is still to fetch.
    develop_for(st, app, |_| true);
}

/// The frames an export takes as a set, in file order: each file with
/// its own edit, its turn and whether its blend is still to be seeded;
/// the frame on screen under the panel's edit, outside culling. One
/// frame when the selection is one frame.
#[cfg(test)]
pub(crate) fn set_frames(st: &mut State, app: &App) -> SetFrames {
    let chosen = chosen_frames(st);
    set_frames_of(st, app, &chosen)
}

/// `set_frames` over `frames` rather than the selection: what an
/// export pressed on a selection whose sidecars were still to be read
/// takes when they are in.
pub(crate) fn set_frames_of(st: &mut State, app: &App, frames: &[usize]) -> SetFrames {
    // Each frame's whole sidecar first, read where it stands in from
    // its row; a frame under a root that is offline cannot be decoded
    // either, and is left out with a word in the status line.
    let frames = crate::rows::load_frames(st, app, frames);
    frames
        .into_iter()
        .filter_map(|c| {
            // The panel is the current frame's outside culling only:
            // in it, the panel is no frame's (`save_edit`).
            // A state whose masks wait on the frame's shape is not the
            // picture (§724): left out, as an offline frame is, the
            // panel's copy of it included.
            if crate::panel::browser::waits_on_shape(st, app, c, "it was not exported") {
                return None;
            }
            let edit = if Some(c) == st.current && st.culling.cull.is_none() {
                read_edit(app, &st.develop.edit, st.develop.target)
            } else {
                st.line(c)?.ready()?.clone()
            };
            let file = st.file_of(c);
            let seed = crate::rows::wants_seed(st, c);
            Some((
                st.files[file].clone(),
                edit,
                st.sidecars[file].turn,
                seed,
                frame_version(st, c),
            ))
        })
        .collect()
}

/// The capture time's shift of the file at `source`, as an export
/// carries it: the meta the window holds for a file it lists (read, or
/// standing in from its row), and otherwise the sidecar beside it
/// ([`sidecar_beside`]). The shift is the meta's and not the edit's, so
/// it is taken as the set starts, a queued entry's included, rather
/// than when it was queued.
fn time_shift_of(st: &State, source: &Path) -> i64 {
    match st.file_by_path(source) {
        Some(f) => st.sidecars[f].meta.time_shift,
        None => sidecar_beside(st, source).meta.time_shift,
    }
}

/// The sidecar of the file at `source` as an export reads it: the one
/// the window holds for a file it lists and has read, and otherwise
/// the one beside it ([`sidecar_beside`]), since a row standing in for
/// an unread sidecar carries no records, title, caption, or location.
/// Its meta gives the words an export carries (`export::said_of`), its
/// records what an export over a file of ours compares, and both are
/// taken as the set starts, as the shift is.
fn frame_sidecar<'a>(st: &'a State, source: &Path) -> std::borrow::Cow<'a, greycard_edit::Sidecar> {
    let read = |idx: usize| st.from_row.get(idx).is_none_or(|r| r.read);
    match st.file_by_path(source) {
        Some(idx) if read(idx) => std::borrow::Cow::Borrowed(&st.sidecars[idx]),
        _ => std::borrow::Cow::Owned(sidecar_beside(st, source)),
    }
}

/// The sidecar of the file at `source`, read on the window's thread
/// from what lies beside the file, never from the file itself: with
/// sidecars on, the `.gcd` with what the XMP beside it says taken over
/// its meta by the open's own rules (`on_disk::read_words`), nothing
/// written; with them off, nothing, as the window reads nothing beside
/// a frame then (`held::from_disk_knowing`). A frame never opened, a
/// queued entry's from another folder above all, so carries the
/// keywords another program put in its XMP.
///
/// What the file says inside it (the camera's stars, the words another
/// program wrote into its packet) is the index row's where the window
/// lists the frame and its row has them, and otherwise none: reading it
/// would fetch the head of every unread frame with no `.gcd` on this
/// thread, so such a frame's export carries none of it, as it did
/// before it read the XMP. Under a root that is offline nothing is
/// read, as the window reads no sidecar there, and the export carries
/// no words.
fn sidecar_beside(st: &State, source: &Path) -> greycard_edit::Sidecar {
    use greycard_edit_io::on_disk::{CameraStars, Lift, read_words};
    let fresh = st.window.fresh();
    let inside = match st
        .file_by_path(source)
        .and_then(|f| st.from_row.get(f))
        .map(|r| r.knows().stars)
    {
        Some(CameraStars::Given(inside)) => *inside,
        _ => Default::default(),
    };
    let offline = crate::rows::offline_root_of(st, source);
    if let Some(root) = &offline {
        tracing::info!(
            "{}: its sidecar is not read for the export, {} being offline",
            source.display(),
            root.display()
        );
    }
    match st.window.sidecars() {
        Some(_) if offline.is_none() => read_words(source, &fresh, inside),
        _ => {
            let knows = greycard_library::held::Knows {
                lift: Lift::Left,
                stars: CameraStars::Given(Box::new(inside)),
                owed: false,
            };
            greycard_library::held::from_disk_knowing(source, None, &fresh, |_, _| None, knows)
                .sidecar
        }
    }
}

/// Whether the worker reads the position a geotagger put in the XMP
/// beside the file at `source` (`queue::Frame::read_position`): when
/// its sidecar would be read, with sidecars on and its root online.
fn reads_position(st: &State, source: &Path) -> bool {
    st.window.sidecars().is_some() && crate::rows::offline_root_of(st, source).is_none()
}

/// The version cell `c` is, as an export names it: none for the file's
/// own.
pub(crate) fn frame_version(st: &State, c: usize) -> Option<queue::Version> {
    let id = st.version_of(c)?;
    Some(queue::Version {
        id: id.to_string(),
        name: st.version_name(c).unwrap_or_default(),
    })
}

/// The status line for one file written: its name, how long, a rename
/// ("was there already: ...") or a write over, and what the edit went
/// without.
pub(crate) fn exported_line(
    path: &Path,
    seconds: f64,
    note: Option<&str>,
    left_out: &[String],
) -> String {
    let mut said = match note {
        Some(note) => tr!(" ({note})", note = note),
        None => String::new(),
    };
    let parts = crate::ai::parts_left_out(left_out);
    let missing = left_out.len() - parts.0 - parts.1;
    if missing > 0 {
        said.push_str(&tr!(", without {what}", what = left_out_words(missing)));
    }
    said.push_str(&crate::ai::parts_words(false, parts));
    tr!(
        "exported {name} in {seconds} s{said}",
        name = file_name(path),
        seconds = format!("{seconds:.2}"),
        said = said
    )
}

/// "one thing the edit names that ...", "2 things": what a status line
/// says of an export's left-out items, the log having the list.
pub(crate) fn left_out_words(n: usize) -> String {
    tr!(
        "one thing the edit names that this machine has not got (see the log)"
            | "{n} things the edit names that this machine has not got (see the log)" % n
    )
}

/// Whether `set` is the one the window is exporting, rather than one
/// it has already let go of.
fn exporting(st: &State, set: &Arc<queue::Set>) -> bool {
    st.work
        .exporting
        .as_ref()
        .is_some_and(|s| Arc::ptr_eq(s, set))
}

/// Each frame of a set as [`queue::named_as`] takes it: its file and
/// the name of its version, none for the file's own.
fn set_sources(frames: &SetFrames) -> Vec<(PathBuf, Option<String>)> {
    frames
        .iter()
        .map(|f| (f.0.clone(), f.4.as_ref().map(|v| v.name.clone())))
        .collect()
}

#[cfg(test)]
thread_local! {
    /// How many files [`shot_of`] has read for naming.
    pub(crate) static SHOTS_READ: RefCell<usize> = const { RefCell::new(0) };
}

thread_local! {
    /// The [`export_name::Shot`] of each file asked for since the
    /// sheet opened or the last export started: the sheet's line asks
    /// at every keystroke, and the set again as it starts.
    static SHOTS: RefCell<HashMap<(PathBuf, bool), export_name::Shot>> = RefCell::new(HashMap::new());
}

/// Forget the files' shots: the sheet opened, or a set has its names.
pub(crate) fn forget_shots() {
    SHOTS.with(|s| s.borrow_mut().clear());
}

/// Whether a frame the sheet would export has an Output sharpen that
/// acts, which the export then sharpens by in place of the sheet's
/// Sharpen (`Settings::for_edit`): the chosen set's, or the frame on
/// screen's, the panel's edit for it. A frame whose sidecar is not
/// read yet counts as none.
fn any_output_sharpens(st: &State, app: &App) -> bool {
    let mut frames = crate::panel::browser::chosen_frames(st);
    if frames.is_empty() {
        frames.extend(st.current);
    }
    frames.into_iter().any(|c| {
        if Some(c) == st.current && st.culling.cull.is_none() {
            read_edit(app, &st.develop.edit, st.develop.target).output_sharpens()
        } else {
            st.line(c).is_some_and(|l| l.current().output_sharpens())
        }
    })
}

/// What `{date}` and `{camera}` fill from for `source`, file `file` of
/// the list when it is one: the index's row when it has one, which
/// asks nothing of the disk unless milliseconds are needed, else the
/// file's metadata read from the pieces of it it is in.
fn shot_of(
    st: &State,
    file: Option<usize>,
    source: &Path,
    milliseconds: bool,
) -> export_name::Shot {
    let key = (source.to_path_buf(), milliseconds);
    if let Some(shot) = SHOTS.with(|s| s.borrow().get(&key).cloned()) {
        return shot;
    }
    let row = file
        .and_then(|f| st.views.index_ids.get(f).copied().flatten())
        .and_then(|id| st.views.index_reader.as_ref()?.by_id(id).ok().flatten());
    let shot = match (row, milliseconds) {
        (Some(row), false) => export_name::Shot {
            taken: row.exif.taken,
            milliseconds: None,
            camera: row.exif.camera,
        },
        (row, milliseconds) => {
            #[cfg(test)]
            SHOTS_READ.with(|n| *n.borrow_mut() += 1);
            let read = export_name::read_shot(source);
            match row {
                // An offline frame's file will not read, so the read
                // has no capture time; its index row still holds the
                // real one, and only the milliseconds are unknown.
                Some(row) if milliseconds && read.taken.is_none() => export_name::Shot {
                    taken: row.exif.taken,
                    milliseconds: None,
                    camera: row.exif.camera,
                },
                _ => read,
            }
        }
    };
    SHOTS.with(|s| s.borrow_mut().insert(key, shot.clone()));
    shot
}

/// What the Name `pattern` needs of each of `sources`, in order: its
/// shot when the pattern [`export_name::wants_shot`], its capture
/// time's shift when it [`export_name::wants_date`], its title when
/// it [`export_name::wants_title`], and its folder when it
/// [`export_name::wants_folder`]. Nothing is looked up for a pattern
/// without a date token, `{camera}`, `{title}`, or `{folder}`.
fn name_frames(st: &State, sources: &[&Path], pattern: &str) -> Vec<export_name::Frame> {
    let (shots, date) = (
        export_name::wants_shot(pattern),
        export_name::wants_date(pattern),
    );
    let titles = export_name::wants_title(pattern);
    let folders = export_name::wants_folder(pattern);
    let files: HashMap<&Path, usize> = if shots {
        st.files
            .iter()
            .enumerate()
            .map(|(i, f)| (f.as_path(), i))
            .collect()
    } else {
        HashMap::new()
    };
    sources
        .iter()
        .map(|&source| {
            let file = files.get(source).copied();
            let shot = shots.then(|| shot_of(st, file, source, pattern.contains("{ms}")));
            let shift = match file {
                Some(f) if date => st.sidecars[f].meta.time_shift,
                _ if date => time_shift_of(st, source),
                _ => 0,
            };
            let title = if titles {
                frame_sidecar(st, source).meta.title.clone()
            } else {
                String::new()
            };
            let folder = if folders {
                shown_folder(st, source)
            } else {
                String::new()
            };
            export_name::Frame {
                source: source.to_path_buf(),
                shot,
                shift,
                title,
                folder,
            }
        })
        .collect()
}

/// What `{folder}` is for `source` ([`export_name::folder_of`]): its
/// folder as the read that listed it made it canonical, or as it is
/// when none has, since the disk is not asked on the window's thread.
fn shown_folder(st: &State, source: &Path) -> String {
    let library = &st.views.library;
    let dir = source.parent().unwrap_or(Path::new(""));
    let dir = library.canonical.get(dir).map_or(dir, PathBuf::as_path);
    export_name::folder_of(&library.roots, dir)
}

/// The stem each frame of a set is written under, from the sheet's
/// Name `pattern`. One that names a frame no file is said in the log,
/// and the frame is named as its file.
pub(crate) fn set_stems(st: &State, frames: &SetFrames, pattern: &str) -> Vec<String> {
    let sources: Vec<&Path> = frames.iter().map(|f| f.0.as_path()).collect();
    let (stems, problem) = export_name::stems(pattern, &name_frames(st, &sources, pattern));
    forget_shots();
    if let Some(problem) = problem {
        tracing::warn!("{problem}");
    }
    stems
}

/// Send `frames` to the worker as a set, into `folder`, or with none
/// into `sub` under each file's folder or beside each file, each under
/// its stem of `stems` ([`set_stems`]), and hold the set to cancel it.
/// The set started, or none when there was nothing to send.
pub(crate) fn start_set(
    st: &mut State,
    app: &App,
    set: Pending,
    on_exists: export::OnExists,
) -> Option<Arc<queue::Set>> {
    start_set_answered(st, app, set, on_exists, Vec::new(), Vec::new())
}

/// [`queue::ours`] of the frame of `source` and `version` for `out`.
fn frame_ours(
    st: &State,
    source: &Path,
    version: Option<&queue::Version>,
    out: &Path,
) -> Option<queue::Ours> {
    let version = version.map(|v| v.id.as_str());
    queue::ours(&frame_sidecar(st, source), version, out)
}

/// What [`queue::named_as`] asks of the frame of `source` and `version`.
fn known<'a>(
    st: &'a State,
    source: &Path,
    version: Option<&queue::Version>,
) -> Option<queue::Known<'a>> {
    Some(queue::Known {
        sidecar: frame_sidecar(st, source),
        version: version.map(|v| v.id.clone()),
        read: reads_position(st, source),
    })
}

/// [`start_set`], the files `beside` names written beside what is
/// there ([`queue::Set::beside`]) and those `over` names over it
/// ([`queue::Set::over`]).
fn start_set_answered(
    st: &mut State,
    app: &App,
    set: Pending,
    on_exists: export::OnExists,
    beside: Vec<PathBuf>,
    over: Vec<PathBuf>,
) -> Option<Arc<queue::Set>> {
    let Pending {
        frames,
        folder,
        sub,
        settings,
        preset,
        stems,
    } = set;
    // The settings' author and copyright as they stand now, whichever
    // sheet, preset, or queue entry the set was asked from.
    let settings = export::Settings {
        rights: st.window.rights(),
        ..settings
    };
    st.work.export_choosing = false;
    // Nothing to write would never be said done: the spinner would run
    // and a batch run would wait for ever.
    if frames.is_empty() {
        app.set_status(tr!("nothing to export").into());
        if st.window.batch {
            st.launch.failed = true;
            let _ = slint::quit_event_loop();
        }
        return None;
    }
    let outs = queue::named_as(
        &set_sources(&frames),
        &stems,
        folder.as_deref(),
        sub.as_deref(),
        &settings,
        on_exists,
        &|i| known(st, &frames[i].0, frames[i].4.as_ref()),
    );
    let frames: Vec<queue::Frame> = frames
        .into_iter()
        .zip(outs)
        .map(
            |((source, edit, turn, seed_blend, version), (out, moved_from))| {
                // Read once: a frame the window never read is read
                // from disk here.
                let sidecar = frame_sidecar(st, &source);
                let (ours, ours_beside) = queue::claims(
                    &sidecar,
                    version.as_ref().map(|v| v.id.as_str()),
                    &out,
                    moved_from.as_deref(),
                    on_exists,
                );
                queue::Frame {
                    time_shift: match st.file_by_path(&source) {
                        Some(f) => st.sidecars[f].meta.time_shift,
                        None => sidecar.meta.time_shift,
                    },
                    said: Box::new(greycard_render::export::said_of(&sidecar.meta)),
                    read_position: reads_position(st, &source),
                    source,
                    edit,
                    version,
                    turn,
                    seed_blend,
                    ours,
                    ours_beside,
                    out,
                    moved_from,
                }
            },
        )
        .collect();
    let set = Arc::new(
        queue::Set::new(frames.len(), folder, settings, on_exists)
            .with_preset(preset)
            .with_sub(sub)
            .with_beside(beside)
            .with_over(over),
    );
    tracing::info!(
        "exporting {} {}: {}",
        queue::frames(frames.len()),
        set.place(),
        set.settings.describe()
    );
    // The set's progress is the job card's (`export-line`), the one
    // place it is shown in every view; what the status line said on
    // the way here ("exporting to FOLDER...") is done with.
    way_done(st, app);
    app.set_export_ended(false);
    // A queue's batch: its run began the count (`export_queue::run`).
    if st.work.queue_run.is_none() {
        crate::panel::export_reveal::begun(st, app);
    }
    app.set_export_line(
        tr!("exporting {n} frame..." | "exporting {n} frames..." % frames.len()).into(),
    );
    app.set_export_fraction(0.0);
    app.set_export_running(true);
    app.set_export_stopping(false);
    st.work.exporting = Some(set.clone());
    st.work.jobs.start(
        crate::jobs::export_name(&set),
        frames.len(),
        crate::jobs::Of::Export(set.clone()),
    );
    st.work.jobs.show(app);
    st.work.export_held.extend(
        frames
            .iter()
            .enumerate()
            .map(|(i, f)| (set.clone(), i, f.edit.clone())),
    );
    WORKER.with(|w| {
        if let Some(w) = &*w.borrow() {
            w.send(Job::ExportSet {
                set: set.clone(),
                frames,
            });
        }
    });
    Some(set)
}

/// What `start_set` takes, but the policy: a set held while the
/// overwrite sheet asks about the files it would write over, whose
/// answer is the policy.
pub(crate) struct Pending {
    pub(crate) frames: SetFrames,
    pub(crate) folder: Option<PathBuf>,
    pub(crate) sub: Option<PathBuf>,
    pub(crate) settings: export::Settings,
    pub(crate) preset: Option<String>,
    pub(crate) stems: Vec<String>,
}

/// `start_set`, unless the policy is Overwrite and some of the files
/// the set would write are there, or the policy is OverwriteIfChanged
/// and some of those are not the frame's own, as its records of the
/// file's name say it wrote it ([`queue::ours`]): then the overwrite
/// sheet names every one of them and the set waits for its answer. A
/// file the record says is ours is hashed on the worker before it is
/// passed over or written over, and one that hashes otherwise is
/// written beside ([`queue::resolve`]): nobody's file is written over
/// unasked. Only an export the editor names the files of comes here; a
/// file the desktop's chooser named was confirmed in the chooser. The
/// set's stems are named once, so the question and the set take the
/// same names.
fn start_or_ask(st: &mut State, app: &App, set: Pending, on_exists: export::OnExists) {
    if matches!(
        on_exists,
        export::OnExists::Overwrite | export::OnExists::OverwriteIfChanged
    ) {
        let outs = queue::named_as(
            &set_sources(&set.frames),
            &set.stems,
            set.folder.as_deref(),
            set.sub.as_deref(),
            &set.settings,
            on_exists,
            &|i| known(st, &set.frames[i].0, set.frames[i].4.as_ref()),
        );
        let there: Vec<PathBuf> = set
            .frames
            .iter()
            .zip(outs)
            .filter_map(|((source, _, _, _, version), (path, _))| {
                let ours = || {
                    on_exists == export::OnExists::OverwriteIfChanged
                        && frame_ours(st, source, version.as_ref(), &path).is_some()
                };
                (path.exists() && !ours()).then_some(path)
            })
            .collect();
        if !there.is_empty() {
            let title = match there.as_slice() {
                [one] => tr!("{name} is there already", name = file_name(one)),
                _ => tr!("{n} file is there already" | "{n} files are there already" % there.len()),
            };
            let files: Vec<slint::SharedString> = there
                .iter()
                .map(|p| p.display().to_string().into())
                .collect();
            app.set_overwrite_title(title.as_str().into());
            app.set_overwrite_files(ModelRc::new(VecModel::from(files)));
            app.set_export_open(false);
            app.set_overwrite_open(true);
            say_on_the_way(st, app, tr!("{title}: overwrite?", title = title));
            // One question at a time: another Export waits for this.
            st.work.export_choosing = true;
            st.work.export_pending = Some(set);
            st.work.export_pending_policy = on_exists;
            st.work.export_pending_there = there;
            return;
        }
    }
    if let Some(name) = &set.preset {
        remember_recent_preset(st, name);
    }
    start_set(st, app, set, on_exists);
}

/// The overwrite sheet's answer: 0 no, 1 keep both, 2 overwrite (under
/// the policy that opened the sheet). Keep both under Overwrite puts the
/// set under Increment: every file there was named, and one put there
/// since goes beside too. Under Overwrite if changed only the files the
/// sheet named go beside; the rest are the frames' own, and keep the
/// policy, so one stranger among a set does not double the set.
/// Overwrite likewise goes over only the files the sheet named: one put
/// there since is written beside.
fn overwrite_answered(st: &mut State, app: &App, answer: i32) {
    app.set_overwrite_open(false);
    let there = std::mem::take(&mut st.work.export_pending_there);
    let Some(p) = st.work.export_pending.take() else {
        return;
    };
    let policy = st.work.export_pending_policy;
    let (on_exists, beside, over) = match answer {
        1 if policy == export::OnExists::OverwriteIfChanged => (policy, there, Vec::new()),
        1 => (export::OnExists::Increment, Vec::new(), Vec::new()),
        2 => (policy, Vec::new(), there),
        _ => {
            st.work.export_choosing = false;
            crate::panel::plate::say_done(st, app, tr!("export canceled"));
            return;
        }
    };
    if let Some(name) = &p.preset {
        remember_recent_preset(st, name);
    }
    start_set_answered(st, app, p, on_exists, beside, over);
}

/// The Subfolder field as the export reads it: the line under the
/// field says where the files go, or why they won't.
fn wire_subfolder(app: &App) {
    app.on_export_subfolder_name(|typed| Sheet::subfolder_shown(&typed).0.into());
    app.on_export_subfolder_problem(|typed| Sheet::subfolder_shown(&typed).1.into());
}

/// The folder the sheet's Output folder row shows for `place`, with room
/// for `room` characters: the one Export writes to ([`output_folder`]),
/// cut at the front so its leaf shows. Empty when each frame goes beside
/// its own original, which the row says in words.
pub(crate) fn folder_line(st: &State, place: &str, room: usize) -> String {
    let sheet = Sheet {
        place: place.into(),
        ..Sheet::default()
    };
    output_folder(st, &sheet)
        .map(|f| Sheet::elide_front(&f.display().to_string(), room.max(4)))
        .unwrap_or_default()
}

/// The sheet's line under Name: the file the set's first frame is
/// written as under `pattern`, where `place` and the subfolder `typed`
/// put it, in the format `format` names and under the Metadata
/// `metadata` names. The name asked for, before the policy looks
/// at what is there, but for a camera's file in the frame's own folder,
/// which moves it on whatever the policy. Empty with no frame.
pub(crate) fn name_example(
    st: &State,
    pattern: &str,
    typed: &str,
    place: &str,
    format: &str,
    metadata: &str,
) -> String {
    let chosen = chosen_frames(st);
    let Some(c) = chosen.first().copied().or(st.current) else {
        return String::new();
    };
    let Some(source) = st.path_at(c) else {
        return String::new();
    };
    let frame = name_frames(st, &[source.as_path()], pattern).remove(0);
    // A pattern that names no file: the frame's own name.
    let stems: Vec<String> = export_name::stem(pattern, &frame, 1, chosen.len().max(1))
        .into_iter()
        .collect();
    let sheet = Sheet {
        format: format.into(),
        metadata: metadata.into(),
        subfolder: typed.into(),
        place: place.into(),
        ..Sheet::default()
    };
    let sub = sheet.subfolder().ok().flatten();
    let folder = output_folder(st, &sheet);
    let mut base = match &folder {
        Some(f) => f.clone(),
        None => source.parent().unwrap_or(Path::new("")).to_path_buf(),
    };
    base.extend(&sub);
    let version = frame_version(st, c);
    queue::named_as(
        &[(source.clone(), version.as_ref().map(|v| v.name.clone()))],
        &stems,
        folder.as_deref(),
        sub.as_deref(),
        &sheet.settings(),
        export::OnExists::Overwrite,
        &|_| known(st, source, version.as_ref()),
    )
    .first()
    .map(|(path, _)| {
        path.strip_prefix(&base)
            .ok()
            .filter(|rel| !rel.as_os_str().is_empty())
            .map(|rel| rel.to_string_lossy().into_owned())
            .unwrap_or_else(|| file_name(path))
    })
    .unwrap_or_default()
}

/// The file [`name_example`] is of, by its name: the set's first
/// frame. Empty with no frame.
pub(crate) fn name_source(st: &State) -> String {
    chosen_frames(st)
        .first()
        .copied()
        .or(st.current)
        .and_then(|c| st.path_at(c))
        .map(|source| file_name(source))
        .unwrap_or_default()
}

#[cfg(test)]
thread_local! {
    /// What the folder chooser answers in a test, in place of asking:
    /// `Some(folder)`, or none (and when nothing is set) a cancel.
    pub(crate) static CHOSEN: RefCell<Option<Option<PathBuf>>> = const { RefCell::new(None) };
    /// The folder the last chooser asked in a test opened on.
    pub(crate) static ASKED: RefCell<Option<PathBuf>> = const { RefCell::new(None) };
}

/// Ask the desktop for the folder exports go to, opening on `start`;
/// `then` has the answer on the window's thread. A test answers at
/// once with [`CHOSEN`].
pub(crate) fn ask_folder(
    app: &App,
    start: PathBuf,
    then: impl FnOnce(&App, anyhow::Result<Option<PathBuf>>) + Send + 'static,
) {
    #[cfg(test)]
    {
        ASKED.with(|a| *a.borrow_mut() = Some(start));
        let answer = CHOSEN.with(|c| c.borrow_mut().take()).flatten();
        then(app, Ok(answer));
    }
    #[cfg(not(test))]
    {
        let weak = app.as_weak();
        chooser::choose_folder(tr!("Export to a folder"), start, move |chosen| {
            let _ = weak.upgrade_in_event_loop(move |app| then(&app, chosen));
        });
    }
}

/// Why `folder` cannot take an export, none when it can: it is there,
/// it is a folder, and a file can be made in it (one is, and removed
/// at once: the permission bits do not say what a share or a
/// read-only mount allows).
pub(crate) fn folder_problem(folder: &Path) -> Option<String> {
    folder_problem_probing(folder, probe_name)
}

/// The name of the check's file for `attempt`: of this run and this
/// moment.
fn probe_name(attempt: u32) -> String {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    format!(
        ".greycard-write-check-{}-{nanos}-{attempt}",
        std::process::id()
    )
}

/// [`folder_problem`] with the check's file named by `name`. A name
/// taken already (another check's, left by a crash) is passed over for
/// a second, never read as the folder taking files, and never removed.
fn folder_problem_probing(folder: &Path, name: impl Fn(u32) -> String) -> Option<String> {
    let shown = folder.display();
    match std::fs::metadata(folder) {
        Err(_) => return Some(tr!("{folder} is not there", folder = shown)),
        Ok(m) if !m.is_dir() => return Some(tr!("{folder} is not a folder", folder = shown)),
        Ok(_) => {}
    }
    for attempt in 0..2 {
        let probe = folder.join(name(attempt));
        match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&probe)
        {
            Ok(file) => {
                drop(file);
                let _ = std::fs::remove_file(&probe);
                return None;
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(_) => break,
        }
    }
    Some(tr!("{folder} cannot be written to", folder = shown))
}

/// [`folder_problem`] for `folder`, on a thread of its own since the
/// folder may be on a mount that keeps it waiting, and `then` with the
/// answer on the window's thread. A test looks at once.
fn check_folder(
    app: &App,
    folder: PathBuf,
    then: impl FnOnce(&App, Option<String>) + Send + 'static,
) {
    #[cfg(test)]
    {
        let problem = folder_problem(&folder);
        let held = HELD.with(|h| match h.borrow_mut().as_mut() {
            Some(held) => {
                held.push(Box::new(move |app: &App| then(app, problem)));
                None
            }
            None => Some((then, problem)),
        });
        if let Some((then, problem)) = held {
            then(app, problem);
        }
    }
    #[cfg(not(test))]
    {
        let weak = app.as_weak();
        std::thread::spawn(move || {
            let problem = folder_problem(&folder);
            let _ = weak.upgrade_in_event_loop(move |app| then(&app, problem));
        });
    }
}

/// A look at a folder held unanswered in a test: answered by calling it.
#[cfg(test)]
pub(crate) type Held = Box<dyn FnOnce(&App)>;

#[cfg(test)]
thread_local! {
    /// Looks at a folder held unanswered in a test, as a slow mount
    /// holds them, while this is some.
    pub(crate) static HELD: RefCell<Option<Vec<Held>>> = const { RefCell::new(None) };
}

/// The Folder row's Choose button: the chooser, on the folder the row
/// shows. A folder chosen is where exports go from now on, into a
/// typed subfolder there, until the row's Reset. An export whose folder is still being looked at is overtaken: its answer is
/// dropped, and Export is pressed again for the new folder.
fn choose_export_folder(state: &Rc<Shared>, app: &App) {
    let start = {
        let st = state.borrow();
        if st.work.exporting.is_some() || st.work.export_choosing {
            return;
        }
        let Some(raw) = st.current.and_then(|c| st.path_at(c)) else {
            return;
        };
        sheet_folder(&st, raw)
    };
    // An export still waiting on its look is not started: said with
    // the chooser's answer, since the status line shows that last.
    let overtaken = {
        let mut st = state.borrow_mut();
        st.work.export_checks += 1;
        st.work.export_choosing = true;
        st.work.export_looking.take()
    };
    say_on_the_way(
        &mut state.borrow_mut(),
        app,
        tr!("choosing the folder exports go to..."),
    );
    ask_folder(app, start, move |app, chosen| {
        let Some(state) = STATE.with(|s| s.borrow().clone()) else {
            return;
        };
        let mut st = state.borrow_mut();
        st.work.export_choosing = false;
        let mut line = match chosen {
            Ok(Some(folder)) => {
                remember_export_last_folder(&mut st, app, &folder);
                app.set_export_place(sheet::IN_FOLDER.into());
                show_edited(app, &st.work.export_presets);
                tr!("exports go to {folder}", folder = folder.display())
            }
            Ok(None) => tr!("the export folder is as it was"),
            Err(e) => {
                tracing::warn!("folder chooser: {e:#}");
                chooser::chooser_failed(&e)
            }
        };
        if let Some(waiting) = overtaken {
            line.push_str(&tr!(
                "; the export waiting on {folder} was not started",
                folder = waiting.display()
            ));
        }
        app.set_status(line.into());
    });
}

pub(crate) fn install(app: &App, state: &Rc<Shared>, worker: &Rc<Worker>) {
    {
        let (state, app_weak) = (state.clone(), app.as_weak());
        app.on_overwrite_answered(move |answer| {
            let Some(app) = app_weak.upgrade() else {
                return;
            };
            overwrite_answered(&mut state.borrow_mut(), &app, answer);
        });
    }
    // Stop a set after the frame in hand.
    {
        let (state, app_weak) = (state.clone(), app.as_weak());
        app.on_export_stop(move || {
            let Some(app) = app_weak.upgrade() else {
                return;
            };
            // A queue's run between its sets, looking for the next
            // one's files: let go of, and the run ends there.
            if state.borrow().work.exporting.is_none() {
                crate::panel::export_queue::stop_look(&mut state.borrow_mut(), &app);
                return;
            }
            let mut st = state.borrow_mut();
            if let Some(set) = st.work.exporting.clone()
                && !set.is_canceled()
            {
                set.cancel();
                // Escape is the window's again while the frame in
                // hand finishes.
                app.set_export_stopping(true);
                app.set_export_line(tr!("stopping the export after the frame in hand...").into());
                if let Some(id) = st.work.jobs.of_set(&set) {
                    st.work.jobs.stopping(id);
                    st.work.jobs.show(&app);
                }
            }
        });
    }
    // A job's row: its Stop is the work's own Stop.
    {
        let (state, app_weak) = (state.clone(), app.as_weak());
        app.on_job_stopped(move |id| {
            let Some(app) = app_weak.upgrade() else {
                return;
            };
            let ours = {
                let st = state.borrow();
                st.work
                    .exporting
                    .as_ref()
                    .is_some_and(|set| st.work.jobs.of_set(set) == Some(id))
            };
            if ours {
                app.invoke_export_stop();
                return;
            }
            let kind = state.borrow().work.jobs.kind(id);
            match kind {
                Some(crate::jobs::Kind::Import) => app.invoke_import_stop(),
                Some(crate::jobs::Kind::Match) => app.invoke_match_cancel(),
                Some(crate::jobs::Kind::Archive) => app.invoke_archive_cancel(),
                Some(crate::jobs::Kind::Merge) => {
                    crate::panel::merge::stop(&mut state.borrow_mut(), &app, id);
                }
                Some(crate::jobs::Kind::Film) => {
                    crate::panel::film_data::stop(&mut state.borrow_mut(), &app);
                }
                Some(crate::jobs::Kind::Previews) => {
                    crate::panel::local_previews::stop(&mut state.borrow_mut(), &app);
                }
                _ => {}
            }
        });
    }
    // A failed job's ×: off the list, which keeps failures until then.
    {
        let (state, app_weak) = (state.clone(), app.as_weak());
        app.on_job_dismissed(move |id| {
            if let Some(app) = app_weak.upgrade() {
                let mut st = state.borrow_mut();
                st.work.jobs.dismiss(id);
                st.work.jobs.show(&app);
            }
        });
    }
    wire_subfolder(app);
    {
        let state = state.clone();
        app.on_export_folder_line(move |place, _turn, room| {
            // Read while the state is lent out (a layout asked for from
            // inside a borrow), it names no place rather than panic, or
            // say the files go beside each original when they do not.
            let Ok(st) = state.try_borrow() else {
                return "\u{2026}".into();
            };
            folder_line(&st, &place, room.max(0) as usize).into()
        });
    }
    {
        let state = state.clone();
        app.on_export_name_example(
            move |pattern, typed, place, format, metadata, _name, _index, _count, _turn| {
                // As the Folder row: nothing while the state is lent out.
                let Ok(st) = state.try_borrow() else {
                    return slint::SharedString::default();
                };
                name_example(&st, &pattern, &typed, &place, &format, &metadata).into()
            },
        );
        app.on_export_name_refused(|pattern| export_name::refused(&pattern));
    }
    {
        let state = state.clone();
        app.on_export_name_source(move |_name, _index, _count| {
            // As the Folder row: nothing while the state is lent out.
            let Ok(st) = state.try_borrow() else {
                return slint::SharedString::default();
            };
            name_source(&st).into()
        });
    }
    {
        let (state, app_weak) = (state.clone(), app.as_weak());
        app.on_export_sheet_opened(move || {
            forget_shots();
            let Some(app) = app_weak.upgrade() else {
                return;
            };
            let Ok(st) = state.try_borrow() else {
                return;
            };
            app.set_export_output_sharpened(any_output_sharpens(&st, &app));
        });
    }
    {
        let (state, app_weak) = (state.clone(), app.as_weak());
        app.on_export_folder_choose(move || {
            if let Some(app) = app_weak.upgrade() {
                choose_export_folder(&state, &app);
            }
        });
    }
    // The sheet's typed size, read the way the export reads it.
    app.on_custom_edge(|text| export::parse_edge(&text).map_or(0, |n| n as i32));
    // Any choice on the sheet: is it still the preset?
    {
        let (state, app_weak) = (state.clone(), app.as_weak());
        app.on_export_sheet_changed(move || {
            if let Some(app) = app_weak.upgrade() {
                show_embed(&app);
                show_edited(&app, &state.borrow().work.export_presets);
            }
        });
    }
    // A preset chosen fills the sheet; None leaves it as it is.
    {
        let (state, app_weak) = (state.clone(), app.as_weak());
        app.on_export_preset_chosen(move |name| {
            let Some(app) = app_weak.upgrade() else {
                return;
            };
            let st = state.borrow();
            if let Some(p) = sheet::find(&st.work.export_presets, &name) {
                show_sheet(&app, &p.sheet);
                // A profile file the preset names is on show with it.
                crate::panel::export_profiles::show(&st, &app);
                app.set_status(tr!("export preset {name}", name = p.name).into());
            }
            show_presets_picker(&app, &st.work.export_presets, Some(&name));
            keep_presets(&st, &app);
        });
    }
    // Save as: the sheet under a name, over one of that name.
    {
        let (state, app_weak) = (state.clone(), app.as_weak());
        app.on_export_preset_saved(move |name| {
            let Some(app) = app_weak.upgrade() else {
                return;
            };
            let name = name.trim();
            if name.is_empty() || sheet::reserved(name) {
                app.set_status(
                    tr!(
                        "{none} is the picker's; choose another name",
                        none = crate::i18n::text(NO_PRESET)
                    )
                    .into(),
                );
                return;
            }
            let mut st = state.borrow_mut();
            let current = read_sheet(&app);
            if sheet::save_as(&mut st.work.export_presets, name, &current) {
                show_presets_picker(&app, &st.work.export_presets, Some(name));
                keep_presets(&st, &app);
                let said = tr!("export preset {name} saved", name = name);
                crate::panel::plate::say_done(&mut st, &app, said);
            }
        });
    }
    // Whether Save as would replace one: the button says so.
    {
        let state = state.clone();
        app.on_export_preset_exists(move |name| {
            sheet::exists(&state.borrow().work.export_presets, &name)
        });
    }
    // Delete the preset chosen; the sheet keeps its choices.
    {
        let (state, app_weak) = (state.clone(), app.as_weak());
        app.on_export_preset_deleted(move || {
            let Some(app) = app_weak.upgrade() else {
                return;
            };
            let Some(name) = chosen_preset(&app) else {
                return;
            };
            let mut st = state.borrow_mut();
            if sheet::delete(&mut st.work.export_presets, &name) {
                show_presets_picker(&app, &st.work.export_presets, None);
                keep_presets(&st, &app);
                let said = tr!("export preset {name} deleted", name = name);
                crate::panel::plate::say_done(&mut st, &app, said);
            }
        });
    }
    // The watermark's PNG, from the desktop's chooser.
    {
        let app_weak = app.as_weak();
        app.on_export_mark_choose(move || {
            let Some(app) = app_weak.upgrade() else {
                return;
            };
            let current = app.get_export_mark_image().to_string();
            let start = Path::new(&current)
                .parent()
                .filter(|p| p.is_dir())
                .map(Path::to_path_buf)
                .or_else(dirs::picture_dir)
                .or_else(dirs::home_dir)
                .unwrap_or_else(|| PathBuf::from("/"));
            let weak = app.as_weak();
            chooser::choose_open(
                tr!("Watermark"),
                start,
                ("PNG".into(), vec!["*.png".into(), "*.PNG".into()]),
                move |chosen| {
                    let _ = weak.upgrade_in_event_loop(move |app| match chosen {
                        Ok(Some(path)) => {
                            app.set_export_mark_image(path.to_string_lossy().as_ref().into());
                            app.set_export_mark_image_name(file_name(&path).into());
                        }
                        Ok(None) => {}
                        Err(e) => {
                            tracing::warn!("file chooser: {e:#}");
                            app.set_status(chooser::chooser_failed(&e).into());
                        }
                    });
                },
            );
        });
    }
    // Ctrl+E's question: the sheet's choices sent before, or the
    // sheet first.
    {
        let state = state.clone();
        app.on_export_remembered(move || state.try_borrow().is_ok_and(|st| exported_before(&st)));
    }
    // Export the current file under the panel's edit, beside it.
    {
        let (state, worker, app_weak) = (state.clone(), worker.clone(), app.as_weak());
        app.on_export(move || {
            let Some(app) = app_weak.upgrade() else {
                return;
            };
            // A request for the set's sidecars, and the export over
            // exactly those frames once they are in, from the frame on
            // screen at the press, whatever is on screen by then.
            let (pressed, paths) = {
                let st = state.borrow();
                let Some(c) = st.current else {
                    return;
                };
                let paths: Vec<crate::versions::Key> = chosen_frames(&st)
                    .into_iter()
                    .filter_map(|c| st.key_of(c))
                    .collect();
                let Some(pressed) = st.key_of(c) else {
                    return;
                };
                (pressed, paths)
            };
            crate::rows::request(
                &state,
                &app,
                &worker,
                paths,
                crate::rows::Scope::Line,
                crate::rows::Request::Export,
                Box::new(move |state, app, _, at| {
                    let frames: Vec<usize> = at.into_iter().flatten().collect();
                    export_frames(state, app, &pressed, &frames);
                }),
            );
        });
    }
}

/// The export pressed on `pressed`, the set's sidecars in hand: that
/// frame under the panel's edit, and `frames` as the set, into the
/// sheet's folder. A pressed frame no longer on screen when the
/// sidecars came in (the user moved on while they were read) is
/// exported under its own sidecar's edit, never the panel's.
fn export_frames(state: &Rc<Shared>, app: &App, pressed: &crate::versions::Key, frames: &[usize]) {
    export_frames_with(state, app, pressed, frames, With::Dialog);
}

/// Export settings and optional preset name for a menu-triggered export.
pub(crate) struct MenuSheet {
    pub(crate) sheet: Sheet,
    pub(crate) preset: Option<String>,
}

/// Settings source for an export run.
pub(crate) enum With {
    /// Read live fields, active preset, and folder from the Export dialog.
    Dialog,
    /// Use an explicit `MenuSheet` from the top bar's Export menu without
    /// reading or modifying the Export dialog's fields. `folder` is the chosen
    /// destination, or `None` when the sheet goes beside each original.
    Menu {
        menu: Box<MenuSheet>,
        folder: Option<PathBuf>,
    },
}

/// Validate `sheet` before exporting: checks watermark text, ICC profile file,
/// and subfolder path. Returns `None` if valid.
pub(crate) fn sheet_problem(sheet: &Sheet) -> Option<String> {
    let settings = sheet.settings();
    if let Some(Err(e)) = settings.watermark.as_ref().map(|m| m.check()) {
        return Some(format!("{e:#}"));
    }
    if let Err(e) = settings.space.check() {
        tracing::warn!("{e:#}");
        return Some(format!("{e:#}"));
    }
    sheet.subfolder().err()
}

/// Abort an invalid export and report `why` on the status bar. The
/// dialog's own export opens the dialog so the user can fix it; a menu
/// export leaves the dialog shut and its fields as they were, so its
/// unsaved settings, and what Ctrl+E sends next, are never the menu's.
pub(crate) fn refuse(app: &App, menu: bool, why: &str) {
    app.set_status(tr!("not exported: {why}", why = why).into());
    if !menu {
        app.set_export_open(true);
    }
}

/// Record `name` at the front of `export_recent_presets` in the settings file.
fn remember_recent_preset(st: &State, name: &str) {
    let Some(path) = &st.window.settings_file else {
        return;
    };
    settings::Settings::change_at(path, |s| {
        crate::export_menu::used(&mut s.export_recent_presets, name);
    });
}

/// Run [`export_frames`] using explicit settings (`With::Dialog` or `With::Menu`).
pub(crate) fn export_frames_with(
    state: &Rc<Shared>,
    app: &App,
    pressed: &crate::versions::Key,
    frames: &[usize],
    with: With,
) {
    {
        let st = state.borrow();
        // One set at a time, and one folder asked about for it: a
        // second would start a set the first could not be told from.
        if st.work.exporting.is_some() || st.work.export_choosing {
            return;
        }
    }
    let Some((_, _, frames, _)) = pressed_frames(state, app, pressed, frames) else {
        return;
    };
    export_gathered(state, app, frames, with);
}

/// The frames of a set, each as `set_frames` gives it: the file, the
/// edit, the turn, the seed, and the version it is of (none for the
/// file's own).
pub(crate) type SetFrames = Vec<(PathBuf, Edit, u8, bool, Option<queue::Version>)>;

/// What an export pressed on `pressed` takes, the set's sidecars in
/// hand: the pressed frame's file and edit, the frames of the set with
/// theirs, and whether the pressed frame is the one on screen. The
/// panel's edit is made a state first when it is. None when there is
/// nothing to take, the reason on the status line.
pub(crate) fn pressed_frames(
    state: &Rc<Shared>,
    app: &App,
    pressed: &crate::versions::Key,
    frames: &[usize],
) -> Option<(PathBuf, Edit, SetFrames, bool)> {
    let refused =
        // The frame on screen with a panel that is not its own (its
        // root offline, its sidecar not read): nothing to export, and
        // the worker's open picture is another frame's.
        tr!("nothing is exported");
    pressed_frames_as(state, app, pressed, frames, &refused)
}

/// [`pressed_frames`] for what is not an export (a raw handed to an
/// app): a refusal ends in `refused`, what became of the frame.
pub(crate) fn pressed_frames_as(
    state: &Rc<Shared>,
    app: &App,
    pressed: &crate::versions::Key,
    frames: &[usize],
    refused: &str,
) -> Option<(PathBuf, Edit, SetFrames, bool)> {
    {
        let mut st = state.borrow_mut();
        // The export queue's view exports by its own run: a frame of it
        // pressed again would go out under its sidecar's edit, or its
        // queued one, and neither is what was asked of the view.
        if crate::panel::queue_view::refused(&st, "an export") {
            return None;
        }
        // Gone from the list: the request says so.
        let p = st.find_cell(pressed)?;
        // On screen is the panel's frame: never in culling, where an
        // export asked for before the mode can land (its request
        // queued behind a read) with the panel no frame's, and the
        // frame takes its sidecar's edit as any other does.
        let on_screen = st.current == Some(p) && st.culling.cull.is_none();
        // The frame on screen with a panel that is not its own (its
        // root offline, its sidecar not read): nothing to export, and
        // the worker's open picture is another frame's.
        if on_screen && let Some(why) = crate::rows::refused(&st, p, refused) {
            app.set_status(why.into());
            return None;
        }
        // A frame whose masks wait on its shape (§724) is not exported,
        // and the set is not exported in its place.
        let waits = |st: &mut State| {
            crate::panel::browser::waits_on_shape(st, app, p, "it was not exported")
        };
        let edit = if on_screen {
            if waits(&mut st) {
                return None;
            }
            let edit = read_edit(app, &st.develop.edit, st.develop.target);
            // What the panel holds is a state first, as for an
            // undo or a snapshot: the export is recorded on the
            // state it was written from once it is done, and a
            // panel that moved on meanwhile would otherwise have
            // saved over it before it ever was one.
            crate::panel::edit::save_edit(&mut st, edit.clone());
            show_history(&st, app);
            edit
        } else {
            if !crate::rows::load_frame(&mut st, app, p) || waits(&mut st) {
                return None;
            }
            st.line(p)?.ready()?.clone()
        };
        let mut frames = set_frames_of(&mut st, app, frames);
        // One frame is the pressed one, as on screen it would be.
        if !on_screen && frames.len() <= 1 {
            let file = st.file_of(p);
            frames = vec![(
                st.files[file].clone(),
                edit.clone(),
                st.sidecars[file].turn,
                crate::rows::wants_seed(&st, p),
                frame_version(&st, p),
            )];
        }
        Some((st.path_of(p).clone(), edit, frames, on_screen))
    }
}

/// The export of what [`pressed_frames`] took, as a set whatever its
/// size, with no dialog: beside each original, or into the folder the
/// sheet's Output folder row shows or the menu's chooser gave, and into
/// the sheet's subfolder there, each frame under its own name.
fn export_gathered(state: &Rc<Shared>, app: &App, frames: SetFrames, with: With) {
    let (menu, chosen) = match with {
        With::Dialog => (None, None),
        With::Menu { menu, folder } => (Some(menu), folder),
    };
    let read;
    let (sheet, preset) = match &menu {
        Some(menu) => (&menu.sheet, menu.preset.clone()),
        None => {
            read = read_sheet(app);
            (&read, preset_in_use(app))
        }
    };
    if let Some(why) = sheet_problem(sheet) {
        refuse(app, menu.is_some(), &why);
        return;
    }
    let settings = sheet.settings();
    let on_exists = sheet.on_exists();
    let sub = sheet.subfolder().ok().flatten();
    let name = sheet.name.clone();
    // Only dialog exports enable Ctrl+E ("Export with the last settings").
    if menu.is_none() {
        remember_exported(&state.borrow());
    }
    // The editor names every file, so the sheet's policy holds for
    // each, the frame on screen as much as a set.
    let picked = chosen.is_some();
    let to = chosen.or_else(|| output_folder(&state.borrow(), sheet));
    let Some(folder) = to else {
        let mut st = state.borrow_mut();
        let stems = set_stems(&st, &frames, &name);
        let set = Pending {
            frames,
            folder: None,
            sub,
            settings,
            preset,
            stems,
        };
        start_or_ask(&mut st, app, set, on_exists);
        return;
    };
    // Into the folder the Folder row shows, with no dialog, once it
    // is known to take files: one that is gone or will not take them
    // is said, and the chooser asked instead, so the files never go
    // anywhere the row did not name. The look holds nothing up: a
    // later Export or a Choose overtakes it, and its answer is dropped.
    // A folder the menu's chooser gave is the last folder once it is
    // known to take files, never before, so a refused one leaves Ctrl+E
    // and the next chooser where they were.
    // The frames' edits held while the export waits, so a switch
    // flipped back keeps the state its record will need
    // (`Line::record_rested`): by a token the waiting closures own, so
    // the hold goes however they end.
    let hold = Arc::new(());
    let check = {
        let mut st = state.borrow_mut();
        st.work.export_checks += 1;
        st.work.export_looking = Some(folder.clone());
        st.work
            .export_gathered
            .retain(|(w, _)| w.strong_count() > 0);
        st.work
            .export_gathered
            .extend(frames.iter().map(|f| (Arc::downgrade(&hold), f.1.clone())));
        st.work.export_checks
    };
    say_on_the_way(
        &mut state.borrow_mut(),
        app,
        tr!("exporting to {folder}...", folder = folder.display()),
    );
    let go = move |app: &App, folder: PathBuf| {
        // Held until the set is begun, which holds them itself.
        let _hold = hold;
        let Some(state) = STATE.with(|s| s.borrow().clone()) else {
            return;
        };
        let mut st = state.borrow_mut();
        let stems = set_stems(&st, &frames, &name);
        let set = Pending {
            frames,
            folder: Some(folder),
            sub,
            settings,
            preset,
            stems,
        };
        start_or_ask(&mut st, app, set, on_exists);
    };
    check_folder(app, folder.clone(), move |app, problem| {
        let Some(state) = STATE.with(|s| s.borrow().clone()) else {
            return;
        };
        {
            let mut st = state.borrow_mut();
            // Overtaken while the folder was looked at, by a later
            // Export or a Choose, which say so themselves.
            if st.work.export_checks != check {
                tracing::info!("a look at {} answered too late", folder.display());
                return;
            }
            st.work.export_looking = None;
            // Another export under way since: this one is not started.
            if st.work.exporting.is_some() || st.work.export_choosing {
                app.set_status(tr!("not exported: another export is under way").into());
                return;
            }
        }
        let Some(why) = problem else {
            if picked {
                remember_export_last_folder(&mut state.borrow_mut(), app, &folder);
            }
            return go(app, folder);
        };
        tracing::warn!("export folder: {why}");
        // The user just picked this folder in the menu's chooser: say so
        // rather than ask again at once.
        if menu.is_some() {
            refuse(app, true, &why);
            return;
        }
        app.set_status(tr!("{why}: choose another folder", why = why).into());
        state.borrow_mut().work.export_choosing = true;
        ask_folder(app, folder, move |app, chosen| {
            if let Some(state) = STATE.with(|s| s.borrow().clone()) {
                let mut st = state.borrow_mut();
                st.work.export_choosing = false;
                if let Ok(Some(folder)) = &chosen {
                    remember_export_last_folder(&mut st, app, folder);
                }
            }
            match chosen {
                Ok(Some(folder)) => go(app, folder),
                Ok(None) => app.set_status(tr!("not exported: {why}", why = why).into()),
                Err(e) => {
                    tracing::warn!("folder chooser: {e:#}");
                    app.set_status(
                        tr!(
                            "not exported: {why}; {failed}",
                            why = why,
                            failed = chooser::chooser_failed(&e)
                        )
                        .into(),
                    );
                }
            }
        });
    });
}

#[cfg(test)]
mod tests;
