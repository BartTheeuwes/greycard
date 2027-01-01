//! The worker's thread: the loop that takes the queue's jobs in turn.

use super::ahead;
use super::handle::{Holds, holds};
use super::prefetch::{self, Due, Fetched};
use super::shelf::{Decoded, Ends, FileKey, Shelf};
use super::supersede::Superseded;
use super::unified;
use super::*;

/// What came of a set's frame on the worker: what to say of it, or its
/// file to write, and what to say once it is written.
enum Made {
    Done(crate::queue::Done),
    Write {
        unwritten: Box<super::export::Unwritten>,
        /// Where it goes, as the policy had it before the develop.
        resolved: greycard_core::output::Resolved,
        /// When the frame was begun, for the seconds it took.
        start: Instant,
        left_out: Vec<String>,
        /// A run made less than it asks for, for the card's memory
        /// ([`Ai::take_stepped_down`]): the file gets no fingerprint.
        stepped: bool,
    },
}

/// What a develop left out of what its edit asked for, in words for a
/// log line: a learned denoiser or a fill whose model is not in the
/// store, or that could not run. An export writes the picture without
/// them, as the window shows it, and says so. `base` is the base the
/// develop ran on: one kept from an earlier develop reports `Kept`,
/// and the stand-in it may be is said from what it carries.
pub(super) fn left_out_of(outcome: &Outcome, base: Option<&FrameKept>) -> Vec<String> {
    let Outcome::Developed { learned, fills, .. } = outcome else {
        return Vec::new();
    };
    let stood_in = base
        .and_then(|b| b.meta.stood_in.as_ref())
        .map(super::develop::stood_in_report);
    let learned = match (learned, stood_in.as_ref()) {
        (LearnedReport::Kept, Some(stood_in)) => stood_in,
        (report, _) => report,
    };
    left_out_words(learned, base.and_then(|b| b.meta.gave_way.as_ref()), fills)
}

/// [`left_out_of`]'s words for a develop's learned denoiser, the
/// demosaic that gave way, and its fills.
pub(super) fn left_out_words(
    learned: &LearnedReport,
    gave_way: Option<&String>,
    fills: &FillReport,
) -> Vec<String> {
    let mut out = Vec::new();
    match learned {
        LearnedReport::Missing(model) => out.push(format!(
            "the learned denoiser: {} is not downloaded; the engine's denoise instead",
            model.name
        )),
        LearnedReport::Failed(why) => out.push(format!(
            "the learned denoiser failed ({why}); the engine's denoise instead"
        )),
        LearnedReport::Unavailable(why) => out.push(format!("the denoise: {why}; none ran")),
        _ => {}
    }
    if let Some(why) = gave_way {
        out.push(why.clone());
    }
    for (name, model) in &fills.missing {
        out.push(format!(
            "fill {name}: {} is not downloaded; left as it was",
            model.name
        ));
    }
    for name in &fills.no_gpu {
        out.push(format!(
            "fill {name}: the remove needs a GPU; left as it was"
        ));
    }
    for (name, why) in &fills.failed {
        // Neither is a failure of the model's: the reason says it whole.
        out.push(
            if fills.no_memory.contains(name) || fills.cut_short.contains(name) {
                format!("fill {name}: {why}; left as it was")
            } else {
                format!("fill {name}: the fill model failed ({why}); left as it was")
            },
        );
    }
    // The window's develop: an export says its own, naming the stages.
    if let DepthReport::Missing(why) = &fills.depth {
        out.push(format!("the depth map: {why}; without what reads it"));
    }
    out
}

/// A test's store of the models, or nothing outside the tests.
#[cfg(any(test, feature = "testing"))]
type TestStore = Option<greycard_ai::Store>;
#[cfg(not(any(test, feature = "testing")))]
type TestStore = ();

/// Another set of the worker's models: on a test's store where it gave
/// one, else the user's.
fn fresh_ai(store: &TestStore) -> Ai {
    #[cfg(any(test, feature = "testing"))]
    if let Some(s) = store {
        #[cfg_attr(not(test), allow(unused_mut))]
        let mut ai = Ai::for_test_on_disk(s.clone());
        #[cfg(test)]
        remove_by_test(&mut ai);
        return ai;
    }
    let _ = store;
    Ai::new()
}

/// A remove of a test's own, made on the worker's thread
/// ([`super::Worker::remove_by_test`]).
#[cfg(test)]
pub(super) type RemoveByTest = Arc<dyn Fn() -> greycard_ai::remove::Remove + Send + Sync>;

#[cfg(test)]
thread_local! {
    static REMOVE_BY_TEST: std::cell::RefCell<Option<RemoveByTest>> =
        const { std::cell::RefCell::new(None) };
}

/// `ai`'s removals made by the test's remove, if it gave one, on a card
/// with room for them.
#[cfg(test)]
fn remove_by_test(ai: &mut Ai) {
    let Some(make) = REMOVE_BY_TEST.with(|r| r.borrow().clone()) else {
        return;
    };
    ai.fill_by_test = Some(0.25);
    ai.free_memory_by_test = Some(64 << 30);
    ai.set_providers_by_test(vec![
        greycard_ai::Provider::WebGpu,
        greycard_ai::Provider::Cpu,
    ]);
    ai.set_remove_by_test(make());
}

pub(super) fn run(
    queue: Arc<(Mutex<Queue>, Condvar)>,
    deliver: Deliver,
    edited: Arc<crate::edited_pictures::Edited>,
    background: Option<Arc<Background>>,
) {
    use crate::walk::Hold;
    let wake = || {
        if let Some(b) = &background {
            b.pool.wake();
        }
    };
    let set_lenses = |lenses: Option<Arc<greycard_lens::Database>>| {
        if let Some(b) = &background {
            b.reducer.set_lenses(lenses);
        }
    };
    let (lock, cv) = &*queue;
    let mut ai = Ai::new();
    // The thumbnails' reducer's models, on their own threads: what keeps
    // ONNX Runtime's context alive is read across them as well.
    if let Some(b) = &background {
        ai.set_elsewhere(vec![b.reducer.clone() as Arc<dyn crate::ai::Elsewhere>]);
    }
    // A test's store, which every model set the worker makes reads.
    #[cfg(any(test, feature = "testing"))]
    let mut test_store: TestStore = None;
    #[cfg(not(any(test, feature = "testing")))]
    let test_store: TestStore = ();
    match greycard_ai::Store::user() {
        Ok(store) => {
            tracing::info!("model store {}", store.root().display());
            // Before the first develop: a learned denoiser that lost
            // this card on an earlier run is skipped from the start (the
            // read logs it, with the record's path).
            crate::ai::off_card_seam();
            greycard_ai::runtime::read_denoisers_off_card(store.root(), crate::ai::providers);
        }
        Err(e) => tracing::warn!("no model store: {e}"),
    }
    // The database held, and its name as the develop key says it, from
    // the folder it was loaded from: what an export's fingerprint says.
    let (mut lenses, mut lens_name): (Option<Arc<greycard_lens::Database>>, Option<String>) =
        greycard_lens::Store::user()
            .ok()
            .and_then(|s| s.load())
            .map(|(db, dir)| {
                let name = crate::edited_pictures::lens_database_named(&dir);
                (Some(Arc::new(db)), Some(name))
            })
            .unwrap_or_default();
    set_lenses(lenses.clone());
    // The Adobe lens profiles listed ahead, off this thread, so an open
    // lists them from the listing held and never waits on the walk.
    if let Some(dir) = greycard_edit_io::profiles::store_dir() {
        greycard_lens::lcp::look_in(&dir, false, Box::new(|_| {}));
    }
    // The learned models for the masks of frames not open
    // (`Job::MasksFor`), made on the first such frame and dropped when
    // none is waiting, as `set_ai` is for a set's frames.
    let mut masks_ai: Option<Ai> = None;
    // The same for a person picked on one frame and looked for on the
    // others (`Job::PersonOn`), dropped when none is waiting.
    let mut people_ai: Option<Ai> = None;
    #[cfg_attr(not(test), allow(unused_mut))]
    let mut cache = greycard_ai::DenoiseCache::user()
        .inspect_err(|e| tracing::warn!("no denoise cache: {e}"))
        .ok();
    let mut input: Option<Input> = None;
    // The open file's path, for the export's account of its source.
    let mut opened_path: Option<PathBuf> = None;
    // The version of it open, none for the file's own line: the copy a
    // depth map is made for (`DepthFor`).
    let mut opened_version: Option<Arc<str>> = None;
    // The file open before it, whose base the open shelved: no prefetch
    // pushes it off the shelf.
    let mut left_path: Option<PathBuf> = None;
    // The open file with what the file system and its decode said of
    // it as it was opened: what its base is shelved under when another
    // is opened.
    let mut opened_file: Option<FileKey> = None;
    // What the file said about itself, for the export's EXIF.
    let mut metadata: Option<Arc<greycard_core::decode::RawMetadata>> = None;
    // The open file's ends as they hashed before its decode, kept with
    // the decode when the frame is left.
    let mut ends: Option<Ends> = None;
    // The open file's quarter turns, from the job that opened it and
    // from every develop after.
    let mut turn: u8 = 0;
    // What the open frame's walks kept, so a change to a later stage
    // costs only the stages from it.
    let mut base: Option<FrameKept> = None;
    // The bases of the frames left behind, for a return to one to
    // skip its base (`shelf`). Made by the first open, so a worker that
    // never opens a frame (an export's from the command line) has none,
    // reads nothing for it, and says nothing of it.
    let mut shelf: Option<Shelf> = None;
    // The engine's GPU ops, once the window has a device to give.
    let mut gpu: Option<greycard_gpu::Context> = None;
    // The learned models for a set's frames other than the open one,
    // made on the first such frame and dropped with the set: what the
    // open file's own `ai` holds (its masks, its fills) is for it, and
    // a set run past it must not take that away.
    let mut set_ai: Option<Ai> = None;
    // Sets whose frames met a short the card did not recover from: their
    // later frames ask the card once, not three times.
    let mut short_sets = ShortSets::default();
    // Sets whose frames were refused a run for the card, no fallback
    // taking it, or tried again for one: their later frames take a
    // mask's CPU at once and are not tried again. A short a smaller tile
    // handled is neither: no wait was spent on it.
    let mut failed_sets = ShortSets::default();
    // A develop's fills asked for again after a short, once.
    let mut asked_again = false;
    // A part's people were found and the part is not made yet: a
    // person is being picked, and the People model is wanted on the
    // click, whatever the edit says meanwhile.
    let mut picking = false;
    // The viewport's develop as a texture on the device, for the edit's
    // pictures to be read back from; none while a develop runs.
    let mut shown: Option<ShownTexture> = None;
    // The open frame as a held slider's develops keep it, its reduced
    // picture among it, from a drag's first to the develop after it.
    let mut held_frame: Option<FrameKept> = None;
    // A save of the open frame whose develop is still to land.
    let mut pending: Option<Keep> = None;
    // The generation of the last open whose develop landed: the
    // neighbors the window sent with that open are the ones prefetched.
    let mut landed: Option<u64> = None;
    // The file whose open failed last, with what it failed of, until an
    // open succeeds: a develop of that frame is answered with it.
    let mut failed_open: Option<(PathBuf, String)> = None;
    // When the open frame's open landed, or the last of the fills the
    // worker makes after it, if nothing else had touched the editor by
    // then: the frame is only looked at.
    let mut rested: Option<Instant> = None;
    // The longest stage of the last prefetch, which a request sent
    // meanwhile would have waited out.
    let mut longest_stage = prefetch::LongestStage::default();
    // The frame the next step reaches, by its list, and whether it is on
    // a network share.
    let mut far: Option<((u64, PathBuf), bool)> = None;
    // What the log was last told of the prefetch's depth and the
    // walk's direction, said again only when either changes.
    let mut depth_said: Option<(prefetch::Depth, prefetch::Side)> = None;
    // What the reads of the neighbors' sidecars keep: the ones that did
    // not serve, not read again until they change, and what each folder
    // is on.
    let mut peeks = prefetch::Peeks::default();
    // The generation of the last develop delivered, open or not: an ask
    // for the refined masks' picture of another is let go.
    let mut developed: Option<u64> = None;
    // The device was lost this session: the ops are the CPU's for the
    // rest of it, and a device handed over again is not taken.
    let mut gpu_gone = false;
    // A job panicked with wgpu's words for a lost device.
    let mut lost_seen = false;
    // A fill round in hand: the develop to make again on the CPU should
    // the device be lost in it.
    let mut fill_redo: Option<Job> = None;
    // The open frame's develop landed with fills still to make: its
    // edit, turn, and generation, how far its fills have got, and how
    // many are left. A develop asked for gives them up; leaving the
    // editor pauses them.
    let mut fills_due: Option<FillsDue> = None;
    // Whether the log has said they are held, once a leaving.
    let mut held_said = false;
    // How often in a row a fill of theirs was put aside for a develop: it
    // goes on once the editor is quiet, not between two steps of a slider
    // ([`aside_quiet`]).
    let mut asides = 0;
    // The open frame's develop landed sharpened only as far as the
    // window showed it: the whole sharpen is to follow. A develop asked
    // for gives it up, and makes its own.
    let mut whole_due: Option<WholeDue> = None;
    // A test's learned denoiser for the neighbors.
    #[cfg(test)]
    let mut denoises_by_test: Option<Box<dyn DenoisesByTest>> = None;
    // What a test has the open frame's fills let go of the card, where
    // the worker has no device.
    #[cfg(test)]
    let mut fills_release_by_test: Option<FillsReleaseByTest> = None;
    // A test's card's free memory as it set it: what each export frame
    // starts from where a test's release lets go, its walk making the
    // sets again.
    #[cfg(test)]
    let mut free_by_test_at: Option<u64> = None;
    // A test's machine (its memory, its GPU, and its maker), and what its
    // system says it could give.
    #[cfg(test)]
    let mut here_by_test: Option<unified::Here> = None;
    #[cfg(not(test))]
    let here_by_test: Option<unified::Here> = None;
    #[cfg(test)]
    let mut available_by_test: Option<u64> = None;
    #[cfg(not(test))]
    let available_by_test: Option<u64> = None;
    // The editor's leaving was looked at for the remove's sessions
    // since a frame was last shown.
    let mut left_looked = false;
    // The shelf, lent to the open frame's models for a round of fills.
    let mut lent_shelf: Option<Arc<Mutex<Option<Shelf>>>> = None;
    // Where a set's frames are written, the frame after it developed
    // meanwhile; dropped first as the worker goes, its last frame
    // written and said.
    let mut writer = super::writer::Writer::default();
    'jobs: loop {
        let mut device = None;
        let mut built = None;
        // A lost device, found by the ops (a wait that failed, an op's
        // error), by a panic, or by the window's device-lost callback:
        // the context goes, and the develop on screen, a texture on
        // the lost device, is made again on the CPU unless the editor
        // is starting again.
        let told = lock.lock().expect("worker queue").gpu_lost.take();
        if !gpu_gone && (told.is_some() || lost_seen || gpu.as_ref().is_some_and(|c| c.is_lost())) {
            gpu_gone = true;
            let again = told.unwrap_or(true);
            let redo = lose_gpu(&mut gpu, &mut base, &mut shown, again)
                .or_else(|| fill_redo.take().filter(|_| again));
            whole_due = None;
            held_frame = None;
            if let Some(job) = redo {
                lock.lock()
                    .expect("worker queue")
                    .develop
                    .get_or_insert(job);
            }
        }
        lost_seen = false;
        // A fill round that ended, whatever its end, leaves nothing to
        // develop again.
        fill_redo = None;
        let job = {
            let mut q = lock.lock().expect("worker queue");
            let job = loop {
                q.doing = None;
                // The editor is leaving: the engine's GPU context and
                // everything it holds are dropped here, on the thread
                // that made them, before the process goes.
                if q.stopping {
                    // A merge waiting on us is held to what is free.
                    q.merge_asks.clear();
                    // A save still waiting for the editor's quiet
                    // (`keep::due`) is made now, from what is in hand.
                    if let Some(job) = q.keeps.pop_front() {
                        break job;
                    }
                    // A save waiting on the settle: the settle first,
                    // and the save from it, as a session that never
                    // sharpened a part first would have kept.
                    if let Some(due) = whole_due.as_ref().filter(|d| {
                        save_waits(pending.as_ref(), d, base.as_ref(), lenses.as_deref())
                    }) {
                        break Job::Settle {
                            generation: due.generation,
                        };
                    }
                    return;
                }
                // The store first, so a test's other seams sent with it
                // land on the models it makes.
                #[cfg(any(test, feature = "testing"))]
                if let Some(store) = q.models_by_test.take() {
                    ai = Ai::for_test_on_disk(store.clone());
                    test_store = Some(store);
                }
                #[cfg(test)]
                if let Some(d) = q.denoises_by_test.take() {
                    denoises_by_test = Some(d);
                }
                #[cfg(any(test, feature = "testing"))]
                if let Some(v) = q.fill_by_test.take() {
                    ai.fill_by_test = Some(v);
                }
                #[cfg(test)]
                if let Some(make) = q.remove_by_test.take() {
                    REMOVE_BY_TEST.with(|r| *r.borrow_mut() = Some(make));
                    remove_by_test(&mut ai);
                }
                #[cfg(test)]
                if let Some(f) = q.depth_by_test.take() {
                    ai.depth_by_test = Some(f);
                }
                #[cfg(test)]
                {
                    q.release_left_by_test |= ai.holds_card_release();
                    if let Some(r) = q.fills_release_by_test.take() {
                        fills_release_by_test = Some(r);
                    }
                }
                #[cfg(test)]
                if let Some((budget, machine)) = q.shelf_by_test.take() {
                    shelf = Some(match machine {
                        Some(machine) => Shelf::on(budget, machine),
                        None => Shelf::new(budget),
                    });
                }
                #[cfg(test)]
                if let (Some(shelf), Some(let_go)) = (shelf.as_mut(), q.let_go_by_test.take()) {
                    shelf.let_go_by_test(let_go);
                }
                #[cfg(test)]
                if let Some((free, freed)) = q.free_by_test.take() {
                    free_by_test_at = Some(free);
                    ai.free_memory_by_test = Some(free);
                    ai.freed_by_test = freed;
                    ai.set_providers_by_test(vec![
                        greycard_ai::Provider::WebGpu,
                        greycard_ai::Provider::Cpu,
                    ]);
                }
                #[cfg(test)]
                if let Some(v) = q.lama_by_test.take() {
                    ai.fill_by_test = Some(v);
                }
                #[cfg(test)]
                if let Some(held) = q.held_by_test.take() {
                    ai.held_by_test = Some(held);
                }
                #[cfg(test)]
                if let Some(unet) = q.unet_by_test.take() {
                    ai.unet_by_test = Some(unet);
                }
                #[cfg(test)]
                if let Some((load, tiling, at)) = q.denoiser_by_test.take() {
                    ai.denoiser_by_test = Some(load);
                    ai.tiling_by_test = Some(tiling);
                    cache = Some(at);
                }
                #[cfg(test)]
                if let Some(held) = q.others_by_test.take() {
                    for (at, held) in [&mut people_ai, &mut set_ai, &mut masks_ai]
                        .into_iter()
                        .zip(held)
                    {
                        *at = held.then(|| fresh_ai(&test_store));
                    }
                }
                #[cfg(test)]
                if let Some(available) = q.available_by_test.take() {
                    available_by_test = Some(available);
                }
                #[cfg(test)]
                q.rooms_lent_by_test.append(&mut ai.rooms_lent_by_test);
                #[cfg(test)]
                if let Some(here) = q.here_by_test.take() {
                    here_by_test = Some(here);
                    // The models' guards count the same machine.
                    ai.machine_by_test = here.fitted_ram().map(|ram| crate::ai::SharedMachine {
                        ram,
                        available: None,
                        apple: true,
                    });
                    // Offered WebGPU, as the remove wants.
                    ai.set_providers_by_test(vec![
                        greycard_ai::Provider::WebGpu,
                        greycard_ai::Provider::Cpu,
                    ]);
                }
                if let Some(check) = q.remote_check.take() {
                    peeks.set_remote(check);
                }
                // The window's side of the card, lent for the open
                // frame's removals alone: an export waits instead. Set
                // off the lock, since one lent already is taken back
                // first and the window sends to the queue.
                if let Some(card) = q.window_card.take() {
                    drop(q);
                    ai.set_window_card(Some(card));
                    q = lock.lock().expect("worker queue");
                    continue;
                }
                if let Some((db, name)) = q.lenses.take() {
                    lenses = Some(db);
                    lens_name = Some(name);
                    set_lenses(lenses.clone());
                    edited.set_lenses(crate::edited_pictures::lens_database());
                    forget_bases(&mut base, &mut shelf, gpu.as_ref());
                }
                if let Some(d) = q.gpu.take()
                    && !gpu_gone
                {
                    device = Some(d);
                }
                if let Some(ctx) = q.context.take()
                    && !gpu_gone
                {
                    built = Some(ctx);
                }
                for (path, now) in std::mem::take(&mut q.edits_changed) {
                    drop_changed(shelf.as_mut(), &path, now.as_ref(), lenses.as_deref());
                }
                if q.forget_subject {
                    q.forget_subject = false;
                    ai.forget_subject();
                }
                if q.drop_sessions {
                    q.drop_sessions = false;
                    ai.drop_sessions();
                    greycard_ai::remove::let_go_unet();
                }
                for (id, of) in std::mem::take(&mut q.fills_again) {
                    fill_again(&mut ai, id, of.as_deref(), opened_path.as_deref());
                }
                if q.models_arrived {
                    q.models_arrived = false;
                    for (key, shape, model) in ai.retry_fallbacks() {
                        if !q.masks.iter().any(|(k, ..)| *k == key) {
                            q.masks.push_back((key, shape, model, opened_path.clone()));
                        }
                    }
                }
                // A merge short of memory, before the next job takes any:
                // what can be made again let go, off the lock. The
                // sessions stay for a round of fills under way.
                if let Some(ask) = q.merge_asks.pop_front() {
                    q.doing = Some(("a merge's memory", Instant::now()));
                    drop(q);
                    let here = unified::Here::of(here_by_test).or_by(gpu.as_ref());
                    super::merge_memory::answer(
                        ask,
                        super::merge_memory::Held {
                            base: base.as_mut(),
                            shelf: shelf.as_mut(),
                            open: opened_path.as_deref(),
                            models: fills_due
                                .is_none()
                                .then_some((&mut ai, [&mut people_ai, &mut set_ai, &mut masks_ai])),
                            shared: here.fitted_ram().is_some(),
                        },
                    );
                    q = lock.lock().expect("worker queue");
                    continue;
                }
                if q.merges_hold == 0
                    && let Some(shelf) = shelf.as_mut()
                {
                    shelf.hold_no_more();
                }
                // A save's pictures once the editor is quiet, so their
                // read back is not on the card while a slider moves;
                // before anything that would replace the picture they
                // are read from or leave the frame; another frame's at
                // once (`keep::next`).
                let keep_in = match super::keep::next(&q, &edited) {
                    Ok(at) => match q.keeps.remove(at) {
                        Some(job) => break job,
                        None => None,
                    },
                    Err(wait) => wait,
                };
                // A loss told while we waited here is taken up before the
                // develop, not after: planned with the lost device, a
                // switch of the denoiser off would start from the pair
                // the device made, and keep it.
                if q.develop.is_some() && q.gpu_lost.is_some() && !gpu_gone {
                    continue 'jobs;
                }
                if let Some(job) = q.develop.take() {
                    break job;
                }
                if q.people {
                    q.people = false;
                    break Job::People;
                }
                if q.landscape {
                    q.landscape = false;
                    break Job::Landscape;
                }
                if let Some(job) = q.mask_picture.take() {
                    break job;
                }
                // The next leaving says its held fills again.
                if edited.any_open() {
                    held_said = false;
                }
                // The open frame's next fill, before the masks, which a
                // fill landing would ask for again; an export first, which
                // makes its own fills in its one walk. Paused while the
                // editor is left for the grid or the cull, what the remove
                // held for them let go; the frame shown again wakes the
                // queue, and they go on.
                if let Some(due) = &fills_due {
                    if edited.any_open() {
                        if let Some(job) = q.exports.pop_front() {
                            break job;
                        }
                        // One put aside waits for the develops to settle:
                        // a UNet opened between two of a drag's would
                        // hold the next behind it.
                        let quiet = aside_quiet(asides).checked_sub(edited.idle_for());
                        if let Some(left) = quiet.filter(|d| !d.is_zero()) {
                            let left = keep_in.map_or(left, |k| k.min(left));
                            q = cv.wait_timeout(q, left).expect("worker queue").0;
                            continue;
                        }
                        break Job::Fill {
                            generation: due.generation,
                        };
                    }
                    if !held_said {
                        held_said = true;
                        tracing::info!("fills held: no frame is open in the editor");
                    }
                    ai.release_fills();
                    // The card given back off the queue's lock: a
                    // drop and a trim take a few hundred milliseconds,
                    // and every send from the window waits on it.
                    if give_back_due(&ai, [&people_ai, &set_ai, &masks_ai]) {
                        drop(q);
                        give_back(
                            &mut ai,
                            [&mut people_ai, &mut set_ai, &mut masks_ai],
                            false,
                            lock,
                        );
                        q = lock.lock().expect("worker queue");
                        continue;
                    }
                }
                // Past the open frame's next fill: the window's pictures
                // lent for its removals go back, off the lock (the window
                // sends to the queue), before anything else reads the
                // card or the worker waits.
                if ai.window_lent() {
                    drop(q);
                    ai.end_window_loan();
                    q = lock.lock().expect("worker queue");
                    continue;
                }
                // The editor left for the grid or the cull, once a
                // leaving: on unified memory the remove's sessions let go
                // where what they hold leaves the frame's work short;
                // never while an export is under way.
                if edited.any_open() {
                    left_looked = false;
                } else if !left_looked
                    && ai.removes_ran()
                    && set_ai.is_none()
                    && q.exports.is_empty()
                {
                    left_looked = true;
                    let beside = unified::unified_beside(
                        unified::Here::of(here_by_test),
                        opened_path.as_deref(),
                        unified::kept_frame(base.as_ref()),
                        shelf.as_ref(),
                        gpu.as_ref(),
                    );
                    if beside.is_some() {
                        drop(q);
                        let gave = unified::give_back_after_fills(
                            &mut ai,
                            [&mut people_ai, &mut set_ai, &mut masks_ai],
                            beside,
                            crate::ai::Moment::Left(unified::available_now(available_by_test)),
                            lock,
                        );
                        q = lock.lock().expect("worker queue");
                        if gave {
                            continue;
                        }
                    }
                }
                // A new base's masks once the develops have settled.
                settle_due(&mut q, Instant::now());
                if let Some(job) = next_mask(&mut q, opened_path.as_deref()) {
                    break job;
                }
                // The whole sharpen of the develop on screen, behind any
                // develop asked for and the masks (none of which reads
                // the sharpen) and ahead of the rest: the picture at
                // rest is the edit's.
                if let Some(due) = whole_due.as_ref().filter(|d| !d.parked) {
                    break Job::Settle {
                        generation: due.generation,
                    };
                }
                // What the crop leaves empty past the picture's edge, once
                // the picture is the edit's (its fills made, its whole
                // sharpen done) and the editor is quiet: a drag turns the
                // frame through many reaches, and each is a model run.
                let edges_in = if q.edges.is_some() && fills_due.is_none() && whole_due.is_none() {
                    let left = super::keep::QUIET.checked_sub(edited.idle_for());
                    match left.filter(|d| !d.is_zero()) {
                        Some(left) => Some(left),
                        None => break q.edges.take().expect("looked at above"),
                    }
                } else {
                    None
                };
                // A save's pictures and these, whichever is due sooner.
                let keep_in = match (keep_in, edges_in) {
                    (Some(a), Some(b)) => Some(a.min(b)),
                    (a, b) => a.or(b),
                };
                // An export before a person looked for: the export was
                // asked first and is the thing delivered, while a frame
                // the run has not reached yet can still be picked by
                // hand.
                if let Some(job) = q.exports.pop_front() {
                    break job;
                }
                if let Some(job) = q.people_on.pop_front() {
                    break job;
                }
                // Not while a frame is open in the editor: a decode and
                // a model run beside the develop the user waits on.
                if !edited.any_open()
                    && let Some(frame) = q.masks_for.pop_front()
                {
                    break Job::MasksFor(frame);
                }
                if device.is_some() {
                    // Nothing else to do: build the context now, off
                    // the lock, and wait again.
                    break Job::Gpu;
                }
                // Nothing asked for: a neighbor's base onto the shelf,
                // off the lock, and the queue looked at again after.
                // The budget worked out again first, for what the open
                // frame holds now: the device may have come or gone, or
                // its edit kept more, since its open.
                if let (Some(shelf), Some(b)) = (shelf.as_mut(), base.as_ref()) {
                    // Under the edit of its last develop: a section or a
                    // mask turned on since its open keeps more.
                    let edit = b.developed_as.as_ref().map_or(&b.edit, |(e, _)| e);
                    shelf.size_for(
                        crate::memory::pixels(&b.facts),
                        super::shelf::Gpu::of(gpu.as_ref()),
                        super::shelf::Uses::of_frame(edit, &b.facts),
                    );
                }
                // What the remove holds between fills on unified memory,
                // which no base is made into.
                if let Some(shelf) = shelf.as_mut() {
                    shelf.set_beside(
                        ai.held_beside(unified::Here::of(here_by_test).fitted_ram().is_some()),
                    );
                }
                // The learned pair kept while the denoiser is off, only
                // in the room all of the above leaves.
                if let (Some(shelf), Some(b)) = (shelf.as_ref(), base.as_mut()) {
                    let pair = b.kept.rested_pair_bytes();
                    let edit = b.developed_as.as_ref().map_or(&b.edit, |(e, _)| e);
                    if pair > 0
                        && !shelf.has_room_for_rested(
                            pair,
                            crate::memory::pixels(&b.facts),
                            super::shelf::Gpu::of(gpu.as_ref()),
                            super::shelf::Uses::of_frame(edit, &b.facts),
                        )
                    {
                        shelf.let_go_rested(b);
                        tracing::debug!(
                            "the learned pair of a frame with its denoiser off let go: no room \
                             for its {} MB",
                            pair / 1_000_000
                        );
                    }
                }
                let untouched = rested.is_some_and(|at| !edited.touched_after(at));
                let quick = gpu.is_some() && longest_stage.quick();
                // Whether the next frame is on a share, asked once a list
                // and off the lock, then the queue looked at again. Only
                // once the short wait is out, when its prefetch would
                // begin: a job sent right after the landing is not held
                // behind an answer slow to come.
                let idle = edited.idle_for();
                let next = (untouched && quick && q.settling.is_none())
                    .then_some(q.neighbors.as_ref())
                    .flatten()
                    .and_then(|n| Some((n.round, n.next_step()?.to_path_buf())));
                let on_share = far
                    .as_ref()
                    .filter(|(of, _)| Some(of) == next.as_ref())
                    .map(|(_, on_share)| *on_share);
                if let Some(next) = next
                    && on_share.is_none()
                    && idle >= prefetch::AFTER_A_STEP
                {
                    drop(q);
                    let on_share = peeks.far(&next.1);
                    far = Some((next, on_share));
                    q = lock.lock().expect("worker queue");
                    continue;
                }
                let at_rest = ahead::at_rest(
                    [
                        q.settling.is_some(),
                        fills_due.is_some(),
                        whole_due.is_some(),
                    ],
                    [&people_ai, &set_ai, &masks_ai],
                );
                let now = prefetch::Idle {
                    at_rest,
                    landed,
                    open: base.as_ref(),
                    decode: input.as_ref().map_or(0, super::shelf::kept_bytes),
                    waiting: pending.is_some() || keep_in.is_some(),
                    shelf: shelf.as_ref(),
                    idle,
                    untouched,
                    settling: q.settling.is_some(),
                    quick,
                    far: on_share.unwrap_or(false),
                    frame_open: edited.any_open(),
                    device_lost: q.gpu_lost.is_some(),
                };
                // None into what a merge was let have; it wakes us when
                // it is over.
                let due = if q.merges_hold > 0 {
                    Due::Nothing
                } else {
                    prefetch::due(&mut q.neighbors, &mut depth_said, &now)
                };
                prefetch::settle_reservation(&due, &edited, wake);
                match due {
                    Due::Fetch(n) => {
                        let n = *n;
                        // The prefetch and a reduced develop are never
                        // in hand at once: the flag holds the pool's
                        // next one back, and one already begun has the
                        // prefetch wait for it with the flag still up,
                        // a reservation the pool honors, so the
                        // prefetch is next and not behind every reduced
                        // develop still queued.
                        if !prefetch::claim(
                            || edited.set_prefetching(true),
                            || background.as_ref().map_or(0, |b| b.pool.edits_busy()),
                        ) {
                            if let Some(waiting) = q.neighbors.as_mut() {
                                waiting.waiting.push_front(n);
                            }
                            q = cv
                                .wait_timeout(q, prefetch::BEHIND_REDUCED)
                                .expect("worker queue")
                                .0;
                            continue;
                        }
                        let (round, keep) = q
                            .neighbors
                            .as_ref()
                            .map(|w| (w.round, prefetch::keep(w, left_path.as_deref())))
                            .unwrap_or_default();
                        // Whether the learned denoiser's network may run
                        // for it, should its edit ask for one the disk
                        // has no answer of: after the whole quiet, never
                        // the short wait after a step.
                        let next = q
                            .neighbors
                            .as_ref()
                            .filter(|w| ahead::is_next(&n, w.heading));
                        let run = next.is_some_and(|w| at_rest && idle >= w.quiet && w.may_run());
                        let next = next.is_some();
                        q.doing = Some(("a neighbor's prefetch", Instant::now()));
                        drop(q);
                        let generation = landed;
                        // The window at work on the open frame from here
                        // on (a slider's preview, which sends nothing
                        // until it rests) is given way to as a request
                        // is: its frames share the card.
                        let began = Instant::now();
                        // A neighbor whose edit the window does not hold:
                        // its sidecar read here, in this slot, asking
                        // before and after whether to give way.
                        let asked = || {
                            let q = lock.lock().expect("worker queue");
                            prefetch::asked(
                                &q,
                                edited.any_open(),
                                super::keep::next(&q, &edited).is_ok(),
                            ) || edited.touched_after(began)
                        };
                        let ready =
                            match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                                prefetch::read_first(&n, &mut peeks, &asked)
                            })) {
                                Ok(prefetch::Peeked::Ready(ready)) => Ok(*ready),
                                Ok(prefetch::Peeked::GaveWay) => Err(true),
                                Ok(prefetch::Peeked::Skipped(_)) => Err(false),
                                Err(payload) => {
                                    let line = format!(
                                        "the prefetch of {}: the worker panicked reading its \
                                     sidecar: {}",
                                        file_label(&n.path),
                                        panic_message(payload.as_ref())
                                    );
                                    tracing::warn!("{line}");
                                    prefetch::tap(&line);
                                    Err(false)
                                }
                            };
                        let ready = match ready {
                            Ok(ready) => ready,
                            Err(gave_way) => {
                                edited.set_prefetching(false);
                                wake();
                                q = lock.lock().expect("worker queue");
                                // Read again from the start once quiet,
                                // as one abandoned between stages is.
                                if gave_way
                                    && let Some(waiting) = q.neighbors.as_mut()
                                    && Some(waiting.generation) == generation
                                {
                                    waiting.gave_way(n, round);
                                }
                                continue;
                            }
                        };
                        let in_hand = opened_path.as_deref().zip(base.as_ref());
                        let shelf = shelf.as_mut().expect("a shelf is due to have one");
                        // What the list names first in line to stay,
                        // a base it skips as shelved among them.
                        shelf.bring_forward(&keep);
                        // The longest it runs between two asks.
                        let clock = ahead::StageClock::new();
                        let ahead = |facts: &crate::stages::Facts| {
                            clock.tick();
                            let q = lock.lock().expect("worker queue");
                            prefetch::with_window(
                                prefetch::ahead(
                                    &q,
                                    edited.any_open(),
                                    super::keep::next(&q, &edited).is_ok(),
                                    &ready,
                                    facts,
                                    lenses.as_deref(),
                                ),
                                edited.touched_after(began),
                            )
                        };
                        let held = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                            ai.shorts_apart(|ai| {
                                let models = WorkerModels::new(ai, cache.as_ref(), &deliver, 0);
                                let mut own = ahead::Own {
                                    models,
                                    run,
                                    clock: &clock,
                                };
                                let learned: &mut dyn ahead::Denoises = &mut own;
                                #[cfg(test)]
                                let learned = match denoises_by_test.as_mut() {
                                    Some(d) => {
                                        d.may_run(run);
                                        let d: &mut dyn ahead::Denoises = d.as_mut();
                                        d
                                    }
                                    None => learned,
                                };
                                prefetch::prefetch_with(
                                    &ready,
                                    in_hand,
                                    &keep,
                                    shelf,
                                    &mut gpu,
                                    lenses.as_deref(),
                                    learned,
                                    &ahead,
                                )
                            })
                        }));
                        clock.tick();
                        match &held {
                            Ok(Fetched::Landed) => longest_stage.ran(clock.longest(), false),
                            Ok(Fetched::Abandoned(..)) => {
                                longest_stage.ran(clock.longest(), true);
                            }
                            _ => {}
                        }
                        edited.set_prefetching(false);
                        wake();
                        // A device the prefetch let go is gone for the open
                        // frame too.
                        if gpu.is_none()
                            && let Some(b) = base.as_mut()
                        {
                            b.kept.forget_device();
                        }
                        q = lock.lock().expect("worker queue");
                        match held {
                            // Given way to a request on the open frame:
                            // made again from the start once it has been
                            // quiet for longer than before.
                            //
                            // Not when it gave way to a change of its own
                            // edit: the window sends it again under the
                            // new one, and made under the old it would sit
                            // on the shelf past the drop, taking the room
                            // of the frame just left.
                            Ok(Fetched::Abandoned(stage, facts)) => {
                                let moved =
                                    prefetch::moved_under(&q, &ready, &facts, lenses.as_deref());
                                if moved {
                                    prefetch::note(format!(
                                        "the prefetch of {} let go: its edit changed",
                                        file_label(&n.path)
                                    ));
                                }
                                if !moved
                                    && let Some(waiting) = q.neighbors.as_mut()
                                    && Some(waiting.generation) == generation
                                {
                                    if stage != "learned denoiser" || !run {
                                        waiting.gave_way(n, round);
                                    } else if !waiting.run_cut(n, round) {
                                        prefetch::note(format!(
                                            "the next frame, {}, is not denoised ahead: \
                                             cut off {} times",
                                            file_label(&ready.path),
                                            prefetch::CUTS_MOST
                                        ));
                                    }
                                }
                            }
                            // The next frame's denoise is not on disk:
                            // begun again to run the network, once the
                            // others are made and the editor is at rest.
                            Ok(Fetched::Undenoised(_)) if next && !run => {
                                if let Some(waiting) = q.neighbors.as_mut()
                                    && Some(waiting.generation) == generation
                                {
                                    waiting.run_at_rest(n, round);
                                }
                            }
                            Ok(_) => {}
                            // Its base was not shelved, and the shelf's
                            // were finished before; the rest are let go.
                            Err(payload) => {
                                lost_seen |= says_lost(&panic_message(payload.as_ref()));
                                let line = format!(
                                    "the prefetch of {}: the worker panicked: {}; \
                                     the rest of the neighbors let go",
                                    file_label(&n.path),
                                    panic_message(payload.as_ref())
                                );
                                tracing::warn!("{line}");
                                prefetch::tap(&line);
                                q.neighbors = None;
                            }
                        }
                        continue;
                    }
                    Due::Wait(wait) => {
                        let wait = masks::settling_left(&q.settling, Instant::now())
                            .map_or(wait, |left| wait.min(left));
                        let wait = keep_in.map_or(wait, |left| wait.min(left));
                        q = cv.wait_timeout(q, wait).expect("worker queue").0;
                        continue;
                    }
                    Due::Nothing => {}
                }
                // Woken for the masks a new base asks for, once due, and
                // for a save's pictures once the editor is quiet.
                let left = match (masks::settling_left(&q.settling, Instant::now()), keep_in) {
                    (Some(a), Some(b)) => Some(a.min(b)),
                    (a, b) => a.or(b),
                };
                q = match left {
                    Some(left) => cv.wait_timeout(q, left).expect("worker queue").0,
                    None => cv.wait(q).expect("worker queue"),
                };
            };
            q.doing = Some((job.kind(), Instant::now()));
            job
        };
        // A folder for the models chosen meanwhile (Settings, Models):
        // each set of models reads its store again.
        ai.follow_user_store();
        for other in [&mut masks_ai, &mut people_ai, &mut set_ai]
            .into_iter()
            .flatten()
        {
            other.follow_user_store();
        }
        // Anything but the open frame's next fill has the window's
        // pictures back first, off the lock, so nothing it does reads the
        // card with them lent or runs beside their going up.
        if !matches!(job, Job::Fill { .. }) {
            ai.end_window_loan();
        }
        // No caller hands over both; a device waiting beside a context
        // would be dropped unseen.
        if built.is_some() && device.is_some() {
            debug_assert!(false, "a device and a context both handed over");
            tracing::warn!(
                "engine ops: a context and a device both handed over; the device dropped"
            );
        }
        let built = built.map(Ok).or_else(|| {
            device
                .take()
                .map(|(d, q)| greycard_gpu::Context::from_device(&d, &q))
        });
        if let Some(made) = built {
            match made {
                Ok(ctx) => {
                    let planes = if ctx.keeps_local_contrast_planes() {
                        "kept"
                    } else {
                        "made per run"
                    };
                    let sharpen = if ctx.keeps_sharpen_planes() {
                        "kept"
                    } else {
                        "made per run"
                    };
                    tracing::info!(
                        "engine ops on the GPU: {}, the local contrast's planes {planes}, \
                         the sharpen's {sharpen}",
                        ctx.name()
                    );
                    gpu = Some(ctx);
                    // What the open frame kept on a device before is of
                    // no use on this one, nor what a held slider's did.
                    if let Some(b) = base.as_mut() {
                        b.kept.forget_device();
                    }
                    held_frame = None;
                }
                Err(e) => tracing::warn!("engine ops stay on the CPU: {e}"),
            }
        }
        if matches!(job, Job::Gpu) {
            continue;
        }
        // A held slider's develop is a develop in all that follows but
        // the walk it takes (its arm, below). What one keeps of the
        // frame goes with the first open or develop that is not one:
        // the release's, as a rule, before it makes a picture.
        let (job, held_by) = match job {
            Job::DevelopHeld {
                edit,
                generation,
                turn,
                of,
                factor,
            } => (
                Job::Develop {
                    edit,
                    generation,
                    turn,
                    of,
                },
                Some(factor),
            ),
            job => (job, None),
        };
        // Its slider is held, whether or not it is made reduced.
        let (under_slider, held_by) = (held_by.is_some(), held_by.flatten());
        // Whether the last of a drag's prints is what this one is to show.
        let mut print_up = false;
        if held_by.is_none()
            && matches!(
                job,
                Job::Open { .. } | Job::Develop { .. } | Job::DevelopAside { .. }
            )
        {
            if let Job::Develop { edit, turn, .. } = &job {
                let seen = lock.lock().expect("worker queue").seen;
                print_up = super::held::print_up(held_frame.as_ref(), edit, *turn % 4, seen);
            }
            held_frame = None;
        }
        // A develop asked for gives up the fills of the last; any job
        // but the next fill or a save lets go of what the remove held
        // for them, so another model never loads beside it.
        if matches!(job, Job::Open { .. } | Job::Develop { .. }) {
            fills_due = None;
        }
        if matches!(job, Job::Open { .. }) {
            asides = 0;
        }
        // What takes the settle's place: an open, or a develop of the
        // frame in hand, the Original's aside among them (the window
        // develops the edit again after it). A develop of another file
        // makes nothing, and leaves the settle and the texture as they
        // are. The aside parks the settle rather than dropping it: not
        // made while the Original is up, but made for a save waiting on
        // it if the frame is left then.
        let replaces = match &job {
            Job::Open { .. } => true,
            Job::Develop { of, .. } | Job::DevelopAside { of, .. } => {
                holds(failed_open.as_ref(), opened_path.as_deref(), of.as_ref()) == Holds::Frame
            }
            _ => false,
        };
        // The frame left with a save waiting on its settle: the settle
        // made now, undelivered (the window has gone on), and the save
        // made from it, so the frame's pictures are the whole develop's.
        if matches!(job, Job::Open { .. })
            && let Some(due) = whole_due
                .take_if(|d| save_waits(pending.as_ref(), d, base.as_ref(), lenses.as_deref()))
            && let Some(f) = &input
        {
            let made = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                let mut round = Round::settle();
                // Lent as for a round of fills: a film's print may need what
                // their sessions keep ([`Ai::give_back_for_film`]).
                ai.lend_others(unified::lend_others([
                    &mut masks_ai,
                    &mut people_ai,
                    &mut set_ai,
                ]));
                let (outcome, _) = develop_round(
                    f,
                    &due.edit,
                    due.turn,
                    due.generation,
                    &mut base,
                    &mut ai,
                    (cache.as_ref(), lenses.as_deref()),
                    &mut gpu,
                    &deliver,
                    &mut round,
                    &crate::walk::NoHold,
                );
                ShownTexture::of(&due.edit, due.turn, &outcome, base.as_ref())
            }));
            // After a panic too.
            unified::take_others(
                ai.take_others(),
                [&mut masks_ai, &mut people_ai, &mut set_ai],
            );
            match made {
                Ok(Some(s)) => shown = Some(s),
                Ok(None) => {}
                Err(payload) => {
                    let message = panic_message(payload.as_ref());
                    lost_seen |= says_lost(&message);
                    tracing::warn!("the settle of the frame left: the worker panicked: {message}");
                }
            }
        }
        if replaces {
            if matches!(job, Job::DevelopAside { .. }) {
                if let Some(due) = whole_due.as_mut() {
                    due.parked = true;
                }
            } else {
                whole_due = None;
            }
        }
        if !matches!(
            job,
            Job::Fill { .. } | Job::Settle { .. } | Job::Keep { .. }
        ) {
            ai.release_fills();
            // The card given back before another model loads, once a
            // fill's model ran: a develop after it loads the denoiser
            // afresh rather than beside the remove's cached buffers.
            give_back(
                &mut ai,
                [&mut people_ai, &mut set_ai, &mut masks_ai],
                false,
                lock,
            );
        }
        // A save of the open frame: its edit's pictures from the develop
        // in hand, or held for the develop still to land.
        if let Job::Keep {
            frame,
            edit,
            turn,
            iso,
            start,
        } = job
        {
            let hand = InHand {
                opened: opened_path.as_deref(),
                file: opened_file.as_ref(),
                shown: shown.as_ref(),
                base: base.as_mut(),
                gpu: gpu.as_ref(),
                lenses: lenses.as_deref(),
            };
            let keep = Keep {
                frame,
                edit,
                turn,
                iso,
                start,
            };
            let held = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                keep_open(
                    keep,
                    false,
                    hand,
                    &mut ai,
                    &edited,
                    background.as_deref().map(|b| &*b.reducer),
                    &deliver,
                )
            }));
            pending = held.unwrap_or_else(|payload| {
                let message = panic_message(payload.as_ref());
                lost_seen |= says_lost(&message);
                tracing::warn!("the edit's pictures: the worker panicked: {message}");
                None
            });
            continue;
        }
        // The frame is about to be left, or its picture replaced: a save
        // still waiting on it is made from what is in hand now, or let go.
        // Any other job leaves it waiting (the kind is asked first: a
        // `take` ahead of it would drop the save on a fill's round, the
        // masks' picture, or the settle).
        if matches!(job, Job::Open { .. } | Job::Develop { .. })
            && let Some(keep) = pending.take()
        {
            let leaving = match &job {
                Job::Open { .. } => true,
                Job::Develop { edit, turn, .. } => {
                    !(*turn % 4 == keep.turn
                        && base.as_ref().is_some_and(|b| {
                            crate::stages::same_develop(
                                edit,
                                &keep.edit,
                                &b.facts_at(keep.turn),
                                lenses.as_deref(),
                            )
                        }))
                }
                _ => false,
            };
            let hand = InHand {
                opened: opened_path.as_deref(),
                file: opened_file.as_ref(),
                shown: shown.as_ref(),
                base: base.as_mut(),
                gpu: gpu.as_ref(),
                lenses: lenses.as_deref(),
            };
            pending = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                keep_open(
                    keep,
                    leaving,
                    hand,
                    &mut ai,
                    &edited,
                    background.as_deref().map(|b| &*b.reducer),
                    &deliver,
                )
            }))
            .unwrap_or(None);
        }
        // A first round's picture on screen, which a zoom in's first round
        // keeps outside the tiles it sharpens (the window holds it until
        // that lands, so it costs nothing more).
        let on_screen = match (&job, &shown) {
            (Job::Settle { .. }, Some(s)) if s.quick => Some(s.texture.clone()),
            _ => None,
        };
        // The texture goes before a develop makes the next, so the two are
        // never held at once. Not before a settle: the window holds the
        // first round's picture until the settle's lands, and a settle
        // that gives way to a zoom in needs it for the zoom's round to
        // keep outside its tiles (§753); the settle's delivery replaces it.
        if matches!(job, Job::Fill { .. })
            || (replaces && matches!(job, Job::Open { .. } | Job::Develop { .. }))
        {
            shown = None;
        }
        // A person looked for on a frame of a run of "use this person on
        // all", on an `Ai` of its own with the editor's People model
        // lent to it, so the open frame's views and people stay its
        // own. A panic in it is that frame's answer: the open frame's
        // develop, denoise and masks are not what failed and are kept;
        // the borrowed `Ai` is not trusted and goes, the model with it.
        if let Job::PersonOn(job) = job {
            let other = people_ai.get_or_insert_with(|| fresh_ai(&test_store));
            ai.lend_parts(other);
            let held = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                person_on(&job, other, lenses.as_deref())
            }));
            let found = match held {
                Ok(found) => {
                    if let Some(other) = people_ai.as_mut() {
                        other.lend_parts(&mut ai);
                    }
                    found
                }
                Err(payload) => {
                    tracing::warn!(
                        "the person picked, on {}: the worker panicked: {}",
                        job.frame.said(),
                        panic_message(payload.as_ref())
                    );
                    people_ai = None;
                    Err(format!(
                        "the worker panicked: {}",
                        panic_message(payload.as_ref())
                    ))
                }
            };
            // The run is over: its `Ai` goes, and the model with it
            // unless the open frame has a People shape of its own, as a
            // develop of an edit without one would have let it go.
            if lock.lock().expect("worker queue").people_on.is_empty() {
                people_ai = None;
                if !picking && !base.as_ref().is_some_and(|b| has_live_part(&b.edit)) {
                    ai.release_parts();
                }
            }
            deliver(Outcome::PersonOn {
                batch: job.batch,
                frame: job.frame,
                found,
            });
            continue;
        }
        // A frame of a set: written, counted, and the set said to be
        // done after its last; a panic in it is that frame's failure.
        if let Job::ExportFrame {
            set,
            index,
            mut frame,
        } = job
        {
            // Read here, not on the window's thread, and before the
            // fingerprint, which it is part of.
            frame.take_position();
            let mut panicked = false;
            // The frame was tried again for a short.
            let mut retried = false;
            // A short card is asked again a few seconds apart, the set's
            // cancel looked at between, once only after the set met one.
            let patience = crate::ai::Patience {
                tries: if short_sets.contains(&set) {
                    1
                } else {
                    crate::ai::PATIENT_TRIES
                },
                // A test's set asks again at once.
                wait: if cfg!(test) {
                    std::time::Duration::ZERO
                } else {
                    crate::ai::PATIENT_WAIT
                },
                canceled: {
                    let set = set.clone();
                    Arc::new(move || set.is_canceled())
                },
            };
            ai.set_patience(Some(patience.clone()));
            // The edit the file was written under: the frame's, its
            // learned blend seeded from the ISO when it was still to
            // be, as a first open would have seeded it.
            let mut rendered = frame.edit.clone();
            let label = crate::queue::label(&frame);
            let finished = set.is_last(index);
            // Taken before the walk reads anything it names: a file
            // that changes after is then a fingerprint that differs.
            let print = crate::fingerprint::of(&set, &frame, lens_name.as_deref());
            // The shelf lent to the frame's fills, which may need the
            // memory of its bases, and that of a learned pair resting
            // beside the open frame before any of them.
            if let (Some(shelf), Some(b)) = (shelf.as_ref(), base.as_mut()) {
                shelf.let_go_rested(b);
            }
            let lent = Arc::new(Mutex::new(shelf.take()));
            let mut work = || {
                // The name the policy chose, which the status line says:
                // the one written, not the one asked for; taken once a
                // set before this one has its files on the disk.
                writer.wait_for_names(&set);
                let resolved = crate::queue::resolve(&set, &frame, &print);
                deliver(Outcome::SetFrameStarted {
                    set: set.clone(),
                    index,
                    name: file_label(resolved.path().unwrap_or(resolved.asked())),
                });
                // Short after its tries, the frame is tried once more
                // with the card given back across the worker's models:
                // the editor's own may hold what this frame wants.
                let mut tried_again = false;
                let held = loop {
                    // A mask short of the card falls to the CPU only
                    // once the card was given back and the frame tried
                    // again, or in a set whose frame before met a short.
                    let fall = tried_again || failed_sets.contains(&set);
                    ai.set_cpu_fallback(fall);
                    // A removal at 1024 falls to 512 likewise.
                    ai.set_fill_fallback(fall);
                    if let Some(o) = set_ai.as_mut() {
                        o.set_cpu_fallback(fall);
                        o.set_fill_fallback(fall);
                    }
                    // As the window's jobs: a removal, a mask, or the
                    // learned denoiser short of the card has the engine
                    // let go of what a develop makes again.
                    let release = gpu.as_ref().map(card_release);
                    #[cfg(test)]
                    let release =
                        release.or_else(|| fills_release_by_test.clone().map(|r| r.release()));
                    #[cfg(test)]
                    if fills_release_by_test.is_some() && free_by_test_at.is_some() {
                        ai.free_memory_by_test = free_by_test_at;
                    }
                    ai.set_card_release(release);
                    ai.set_shelf_let_go(Some(unified::shelf_let_go(&lent, opened_path.clone())));
                    // A step-down an earlier job met is not this try's.
                    ai.take_stepped_down();
                    if let Some(o) = set_ai.as_mut() {
                        o.take_stepped_down();
                    }
                    let held = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                        let Some(path) = resolved.path().map(std::path::Path::to_path_buf) else {
                            return Made::Done(crate::queue::Done::Skipped {
                                path: resolved.asked().to_path_buf(),
                            });
                        };
                        // A subfolder (from Subfolder or a Name pattern with
                        // `/` or `\`) is made as its first frame goes in; a
                        // chosen root folder is expected to already exist, so
                        // an unmounted drive is never recreated on disk.
                        // Those made for a frame its cancel stops go again.
                        let dir_to_make = path.parent().filter(|&dir| match &set.folder {
                            Some(root) => dir != root.as_path() && root.exists(),
                            None => set.sub.is_some() || frame.source.parent() != Some(dir),
                        });
                        let made_dirs = dir_to_make
                            .map(super::export::missing_dirs)
                            .unwrap_or_default();
                        if let Some(dir) = dir_to_make
                            && let Err(e) = std::fs::create_dir_all(dir)
                        {
                            return Made::Done(crate::queue::Done::Failed {
                                message: format!("making {}: {e}", dir.display()),
                            });
                        }
                        let start = Instant::now();
                        // The frame on screen is the open file: walked from
                        // what the window's walks kept, which it leaves as
                        // they were. Any other is opened and developed on
                        // the side, and the open file's state is left as
                        // it was.
                        let written = if opened_path.as_deref() == Some(frame.source.as_path()) {
                            let edit = seeded(&frame.edit, frame.seed_blend, input.as_ref());
                            rendered = edit.clone();
                            export_open(
                                &edit,
                                frame.turn % 4,
                                input.as_ref(),
                                base.as_ref(),
                                // Its fills are said under the generation
                                // no develop has, as a set frame's are.
                                &mut WorkerModels::new(&mut ai, cache.as_ref(), &deliver, 0)
                                    .with_stop(set.stop().clone())
                                    .with_others(
                                        [&mut masks_ai, &mut people_ai, &mut set_ai]
                                            .into_iter()
                                            .filter_map(Option::as_mut)
                                            .collect(),
                                    ),
                                lenses.as_deref(),
                                &mut gpu,
                                Written {
                                    settings: set.settings.clone(),
                                    source: opened_path.clone(),
                                    metadata: metadata.clone(),
                                    camera: input
                                        .as_ref()
                                        .and_then(|i| i.identity().2.camera.clone()),
                                    time_shift: frame.time_shift,
                                    said: (*frame.said).clone(),
                                },
                            )
                        } else {
                            // The editor's People model, lent for the
                            // frame rather than a second one loaded.
                            let other = set_ai.get_or_insert_with(|| fresh_ai(&test_store));
                            other.set_patience(Some(patience.clone()));
                            other.set_cpu_fallback(fall);
                            other.set_fill_fallback(fall);
                            other.set_card_release(gpu.as_ref().map(card_release));
                            other.set_shelf_let_go(Some(unified::shelf_let_go(
                                &lent,
                                opened_path.clone(),
                            )));
                            ai.lend_parts(other);
                            let written = export_other(
                                &frame,
                                other,
                                (
                                    std::iter::once(&mut ai)
                                        .chain(masks_ai.as_mut())
                                        .chain(people_ai.as_mut())
                                        .collect(),
                                    unified::open_bytes(base.as_ref(), gpu.as_ref()),
                                ),
                                cache.as_ref(),
                                lenses.as_deref(),
                                &mut gpu,
                                &deliver,
                                &set.settings,
                                set.stop(),
                            );
                            other.lend_parts(&mut ai);
                            written.map(|(edit, unwritten, left_out)| {
                                rendered = edit;
                                (unwritten, left_out)
                            })
                        };
                        match written {
                            Ok((unwritten, left_out)) => Made::Write {
                                unwritten: Box::new(unwritten),
                                resolved: resolved.clone(),
                                start,
                                left_out,
                                stepped: ai.take_stepped_down()
                                    | set_ai.as_mut().is_some_and(Ai::take_stepped_down),
                            },
                            // Stopped by the set's cancel: nothing written,
                            // and the folder made for it gone again.
                            Err(message) if message == super::export::STOPPED => {
                                super::export::remove_made(&made_dirs);
                                Made::Done(crate::queue::Done::Canceled)
                            }
                            Err(message) => Made::Done(crate::queue::Done::Failed { message }),
                        }
                    }));
                    ai.set_card_release(None);
                    ai.set_shelf_let_go(None);
                    if let Some(o) = set_ai.as_mut() {
                        o.set_card_release(None);
                        o.set_shelf_let_go(None);
                    }
                    let short = ai.short_failed() || set_ai.as_ref().is_some_and(Ai::short_failed);
                    if !tried_again
                        && !failed_sets.contains(&set)
                        && short
                        && matches!(held, Ok(Made::Done(crate::queue::Done::Failed { .. })))
                    {
                        let gave = give_back(
                            &mut ai,
                            [&mut people_ai, &mut set_ai, &mut masks_ai],
                            true,
                            lock,
                        );
                        // Tried again too where nothing was given back
                        // but a removal at 1024 was refused: in the
                        // frame tried again it runs at 512 where 1024
                        // is still short. A frame its set's cancel met in
                        // the walk is stopped, short or not, and never
                        // gets here (`walk_for_export`); one canceled
                        // after the walk is tried again and stops at its
                        // first stage.
                        let large =
                            ai.card_given_back() | set_ai.as_mut().is_some_and(Ai::card_given_back);
                        if gave || large {
                            tried_again = true;
                            retried = true;
                            ai.retry_patiently();
                            if let Some(o) = set_ai.as_mut() {
                                o.retry_patiently();
                            }
                            tracing::info!("the card given back; the frame tried again");
                            continue;
                        }
                    }
                    break held;
                };
                held.unwrap_or_else(|payload| {
                    panicked = true;
                    lost_seen |= says_lost(&panic_message(payload.as_ref()));
                    Made::Done(crate::queue::Done::Failed {
                        message: format!(
                            "the worker panicked: {}",
                            panic_message(payload.as_ref())
                        ),
                    })
                })
            };
            // A frame not begun when the set was canceled is passed over.
            let made = if set.is_canceled() {
                Made::Done(crate::queue::Done::Canceled)
            } else {
                work()
            };
            shelf = unified::take_lent(&lent);
            // The frame's depth map, made for its lens blur: the
            // thumbnails the reduced develop made without it are made
            // again with it.
            depth_made(
                &edited,
                &ai,
                (&frame.source, &frame.edit, frame.turn),
                &deliver,
            );
            // A device the export's walk let go is gone for the open
            // frame too, as after a prefetch.
            if gpu.is_none()
                && let Some(b) = base.as_mut()
            {
                b.kept.forget_device();
            }
            let hit = ai.hit_short() || set_ai.as_ref().is_some_and(Ai::hit_short);
            let failed =
                retried || ai.short_failed() || set_ai.as_ref().is_some_and(Ai::short_failed);
            // A mask the frame made on the CPU, or refused: the card is
            // given back across the worker's models after it.
            let mask_short =
                ai.take_mask_short() | set_ai.as_mut().is_some_and(Ai::take_mask_short);
            ai.set_patience(None);
            ai.set_cpu_fallback(false);
            ai.set_fill_fallback(false);
            if let Some(o) = set_ai.as_mut() {
                o.set_patience(None);
                o.set_cpu_fallback(false);
                o.set_fill_fallback(false);
            }
            if hit {
                short_sets.insert(&set);
            }
            if failed {
                failed_sets.insert(&set);
            }
            if finished {
                short_sets.remove(&set);
                failed_sets.remove(&set);
            }
            #[cfg(test)]
            lock.lock()
                .expect("worker queue")
                .waits_by_test
                .push(crate::ai::waits_by_test());
            if panicked {
                // The base in hand may be half made; the shelf's were
                // finished before they were put there and no job
                // touches them, so they stay.
                discard_base(&mut base, gpu.as_ref());
                ai.forget(opened_path.clone());
                set_ai = None;
            }
            // A frame whose fills ran a model gives the card back
            // before the next frame loads its denoiser.
            give_back(
                &mut ai,
                [&mut people_ai, &mut set_ai, &mut masks_ai],
                mask_short,
                lock,
            );
            if finished {
                // The set's own models go with it.
                set_ai = None;
            }
            let owed = super::writer::Owed {
                set,
                index,
                label,
                source: frame.source.clone(),
                edit: rendered,
                version: frame.version.as_ref().map(|v| v.id.clone()),
            };
            // The frame is said, and the set after its last, once its
            // file is written: on the writer's thread while the next
            // job runs, where the machine has room for the frame to
            // wait beside it.
            match made {
                Made::Done(done) => writer.settle(owed, done, &deliver),
                Made::Write {
                    unwritten,
                    resolved,
                    start,
                    left_out,
                    stepped,
                } => {
                    let held = unwritten.held();
                    let reserve = unwritten.next(crate::memory::Gpu::of(gpu.as_ref()));
                    // What the system read, never the whole memory
                    // standing in for it.
                    let available = greycard_ai::ram::measured_available();
                    #[cfg(test)]
                    let available = lock
                        .lock()
                        .expect("worker queue")
                        .export_free_by_test
                        .unwrap_or(available);
                    let beside = super::writer::room_beside(available, held, reserve);
                    if !beside {
                        tracing::info!(
                            "export: {} written before the next frame: {} MB free, {} MB wanted \
                             for it and the next",
                            owed.label,
                            available.unwrap_or(0) >> 20,
                            (held + reserve) >> 20
                        );
                    }
                    // A file written without something its edit names, or
                    // with a run made less for the card's memory, gets no
                    // fingerprint: no later export can take it for current.
                    let fingerprint = (left_out.is_empty() && !stepped).then(|| print.clone());
                    let set = owed.set.clone();
                    let work: super::writer::Work = Box::new(move || {
                        use crate::queue::Done;
                        let began = Instant::now();
                        let bytes = match unwritten.encode() {
                            Ok(bytes) => bytes,
                            Err(message) => return Done::Failed { message },
                        };
                        // Where it went, which another program's file put
                        // there since may have changed.
                        let resolved =
                            match crate::queue::put(&set, &frame, &print, resolved, &bytes) {
                                Ok(resolved) => resolved,
                                Err(message) => return Done::Failed { message },
                            };
                        let Some(path) = resolved.path() else {
                            return Done::Skipped {
                                path: resolved.asked().to_path_buf(),
                            };
                        };
                        tracing::info!(
                            "encoded and written in {:.2} s",
                            began.elapsed().as_secs_f64()
                        );
                        Done::Exported {
                            path: path.to_path_buf(),
                            seconds: start.elapsed().as_secs_f64(),
                            note: resolved.note(),
                            left_out,
                            // What the record will know the file by: the
                            // bytes that went to the disk.
                            proof: crate::queue::Proof {
                                fingerprint,
                                bytes: Some(bytes.len() as u64),
                                hash: Some(blake3::hash(&bytes).to_hex().to_string()),
                            },
                        }
                    });
                    writer.hand(owed, work, &deliver, beside);
                }
            }
            continue;
        }
        // A develop has the machine: the thumbnails' threads are held
        // to what `during_develop` allows until it is done.
        let mut edged = false;
        let developing = matches!(
            job,
            Job::Open { .. }
                | Job::Develop { .. }
                | Job::DevelopAside { .. }
                | Job::Fill { .. }
                | Job::Settle { .. }
        );
        // Whether the frame is as its open left it, this job the open or
        // a fill the worker queued behind it.
        let only_opened = match &job {
            Job::Open { .. } => true,
            Job::Fill { .. } => rested.is_some_and(|at| !edited.touched_after(at)),
            _ => false,
        };
        let began = Instant::now();
        // A picture with no Part on it lets the People model go: it
        // holds about a gigabyte, and two with a picture's crops.
        if matches!(job, Job::Open { .. }) {
            picking = false;
            // The frame left: its patches' regions go, up to 256 MiB of
            // them, as the frame's own pictures do.
            greycard_edit::retouch::forget_regions();
        }
        // Nor while a run of "use this person on all" still has frames
        // queued: it borrows the model between them, and would load it
        // from disk again for every frame while the user browses. Its
        // last frame lets it go.
        if let Job::Open { edit, .. } | Job::Develop { edit, .. } = &job
            && !has_live_part(edit)
            && !picking
            && lock.lock().expect("worker queue").people_on.is_empty()
        {
            ai.release_parts();
        }
        if developing && let Some(b) = &background {
            b.hold(true);
        }
        let mut blame = Blame::of(&job, opened_path.as_deref());
        // The file an open is for: one that panics before the file is
        // the worker's is a failed open of it, as one whose read fails.
        let opening = match &job {
            Job::Open { path, .. } => Some(path.clone()),
            _ => None,
        };
        // A panic in a job is the hook's to write, with its
        // backtrace; here it becomes the failure the UI is waiting
        // on, and the develop state is dropped rather than trusted.
        // The develop on screen, should the device be lost in a fill
        // round: the window's picture is its first round's texture,
        // which `shown` let go of.
        fill_redo = match (&job, &fills_due, &whole_due) {
            (Job::Fill { generation }, Some(due), _)
                if due.generation == *generation && due.highlight =>
            {
                Some(Job::Develop {
                    edit: due.edit.clone(),
                    generation: *generation,
                    turn: due.turn,
                    of: None,
                })
            }
            // As a fill round's: the first round's texture on screen,
            // should `shown` have let go of it.
            (Job::Settle { generation }, _, Some(due)) if due.generation == *generation => {
                Some(Job::Develop {
                    edit: due.edit.clone(),
                    generation: *generation,
                    turn: due.turn,
                    of: None,
                })
            }
            _ => None,
        };
        // A save waits on the settle: it does not give way to the frame
        // left or the editor closing.
        let settle_for_save = whole_due
            .as_ref()
            .is_some_and(|d| save_waits(pending.as_ref(), d, base.as_ref(), lenses.as_deref()));
        let held = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| match job {
            Job::Open {
                path,
                version,
                edit,
                generation,
                seed_blend,
                turn: wanted,
                stance_known,
                learned,
            } => {
                // What the file system says of the file before it is
                // read, so a write that lands during the decode is a
                // file the shelf has not seen; what the decode says of
                // the frame is added once it has said it.
                let coming = FileKey::of(&path);
                // The file's ends, hashed before it is read for the
                // same reason: a decode is kept under the hash of the
                // bytes it was made from or of older ones, never newer.
                let coming_ends = coming.as_ref().and_then(|k| Ends::of(&k.path));
                // A decode kept on the shelf beside a base of this very
                // file, as the file system and its ends still say it
                // is: taken rather than the file decoded again.
                let kept_decode = coming
                    .as_ref()
                    .zip(coming_ends.as_ref())
                    .and_then(|(k, ends)| shelf.as_ref()?.decoded(&k.path, &k.stat, ends));
                // A decoder that panics fails the read as one that errs,
                // in the same words a panic anywhere fails a job in, so
                // what follows (the fold, the failure remembered) is the
                // same.
                let read = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    let read = match kept_decode {
                        Some(kept) => Ok(kept_open(&path, kept)),
                        None => open_told(&path, stance_known, &deliver)
                            .map(|(input, m)| (input, Arc::new(m))),
                    };
                    #[cfg(test)]
                    {
                        let mut q = lock.lock().expect("worker queue");
                        let (held, panics) = (
                            q.open_held_by_test.take(),
                            q.open_panics_by_test
                                .take_if(|at| *at == super::OpenPanic::Reading),
                        );
                        drop(q);
                        if let Some((told, go)) = held {
                            let _ = told.send(());
                            let _ = go.recv();
                        }
                        if panics.is_some() {
                            panic!("a test's decoder");
                        }
                    }
                    read
                }))
                .unwrap_or_else(|payload| {
                    let message = panic_message(payload.as_ref());
                    lost_seen |= says_lost(&message);
                    Err(anyhow::anyhow!(super::panicked(&message)))
                });
                // A develop of this frame asked for while its file was
                // read (a slider's, the Original's, an undo) moved the
                // window on from the open's generation: it is this open
                // now, under its edit, generation, and turn, so what the
                // open says of the frame lands at the generation the
                // window waits on, and the develop runs once, under the
                // newer edit, its blend seeded as the open's would be.
                let (edit, generation, wanted) = match lock
                    .lock()
                    .expect("worker queue")
                    .take_develop_of(&path, &version, generation)
                {
                    Some(folded) => {
                        blame = Blame::Develop(folded.1);
                        folded
                    }
                    None => (edit, generation, wanted),
                };
                match read {
                    Ok((opened, m)) => {
                        #[cfg(test)]
                        if lock
                            .lock()
                            .expect("worker queue")
                            .open_panics_by_test
                            .take_if(|at| *at == super::OpenPanic::Landing)
                            .is_some()
                        {
                            panic!("a test's open, after its read");
                        }
                        failed_open = None;
                        let taken = m
                            .exif
                            .date_time_original
                            .as_deref()
                            .or(m.exif.create_date.as_deref())
                            .and_then(greycard_library::normalize_taken);
                        let blend = match &opened {
                            Input::Raw(f) if seed_blend => Some(Noise::blend_for_iso(f.shot.iso)),
                            _ => None,
                        };
                        let edit = {
                            let mut edit = edit;
                            if let Some(b) = blend {
                                edit.noise.learned_strength = b;
                            }
                            edit
                        };
                        let (as_shot, frame, profile, kind) = match &opened {
                            Input::Raw(f) => {
                                let profile = profile_from_frame(f).ok().map(Box::new);
                                let as_shot = profile
                                    .as_ref()
                                    .and_then(|p| as_shot_temp_tint(f, p).ok())
                                    .map(|tt| (tt.cct, tt.duv))
                                    .unwrap_or((5500.0, 0.0));
                                (as_shot, Some(f.clone()), profile, SourceKind::Raw)
                            }
                            // A picture's "as shot" is its own white,
                            // which its offset sliders are reckoned from.
                            Input::Picture { meta, .. } => (
                                {
                                    let own = meta.own_white();
                                    (own.cct, own.duv)
                                },
                                None,
                                None,
                                SourceKind::Picture {
                                    space: meta.space.clone(),
                                    bits: meta.bits,
                                },
                            ),
                        };
                        // A merge's recipe, asked after the develop.
                        let recipe = match &opened {
                            Input::Raw(f) => {
                                f.dng.merged.clone().filter(|tag| tag.recipe.is_some())
                            }
                            Input::Picture { .. } => None,
                        };
                        let (lens_options, lens_look, used) = {
                            let (make, model, shot) = opened.identity();
                            let identity = (make, model, shot, opened.is_raw());
                            let (options, used) = crate::lens::options(
                                lenses.as_deref(),
                                identity,
                                &edit.lens.chosen,
                            );
                            (
                                options,
                                LensLook::of(lenses.clone(), identity, generation),
                                used,
                            )
                        };
                        deliver(Outcome::Opened {
                            generation,
                            as_shot,
                            frame,
                            profile,
                            lens: lens_report(lenses.as_deref(), &opened),
                            lens_options,
                            kind,
                            shot: {
                                let (make, model, shot) = opened.identity();
                                shot.summary(make, model)
                            },
                            taken,
                            blend,
                        });
                        // The look behind the open, asked once its list is
                        // out, so another list it finds lands after it; kept
                        // for the window to ask again.
                        lock.lock().expect("worker queue").lens_look = Some(lens_look.clone());
                        lens_look.ask(&edit.lens.chosen, used, false, &deliver);
                        // The base in hand is shelved for a return to its
                        // file, and this file's taken back if it is there:
                        // a raw's base on the shelf was made from the same
                        // bytes under the same edit's base, so the develop
                        // below keeps it, as it keeps one between two
                        // slider moves. The masks' models start again
                        // either way (`ai.forget`), keyed by the base's
                        // stamp on this file.
                        turn = wanted % 4;
                        let coming = coming.map(|k| k.decoded(&opened));
                        // The budget for this frame beside it, before
                        // the frame left is put: the open is never
                        // refused, the shelf makes room for it.
                        let on_shelf = shelf.get_or_insert_with(Shelf::user);
                        on_shelf.size_for(
                            crate::memory::pixels(&opened.walked().facts(0)),
                            super::shelf::Gpu::of(gpu.as_ref()),
                            super::shelf::Uses::of_frame(&edit, &opened.walked().facts(0)),
                        );
                        // Copies of the leaving frame's: what the worker
                        // holds stays that frame's until all of it is
                        // this one's, below.
                        let left_decode =
                            input.clone().zip(metadata.clone()).zip(ends.clone()).map(
                                |((input, metadata), ends)| Decoded {
                                    input,
                                    metadata,
                                    ends,
                                },
                            );
                        swap_base_decoded(
                            &mut base,
                            on_shelf,
                            (opened_file.clone(), coming.as_ref().map(|k| (k, &opened))),
                            left_decode,
                            (&edit, turn, &|e: &Edit, x| stands_in(&ai, e, x)),
                            gpu.as_ref(),
                            lenses.as_deref(),
                        );
                        // Another frame: the remove's sessions are looked
                        // at before its develop begins.
                        let switched = opened_path.as_ref() != Some(&path);
                        ai.forget(Some(path.clone()));
                        #[cfg(test)]
                        if lock
                            .lock()
                            .expect("worker queue")
                            .open_panics_by_test
                            .take_if(|at| *at == super::OpenPanic::Taking)
                            .is_some()
                        {
                            panic!("a test's open, its base swapped");
                        }
                        // The file is the worker's before the develop, so
                        // a panic in the develop leaves the worker and the
                        // UI, which has its Opened, on the same file. All
                        // of it here, with nothing between that can panic:
                        // an open that panics above leaves the frame
                        // before whole, its pixels never beside this
                        // file's EXIF.
                        input = Some(opened);
                        metadata = Some(m);
                        ends = coming_ends;
                        prefetch::opened(&mut opened_path, &mut left_path, path);
                        opened_version = version;
                        opened_file = coming;
                        let opened = input.as_ref().expect("just set");
                        // On unified memory the remove's sessions let go
                        // on real pressure, or where what they hold
                        // leaves this frame's work short even with the
                        // shelf let go, before the frame's develop
                        // starts: after it the system has swapped
                        // already. Never while an export is under way.
                        if switched
                            && set_ai.is_none()
                            && lock.lock().expect("worker queue").exports.is_empty()
                        {
                            let facts = opened.walked().facts(0);
                            let beside = unified::unified_beside(
                                unified::Here::of(here_by_test),
                                opened_path.as_deref(),
                                Some((&facts, &edit)),
                                shelf.as_ref(),
                                gpu.as_ref(),
                            );
                            unified::give_back_after_fills(
                                &mut ai,
                                [&mut people_ai, &mut set_ai, &mut masks_ai],
                                beside,
                                crate::ai::Moment::Left(unified::available_now(available_by_test)),
                                lock,
                            );
                        }
                        let mut round = Round::first().superseded();
                        ai.clear_shorts();
                        asked_again = false;
                        // The learned denoiser short of the card may have
                        // the engine let go of what the develop makes
                        // again, as a removal may.
                        let release = gpu.as_ref().map(card_release);
                        #[cfg(test)]
                        let release =
                            release.or_else(|| fills_release_by_test.clone().map(|r| r.release()));
                        ai.set_card_release(release);
                        // Given way to the open of another file, which
                        // has no use for this frame's develop.
                        let superseded = Superseded::new(
                            lock,
                            opened_path.as_deref(),
                            true,
                            opened,
                            lenses.as_deref(),
                            gpu.is_some(),
                        );
                        // On unified memory a learned denoiser short of
                        // room lets the shelf's oldest bases go, as a
                        // removal does.
                        let facts = opened.walked().facts(turn);
                        let beside = unified::beside_model(
                            unified::Here::of(here_by_test),
                            opened_path.as_deref(),
                            Some((&facts, &edit)),
                            shelf.as_ref(),
                            gpu.as_ref(),
                        );
                        lent_shelf =
                            unified::lend_room(&mut ai, &mut shelf, opened_path.clone(), beside);
                        ai.lend_others(unified::lend_others([
                            &mut masks_ai,
                            &mut people_ai,
                            &mut set_ai,
                        ]));
                        let (mut outcome, _) = develop_round(
                            opened,
                            &edit,
                            turn,
                            generation,
                            &mut base,
                            &mut ai,
                            (cache.as_ref(), lenses.as_deref()),
                            &mut gpu,
                            &deliver,
                            &mut round,
                            &superseded,
                        );
                        unified::take_others(
                            ai.take_others(),
                            [&mut masks_ai, &mut people_ai, &mut set_ai],
                        );
                        ai.set_card_release(None);
                        unified::take_room(&mut ai, &mut lent_shelf, &mut shelf);
                        // Nothing of it is delivered: the window shows
                        // the newer frame, and that open says its own.
                        if round.gave_way {
                            // Nothing on screen is this frame's, nor of a
                            // develop a save could be made from.
                            shown = None;
                            landed = None;
                            developed = None;
                            lock.lock().expect("worker queue").landed = None;
                            return;
                        }
                        fills_due =
                            FillsDue::after(&mut outcome, &edit, turn, round, None, base.as_mut());
                        shown = ShownTexture::of(&edit, turn, &outcome, base.as_ref());
                        after_develop(
                            lock,
                            masks::to_ask_again(&edit, base.as_ref(), &ai),
                            opened_path.as_deref(),
                            Instant::now(),
                        );
                        landed = base.is_some().then_some(generation);
                        developed =
                            matches!(outcome, Outcome::Developed { .. }).then_some(generation);
                        lock.lock().expect("worker queue").landed =
                            landed.map(|g| (g, opened_path.clone().unwrap_or_default()));
                        // The frame's masks made already go just ahead
                        // of its picture, so it is drawn with them.
                        if matches!(outcome, Outcome::Developed { .. })
                            && let Some(b) = &base
                        {
                            for mask in masks::kept_for_open(
                                &edit,
                                &learned,
                                b,
                                &mut ai,
                                opened_path.as_ref(),
                            ) {
                                deliver(mask);
                            }
                        }
                        // A first round makes no fill (its budget is
                        // none), so none is refused here: the fills'
                        // own rounds ask the card.
                        deliver(outcome);
                        // After the picture: the frames' heads are read
                        // (their whole files where two share a head).
                        if let (Some(tag), Some(path)) = (&recipe, &opened_path) {
                            deliver(Outcome::MergeAgain {
                                path: path.clone(),
                                can: crate::merge::can_denoise_again(path, tag),
                            });
                        }
                    }
                    Err(e) => {
                        landed = None;
                        lock.lock().expect("worker queue").landed = None;
                        // Its develops asked for after this are answered
                        // with it (`handle::holds`).
                        failed_open = Some((path, e.to_string()));
                        deliver(Outcome::Failed {
                            generation,
                            message: e.to_string(),
                        })
                    }
                }
            }
            Job::Develop {
                edit,
                generation,
                turn: wanted,
                of,
            } => {
                let held = holds(failed_open.as_ref(), opened_path.as_deref(), of.as_ref());
                if let Holds::Failed(message) = held {
                    deliver(Outcome::Failed {
                        generation,
                        message: message.to_string(),
                    });
                } else if held == Holds::Other {
                    not_held(of.as_ref(), opened_path.as_deref());
                } else if let Some(f) = &input {
                    turn = wanted % 4;
                    ai.clear_shorts();
                    asked_again = false;
                    if let Some(factor) = held_by {
                        match develop_held(
                            f,
                            &edit,
                            (turn, generation, factor),
                            base.as_mut(),
                            &mut held_frame,
                            &mut ai,
                            (cache.as_ref(), lenses.as_deref()),
                            &mut gpu,
                            &deliver,
                            &Newer(lock),
                        ) {
                            // For the screen alone: no settle, no fill, no
                            // masks asked again, and no save made of it.
                            Held::Made(outcome) => {
                                developed = None;
                                deliver(*outcome);
                                return;
                            }
                            Held::GaveWay => {
                                developed = None;
                                return;
                            }
                            Held::Cannot(why) => {
                                tracing::debug!("a held slider's develop in full: {why}");
                            }
                        }
                    }
                    // Nothing quick before the whole print where a held
                    // slider's is up.
                    let seen = lock.lock().expect("worker queue").seen;
                    let seen = seen.filter(|_| !print_up);
                    let mut round = Round::first_seen(seen).superseded();
                    // As the open's (above).
                    let release = gpu.as_ref().map(card_release);
                    #[cfg(test)]
                    let release =
                        release.or_else(|| fills_release_by_test.clone().map(|r| r.release()));
                    ai.set_card_release(release);
                    // Given way to a newer request that has no use for
                    // what it would make next: its picture would be
                    // dropped by the window anyway.
                    let superseded = Superseded::new(
                        lock,
                        opened_path.as_deref(),
                        false,
                        f,
                        lenses.as_deref(),
                        gpu.is_some(),
                    )
                    .under_slider(under_slider);
                    // As the open's (above).
                    let facts = f.walked().facts(turn);
                    let beside = unified::beside_model(
                        unified::Here::of(here_by_test),
                        opened_path.as_deref(),
                        Some((&facts, &edit)),
                        shelf.as_ref(),
                        gpu.as_ref(),
                    );
                    lent_shelf =
                        unified::lend_room(&mut ai, &mut shelf, opened_path.clone(), beside);
                    ai.lend_others(unified::lend_others([
                        &mut masks_ai,
                        &mut people_ai,
                        &mut set_ai,
                    ]));
                    let (mut outcome, _) = develop_round(
                        f,
                        &edit,
                        turn,
                        generation,
                        &mut base,
                        &mut ai,
                        (cache.as_ref(), lenses.as_deref()),
                        &mut gpu,
                        &deliver,
                        &mut round,
                        &superseded,
                    );
                    unified::take_others(
                        ai.take_others(),
                        [&mut masks_ai, &mut people_ai, &mut set_ai],
                    );
                    ai.set_card_release(None);
                    unified::take_room(&mut ai, &mut lent_shelf, &mut shelf);
                    // Nothing of it is delivered, and the newer request
                    // goes on from what it kept.
                    if round.gave_way {
                        // The texture of the last develop is not of the
                        // base the frame now holds: a save waiting is
                        // made from the newer develop's, never from it.
                        shown = None;
                        developed = None;
                        return;
                    }
                    fills_due =
                        FillsDue::after(&mut outcome, &edit, turn, round, None, base.as_mut());
                    // One painted after the last was undone begins at once.
                    if fills_due.is_none() {
                        asides = 0;
                    }
                    shown = ShownTexture::of(&edit, turn, &outcome, base.as_ref()).map(|s| {
                        ShownTexture {
                            quick: round.quick.is_some(),
                            ..s
                        }
                    });
                    // Sharpened only as far as the window shows, on the
                    // device or on the CPU after the device declined:
                    // the whole sharpen next, unless a develop is asked
                    // first.
                    whole_due = round
                        .quick
                        .filter(|_| matches!(outcome, Outcome::Developed { .. }))
                        .map(|quick| WholeDue {
                            edit: edit.clone(),
                            turn,
                            generation,
                            quick,
                            parked: false,
                        });
                    after_develop(
                        lock,
                        masks::to_ask_again(&edit, base.as_ref(), &ai),
                        opened_path.as_deref(),
                        Instant::now(),
                    );
                    developed = matches!(outcome, Outcome::Developed { .. }).then_some(generation);
                    // No fill refused in a first round (see Open).
                    deliver(outcome);
                }
            }
            Job::DevelopHeld { .. } => unreachable!("a develop since it was taken, above"),
            // The whole sharpen of a develop whose first round sharpened
            // only what the window showed: walked again from the point
            // kept before the sharpen, giving way to a newer develop
            // between the sharpen's submissions, and delivered as the
            // develop's own.
            Job::Settle { generation } => {
                if let (Some(due), Some(f)) = (whole_due.take(), &input)
                    && due.generation == generation
                {
                    turn = due.turn;
                    ai.clear_shorts();
                    // A view that needs more iterations than the picture
                    // on screen ran (a zoom in past them): a first round
                    // of what is seen now at those iterations, delivered
                    // as the develop's, the settle after it. Nothing else
                    // the view does asks for one: a pan or a zoom out is
                    // drawn from the picture on screen until the settle
                    // lands, since a first round of it would put the
                    // settle back by as much again while the window's
                    // frames wait on the queue behind it. Each first
                    // round runs more iterations than the last, up to the
                    // edit's, so a move has a few at most. Not on the way
                    // out, where only the save is wanted.
                    let (seen, stopping) = {
                        let q = lock.lock().expect("worker queue");
                        (q.seen, q.stopping)
                    };
                    if !stopping && let Some(seen) = seen.filter(|s| due.quick.wants_more(s)) {
                        #[cfg(test)]
                        SETTLE_COUNTS.add(2);
                        // A part, not the whole picture (a view that covers
                        // it waits for the settle), under the settle's
                        // pace and giving way as it does; never to the
                        // view, which it is the round of.
                        let mut round = Round::zoomed(seen);
                        let zooming = Settling {
                            lock,
                            quick: None,
                            held_for_save: settle_for_save,
                        };
                        ai.lend_others(unified::lend_others([
                            &mut masks_ai,
                            &mut people_ai,
                            &mut set_ai,
                        ]));
                        let (outcome, _) = develop_round(
                            f,
                            &due.edit,
                            turn,
                            generation,
                            &mut base,
                            &mut ai,
                            (cache.as_ref(), lenses.as_deref()),
                            &mut gpu,
                            &deliver,
                            &mut round,
                            &zooming,
                        );
                        unified::take_others(
                            ai.take_others(),
                            [&mut masks_ai, &mut people_ai, &mut set_ai],
                        );
                        if matches!(outcome, Outcome::Failed { .. }) && round.gave_way {
                            whole_due = Some(due);
                            return;
                        }
                        // The tiles it did not sharpen as the picture on
                        // screen had them, not unsharpened.
                        if let (
                            Outcome::Developed {
                                image: Developed::Texture(onto),
                                ..
                            },
                            Some(from),
                            Some(quick),
                            Some(ctx),
                        ) = (&outcome, &on_screen, &round.quick, gpu.as_ref())
                        {
                            super::seen::keep_outside(ctx, from, onto, quick);
                        }
                        // One that failed leaves the picture on screen,
                        // and its develop in hand, as a failed settle does.
                        if matches!(outcome, Outcome::Developed { .. }) {
                            shown = ShownTexture::of(&due.edit, turn, &outcome, base.as_ref()).map(
                                |s| ShownTexture {
                                    quick: round.quick.is_some(),
                                    ..s
                                },
                            );
                            developed = Some(generation);
                        }
                        whole_due = round
                            .quick
                            .filter(|_| matches!(outcome, Outcome::Developed { .. }))
                            .map(|quick| WholeDue { quick, ..due });
                        deliver(outcome);
                        return;
                    }
                    // On the way out the settle is made for the save
                    // that waits on it and gives way to nothing, as the
                    // inline settle at an open: a newer develop is
                    // never picked once the editor leaves, and giving
                    // way to it would only run the settle again until
                    // the stop's wait ran out.
                    let settling = Settling {
                        lock,
                        quick: Some(due.quick),
                        held_for_save: settle_for_save,
                    };
                    let hold: &dyn crate::walk::Hold = if stopping {
                        &crate::walk::NoHold
                    } else {
                        &settling
                    };
                    #[cfg(test)]
                    SETTLE_COUNTS.add(0);
                    let mut round = Round::settle();
                    #[cfg(test)]
                    let fails = {
                        let mut q = lock.lock().expect("worker queue");
                        let asked = q.settle_fails_by_test.take();
                        let fails = asked.is_some();
                        q.mask_picture = asked.or(q.mask_picture.take());
                        fails
                    };
                    #[cfg(not(test))]
                    let fails = false;
                    ai.lend_others(unified::lend_others([
                        &mut masks_ai,
                        &mut people_ai,
                        &mut set_ai,
                    ]));
                    let (outcome, _) = if fails {
                        (
                            Outcome::Failed {
                                generation,
                                message: "a test's settle".into(),
                            },
                            None,
                        )
                    } else {
                        develop_round(
                            f,
                            &due.edit,
                            turn,
                            generation,
                            &mut base,
                            &mut ai,
                            (cache.as_ref(), lenses.as_deref()),
                            &mut gpu,
                            &deliver,
                            &mut round,
                            hold,
                        )
                    };
                    unified::take_others(
                        ai.take_others(),
                        [&mut masks_ai, &mut people_ai, &mut set_ai],
                    );
                    // Given way: to a newer develop, which takes its
                    // place, or to a view that needs more iterations,
                    // which the settle's next go sharpens first.
                    if matches!(outcome, Outcome::Failed { .. }) && round.gave_way {
                        #[cfg(test)]
                        SETTLE_COUNTS.add(1);
                        whole_due = Some(due);
                        return;
                    }
                    // A settle that failed leaves the first round of its
                    // generation on screen and its base as it was: that
                    // round's texture is still the one shown, and the
                    // refined masks' picture is still asked of it.
                    if matches!(outcome, Outcome::Developed { .. }) {
                        shown = ShownTexture::of(&due.edit, turn, &outcome, base.as_ref());
                        developed = Some(generation);
                    } else {
                        tracing::warn!(
                            "the settle of develop {generation} failed; its first round stays"
                        );
                    }
                    deliver(outcome);
                }
            }
            Job::DevelopAside {
                edit,
                generation,
                turn: wanted,
                of,
            } => {
                let held = holds(failed_open.as_ref(), opened_path.as_deref(), of.as_ref());
                if let Holds::Failed(message) = held {
                    deliver(Outcome::Failed {
                        generation,
                        message: message.to_string(),
                    });
                } else if held == Holds::Other {
                    not_held(of.as_ref(), opened_path.as_deref());
                } else if let Some(f) = &input {
                    ai.clear_shorts();
                    ai.lend_others(unified::lend_others([
                        &mut masks_ai,
                        &mut people_ai,
                        &mut set_ai,
                    ]));
                    let outcome = develop_aside(
                        f,
                        &edit,
                        wanted % 4,
                        generation,
                        base.as_ref(),
                        &mut ai,
                        (cache.as_ref(), lenses.as_deref()),
                        &mut gpu,
                        &deliver,
                        &Newer(lock),
                    );
                    unified::take_others(
                        ai.take_others(),
                        [&mut masks_ai, &mut people_ai, &mut set_ai],
                    );
                    if let Some(outcome) = outcome {
                        deliver(outcome);
                    }
                }
            }
            // The next of the open frame's fills: a develop of the same
            // edit from before its retouch, the fill made, the rest left
            // for the rounds after, and its picture delivered as the
            // develop's own.
            Job::Fill { generation } => {
                if let (Some(due), Some(f)) = (fills_due.take(), &input)
                    && due.generation == generation
                {
                    turn = due.turn;
                    tracing::info!(
                        "the fill round begins: {} fill(s) ahead, generation {generation}",
                        due.left
                    );
                    // A learned pair resting beside the frame goes before
                    // a model asks for its room, freed here: the memory
                    // free is read next, and sizes the removal.
                    if let Some(b) = base.as_mut() {
                        drop(b.kept.drop_rested_pair());
                    }
                    // The remove keeps its UNet for the fill after this.
                    ai.fills_queued(due.left > 1);
                    // Its way fitted to what is free beside the editor,
                    // and the shelf's oldest bases let go for a removal
                    // still short, on unified memory: the remove reads
                    // the machine once it is loaded, so the first fill's
                    // is fitted too.
                    let here = unified::Here::of(here_by_test);
                    let beside = unified::beside_of(
                        here.fill_ram(),
                        opened_path.as_deref(),
                        unified::kept_frame(base.as_ref()),
                        shelf.as_ref(),
                        gpu.as_ref(),
                    );
                    // The learned pair of a frame with its denoiser on goes
                    // too, before any of the shelf's bases, where the room
                    // is short of it and the removal.
                    unified::let_go_pair(
                        base.as_mut(),
                        &due.edit,
                        here.or_by(gpu.as_ref()),
                        beside,
                    );
                    ai.set_fill_room(beside);
                    ai.set_fill_available(unified::available_now(available_by_test));
                    let lent = Arc::new(Mutex::new(shelf.take()));
                    ai.set_shelf_let_go(Some(unified::shelf_let_go(&lent, opened_path.clone())));
                    lent_shelf = Some(lent);
                    let mut round = Round::next(due.round.ahead);
                    ai.clear_shorts();
                    // Asked again after the card was given back across
                    // the models, a removal still short of 1024 runs at
                    // 512 in this round; cleared after, as below.
                    ai.set_fill_fallback(asked_again);
                    // A removal short of the card may have the engine
                    // let go of what a develop makes again, as the open
                    // frame's masks may; cleared after, and after a
                    // panic (`open_frame_masks_done`). Never the CPU.
                    let release = gpu.as_ref().map(card_release);
                    #[cfg(test)]
                    let release =
                        release.or_else(|| fills_release_by_test.clone().map(|r| r.release()));
                    ai.set_card_release(release);
                    // A fill whose patch a newer develop of the frame no
                    // longer has (a reset, an undo) is given up between
                    // its parts, rather than hold the window to work
                    // nobody asks for. For any other a removal is put
                    // aside between its UNet calls, to go on after; LaMa's
                    // fill, short and with no such place, is waited for.
                    let asked = Arc::clone(&queue);
                    ai.set_fill_wanted(Some(Arc::new(move |patch| still_wanted(&asked.0, patch))));
                    let asked = Arc::clone(&queue);
                    ai.set_fill_pauses(Some(Arc::new(move |made| waits_on_fill(&asked.0, made))));
                    // The frame's depth first, which this round's walk
                    // reads from the cache.
                    if due.depth {
                        super::depth::round(&mut ai, &due.edit, turn, &mut |ai| {
                            give_back(ai, [&mut people_ai, &mut set_ai, &mut masks_ai], true, lock);
                        });
                        // The thumbnails the reduced develop made without
                        // it are made again with it.
                        if let Some(file) = ai.open_file().map(std::path::Path::to_path_buf)
                            && ai.develop_depth_cached(&file, &due.edit, turn).is_some()
                        {
                            for frame in edited.depth_arrived(&file) {
                                deliver(Outcome::EditedKept { frame });
                            }
                        }
                    }
                    // The worker's other models, idle on this thread
                    // through the fills, lent to it so what keeps ONNX
                    // Runtime's context alive is read and let go across
                    // them; back after, and after a panic. Lent after the
                    // depth's round, whose give-back takes them as its own.
                    let others = unified::lend_others([&mut masks_ai, &mut people_ai, &mut set_ai]);
                    ai.lend_others(others);
                    let (mut outcome, _) = develop_round(
                        f,
                        &due.edit,
                        turn,
                        generation,
                        &mut base,
                        &mut ai,
                        (cache.as_ref(), lenses.as_deref()),
                        &mut gpu,
                        &deliver,
                        &mut round,
                        &Newer(lock),
                    );
                    ai.set_card_release(None);
                    ai.set_fill_wanted(None);
                    ai.set_fill_pauses(None);
                    let aside = ai.take_fill_put_aside();
                    asides = if aside { asides + 1 } else { 0 };
                    ai.set_fill_fallback(false);
                    ai.set_fill_room(None);
                    ai.set_fill_available(None);
                    unified::take_others(
                        ai.take_others(),
                        [&mut masks_ai, &mut people_ai, &mut set_ai],
                    );
                    ai.set_shelf_let_go(None);
                    if let Some(lent) = lent_shelf.take() {
                        shelf = unified::take_lent(&lent);
                    }
                    #[cfg(test)]
                    {
                        let mut q = lock.lock().expect("worker queue");
                        q.ran_at_by_test.append(&mut ai.ran_at_by_test);
                        q.rooms_by_test.append(&mut ai.rooms_by_test);
                    }
                    // Given way to a newer develop in the making of its
                    // highlight fill, or of a fill that develop no longer
                    // has: nothing kept, nothing delivered,
                    // and the newer develop's rounds take over. One put
                    // aside is still due: after the Original's develop
                    // aside no other lists it.
                    if round.gave_way {
                        if aside {
                            fills_due = Some(FillsDue {
                                depth: false,
                                ..due
                            });
                        }
                        return;
                    }
                    // The fills still ahead, before a queue that ends
                    // stuck lets them go: what one asked again has left.
                    let ahead = match &outcome {
                        Outcome::Developed { fills, .. } => fills.pending.len(),
                        _ => 0,
                    };
                    fills_due = FillsDue::after(
                        &mut outcome,
                        &due.edit,
                        turn,
                        round,
                        Some(due.left),
                        base.as_mut(),
                    );
                    let ended = fills_due.is_none();
                    if ended {
                        ai.release_fills();
                    }
                    // Under the window's loan the picture goes to the
                    // window in memory: a texture of the frame's size
                    // would hold the card the next removal reads until
                    // the window got round to reading it back.
                    if ai.window_lent()
                        && let Some(ctx) = gpu.as_ref()
                    {
                        picture_to_memory(ctx, &mut outcome);
                    }
                    // The picture the corners are made of, where no
                    // texture is left of it here: whether or not they
                    // are to be filled now, since turning that on is a
                    // change of the geometry, with no develop after it.
                    if ended
                        && let Outcome::Developed {
                            image: Developed::Halves(halves),
                            settles,
                            ..
                        } = &outcome
                        && let Some(b) = base.as_mut()
                    {
                        b.for_edges = Some(halves.clone());
                        // And a film's print, which a save's pictures are
                        // made of, with no texture left to read; the
                        // picture before it goes, as where the CPU
                        // printed it with a device lent.
                        if gpu.is_some() && b.meta.source.is_film() && !settles {
                            b.kept.take_working(crate::stages::Keep::Developed);
                            b.printed = Some(halves.clone());
                        }
                    }
                    shown = ShownTexture::of(&due.edit, turn, &outcome, base.as_ref());
                    after_develop(
                        lock,
                        masks::to_ask_again(&due.edit, base.as_ref(), &ai),
                        opened_path.as_deref(),
                        Instant::now(),
                    );
                    developed = matches!(outcome, Outcome::Developed { .. }).then_some(generation);
                    deliver(outcome);
                    // The last fill's picture is on its way: the card
                    // given back, a queue of one included, or across the
                    // worker's models after a fill it was short of.
                    let gave = ask_fills_again(
                        &mut ai,
                        [&mut people_ai, &mut set_ai, &mut masks_ai],
                        lock,
                        &mut asked_again,
                        &mut fills_due,
                        FillsDue {
                            edit: due.edit.clone(),
                            turn,
                            generation,
                            round: Round::next(round.ahead),
                            left: ahead.max(1),
                            highlight: false,
                            depth: false,
                        },
                    );
                    // On unified memory, once the round is over and no
                    // fill asked again, the remove's sessions let go on
                    // the system's real pressure alone; never while an
                    // export is under way.
                    let beside = unified::unified_beside(
                        unified::Here::of(here_by_test),
                        opened_path.as_deref(),
                        unified::kept_frame(base.as_ref()),
                        shelf.as_ref(),
                        gpu.as_ref(),
                    )
                    .filter(|_| fills_due.is_none() && set_ai.is_none());
                    if beside.is_some() && lock.lock().expect("worker queue").exports.is_empty() {
                        unified::give_back_after_fills(
                            &mut ai,
                            [&mut people_ai, &mut set_ai, &mut masks_ai],
                            beside,
                            crate::ai::Moment::RoundOver(unified::available_now(available_by_test)),
                            lock,
                        );
                    }
                    if !gave && ended {
                        give_back(
                            &mut ai,
                            [&mut people_ai, &mut set_ai, &mut masks_ai],
                            false,
                            lock,
                        );
                    }
                }
            }
            Job::Mask { key, shape, model } => {
                ai.clear_shorts();
                if matches!(shape, Shape::Part { .. }) {
                    picking = false;
                }
                let status = match &shape {
                    Shape::Part { route, .. } => crate::ai::part_on_cpu(route),
                    _ => crate::ai::part_on_cpu(&greycard_edit::mask::Route::Whole),
                };
                open_frame_masks(
                    &mut ai,
                    gpu.as_ref(),
                    &deliver,
                    Some(key),
                    opened_path.clone(),
                    status,
                );
                lent_shelf = unified::lend_mask_room(
                    &mut ai,
                    &mut shelf,
                    base.as_mut(),
                    shape.is_learned() || shape.is_depth(),
                    (unified::Here::of(here_by_test), gpu.as_ref()),
                    opened_path.clone(),
                );
                if lent_shelf.is_some() {
                    // Their sessions count, and go where it is short.
                    ai.lend_others(unified::lend_others([
                        &mut masks_ai,
                        &mut people_ai,
                        &mut set_ai,
                    ]));
                }
                if matches!(shape, Shape::Object { .. }) {
                    let (told, file) = (deliver.clone(), opened_path.clone());
                    let (of, wanted, asks) = (shape.clone(), shape.clone(), queue.clone());
                    ai.set_on_the_way(Some(crate::ai::OnTheWay {
                        so_far: Box::new(move |raster, whole| {
                            told(Outcome::MaskSoFar {
                                key,
                                shape: of.clone(),
                                file: file.clone(),
                                raster: Arc::new(raster),
                                whole,
                            })
                        }),
                        stop: Box::new(move || {
                            let q = asks.0.lock().expect("worker queue");
                            super::masks::no_longer(&q, key, &wanted)
                        }),
                    }));
                }
                let asked = shape.clone();
                let outcome = match &base {
                    // The frame's depth map, under its made fills.
                    Some(b) if shape.is_depth() => {
                        let frame = (b.image.width, b.image.height);
                        let fills =
                            masks::retouched_of(b, None).map(|retouched| crate::ai::Fills {
                                retouched,
                                base: &b.image,
                                edit: &b.edit,
                                kind: b.meta.source,
                            });
                        let under = fills
                            .and_then(|f| crate::ai::fills_print(f.retouched))
                            .map(|p| p.0);
                        let made = match opened_path.as_deref() {
                            Some(file) => ai
                                .depth_map(file, frame, &b.edit, b.turn, fills)
                                .inspect(|_| ai.gave_depth(file, &b.edit, b.turn, under)),
                            None => Err("no file open".into()),
                        };
                        match made {
                            Ok(made) => Outcome::Depth {
                                key,
                                file: opened_path.clone(),
                                map: made.map,
                                made_for: crate::ai::DepthFor::of(
                                    opened_version.clone(),
                                    &b.edit,
                                    b.turn,
                                ),
                                provider: made.provider.map(|p| p.label()),
                                seconds: made.seconds,
                            },
                            Err(message) => Outcome::MaskFailed {
                                key,
                                shape,
                                file: opened_path.clone(),
                                message,
                            },
                        }
                    }
                    Some(b) => {
                        ai.frame_curve(b.meta.own_curve.clone());
                        match ai.raster_retouched(
                            b.base(),
                            &b.image,
                            masks::retouched_of(b, None),
                            &b.edit,
                            b.meta.source,
                            b.turn,
                            key,
                            &shape,
                            model,
                        ) {
                            Ok((made, print)) => {
                                ai.answered(key, b.turn, &shape, model, print, b.print, &made);
                                Outcome::Mask {
                                    key,
                                    shape,
                                    file: opened_path.clone(),
                                    raster: made.raster,
                                    provider: made.provider.map(|p| p.label()),
                                    seconds: made.seconds,
                                    note: made.note,
                                    part: made.part,
                                }
                            }
                            Err(message) => Outcome::MaskFailed {
                                key,
                                shape,
                                file: opened_path.clone(),
                                message,
                            },
                        }
                    }
                    None => Outcome::MaskFailed {
                        key,
                        shape,
                        file: opened_path.clone(),
                        message: "nothing developed yet".into(),
                    },
                };
                open_frame_masks_done(&mut ai);
                unified::take_others(
                    ai.take_others(),
                    [&mut masks_ai, &mut people_ai, &mut set_ai],
                );
                unified::take_mask_room(&mut ai, &mut lent_shelf, &mut shelf, base.as_mut());
                // One stopped for another asked in its place failed at
                // nothing: the other answers.
                let stopped = matches!(outcome, Outcome::MaskFailed { .. })
                    && super::masks::no_longer(&lock.lock().expect("worker queue"), key, &asked);
                if stopped {
                    tracing::info!("mask: the {} mask at {key:?} stopped", asked.name());
                } else {
                    deliver(outcome);
                }
                // A mask the card was short of, made on the CPU: given
                // back across the worker's models, so the next run
                // finds the room.
                if ai.take_mask_short() {
                    give_back(
                        &mut ai,
                        [&mut people_ai, &mut set_ai, &mut masks_ai],
                        true,
                        lock,
                    );
                }
            }
            Job::MasksFor(frame) => {
                let ai = masks_ai.get_or_insert_with(|| fresh_ai(&test_store));
                // Given way between two shapes to a develop, a save or a
                // frame opened: the rest is made after, from the front.
                // The editor stopping has it give way before the first.
                let waiting = |begun: bool| {
                    let q = lock.lock().expect("worker queue");
                    q.stopping
                        || begun
                            && (q.develop.is_some() || !q.keeps.is_empty() || edited.any_open())
                };
                // The depth model is held from frame to frame while the
                // queue drains (a paste onto many frames), let go once
                // it is empty or gives way; a card the editor needs
                // gives it back with the rest (§421, `drop_sessions`).
                ai.keep_depth(true);
                // The window's row for these: this frame and those
                // behind it.
                let behind = lock.lock().expect("worker queue").masks_for.len();
                deliver(Outcome::MasksWaiting {
                    frames: behind + 1,
                    held: false,
                });
                let made = masks_for(&frame, ai, lenses.as_deref(), &waiting);
                // Given way to the editor: let go too, the user's work
                // may want the card for longer than the queue waits.
                if made == MasksMade::GaveWay
                    || lock.lock().expect("worker queue").masks_for.is_empty()
                {
                    ai.keep_depth(false);
                }
                match made {
                    MasksMade::All => {
                        if let Some(b) = &background {
                            b.reducer.masks_done(&frame, true);
                        }
                        deliver(Outcome::EditedKept { frame });
                    }
                    // A frame tried and found wanting stays so until a
                    // model is fetched: asked again now, it would be
                    // decoded and developed again for the same answer.
                    // Notify the UI so a visible Compare tile clears
                    // Developing and shows an error toast.
                    MasksMade::Short => {
                        if let Some(b) = &background {
                            b.reducer.masks_done(&frame, false);
                        }
                        // Trigger a re-check in case the edit changed
                        // while masks ran.
                        deliver(Outcome::EditedKept {
                            frame: frame.clone(),
                        });
                        // The masks of an older edit are no failure of
                        // the current one.
                        let failed = background
                            .as_ref()
                            .is_none_or(|b| b.reducer.failed_now(&edited, &frame));
                        deliver(Outcome::EditedFailed {
                            frame,
                            error: failed.then(|| "its learned masks could not be made".into()),
                        });
                    }
                    MasksMade::GaveWay => {
                        lock.lock()
                            .expect("worker queue")
                            .masks_for
                            .push_front(frame);
                    }
                }
                // Those left wait on the editor when this one gave way
                // or a frame was opened meanwhile: the loop takes none
                // up until it is closed.
                let left = lock.lock().expect("worker queue").masks_for.len();
                deliver(Outcome::MasksWaiting {
                    frames: left,
                    held: left > 0 && (made == MasksMade::GaveWay || edited.any_open()),
                });
                if left == 0 {
                    masks_ai = None;
                }
            }
            Job::People => {
                picking = true;
                ai.clear_shorts();
                open_frame_masks(
                    &mut ai,
                    gpu.as_ref(),
                    &deliver,
                    None,
                    opened_path.clone(),
                    crate::ai::part_on_cpu(&greycard_edit::mask::Route::Whole),
                );
                lent_shelf = unified::lend_mask_room(
                    &mut ai,
                    &mut shelf,
                    base.as_mut(),
                    true,
                    (unified::Here::of(here_by_test), gpu.as_ref()),
                    opened_path.clone(),
                );
                if lent_shelf.is_some() {
                    // Their sessions count, and go where it is short.
                    ai.lend_others(unified::lend_others([
                        &mut masks_ai,
                        &mut people_ai,
                        &mut set_ai,
                    ]));
                }
                let people = match &base {
                    Some(b) => ai
                        .people(b.stamp, &b.image, b.meta.source, b.turn)
                        .map(|(found, provider, seconds)| (found, provider.label(), seconds)),
                    None => Err("nothing developed yet".into()),
                };
                open_frame_masks_done(&mut ai);
                unified::take_others(
                    ai.take_others(),
                    [&mut masks_ai, &mut people_ai, &mut set_ai],
                );
                unified::take_mask_room(&mut ai, &mut lent_shelf, &mut shelf, base.as_mut());
                deliver(Outcome::People {
                    file: opened_path.clone(),
                    people,
                });
                if ai.take_mask_short() {
                    give_back(
                        &mut ai,
                        [&mut people_ai, &mut set_ai, &mut masks_ai],
                        true,
                        lock,
                    );
                }
            }
            Job::Landscape => {
                ai.clear_shorts();
                open_frame_masks(
                    &mut ai,
                    gpu.as_ref(),
                    &deliver,
                    None,
                    opened_path.clone(),
                    crate::ai::part_on_cpu(&greycard_edit::mask::Route::Whole),
                );
                lent_shelf = unified::lend_mask_room(
                    &mut ai,
                    &mut shelf,
                    base.as_mut(),
                    true,
                    (unified::Here::of(here_by_test), gpu.as_ref()),
                    opened_path.clone(),
                );
                if lent_shelf.is_some() {
                    // Their sessions count, and go where it is short.
                    ai.lend_others(unified::lend_others([
                        &mut masks_ai,
                        &mut people_ai,
                        &mut set_ai,
                    ]));
                }
                let offers = match &base {
                    Some(b) => {
                        ai.frame_curve(b.meta.own_curve.clone());
                        ai.landscape(b.stamp, &b.image, &b.edit, b.meta.source)
                            .map(|(found, provider, seconds)| (found, provider.label(), seconds))
                    }
                    None => Err("nothing developed yet".into()),
                };
                open_frame_masks_done(&mut ai);
                unified::take_others(
                    ai.take_others(),
                    [&mut masks_ai, &mut people_ai, &mut set_ai],
                );
                unified::take_mask_room(&mut ai, &mut lent_shelf, &mut shelf, base.as_mut());
                deliver(Outcome::Landscape {
                    file: opened_path.clone(),
                    offers,
                });
                if ai.take_mask_short() {
                    give_back(
                        &mut ai,
                        [&mut people_ai, &mut set_ai, &mut masks_ai],
                        true,
                        lock,
                    );
                }
            }
            Job::MaskPicture { edit, generation } => {
                // An ask behind a newer develop is that develop's to
                // answer, which makes its own picture.
                let current = developed == Some(generation);
                let picture = base
                    .as_mut()
                    .filter(|_| current)
                    .and_then(|b| super::masks::picture_for(b, &edit));
                deliver(Outcome::MaskPicture {
                    generation,
                    picture,
                });
            }
            Job::Edges {
                reach,
                generation,
                again,
            } => {
                ai.clear_shorts();
                // An ask behind a newer develop is asked again when that
                // lands.
                let mut made = Err(crate::ai::NoFill::GivenUp);
                if developed == Some(generation)
                    && let Some(b) = base.as_mut()
                {
                    if again {
                        ai.try_edges_again();
                    }
                    // Freed here, as for a fill's round.
                    drop(b.kept.drop_rested_pair());
                    // Beside what is open, the shelf and the card let go
                    // of as a fill's round has them.
                    ai.set_fill_room(unified::beside_of(
                        unified::Here::of(here_by_test).fill_ram(),
                        opened_path.as_deref(),
                        unified::kept_frame(Some(&*b)),
                        shelf.as_ref(),
                        gpu.as_ref(),
                    ));
                    ai.set_fill_available(unified::available_now(available_by_test));
                    let lent = Arc::new(Mutex::new(shelf.take()));
                    ai.set_shelf_let_go(Some(unified::shelf_let_go(&lent, opened_path.clone())));
                    lent_shelf = Some(lent);
                    ai.set_card_release(gpu.as_ref().map(card_release));
                    let others = unified::lend_others([&mut masks_ai, &mut people_ai, &mut set_ai]);
                    ai.lend_others(others);
                    // Given up for a develop, which replaces the picture,
                    // for corners asked at another reach, and as the
                    // editor stops.
                    let asked = Arc::clone(&queue);
                    let wanted = Arc::new(move || {
                        let q = asked.0.lock().expect("worker queue");
                        !q.stopping && q.develop.is_none() && q.edges.is_none()
                    });
                    made =
                        super::edges::make(b, shown.as_ref(), gpu.as_ref(), &mut ai, reach, wanted);
                    ai.set_card_release(None);
                    ai.set_fill_room(None);
                    ai.set_fill_available(None);
                    unified::take_others(
                        ai.take_others(),
                        [&mut masks_ai, &mut people_ai, &mut set_ai],
                    );
                    ai.set_shelf_let_go(None);
                    if let Some(lent) = lent_shelf.take() {
                        shelf = unified::take_lent(&lent);
                    }
                    edged = !matches!(made, Err(crate::ai::NoFill::GivenUp));
                }
                deliver(Outcome::Edges {
                    generation,
                    reach,
                    edges: made,
                });
                if ai.take_mask_short() {
                    give_back(
                        &mut ai,
                        [&mut people_ai, &mut set_ai, &mut masks_ai],
                        true,
                        lock,
                    );
                }
            }
            Job::Fetch { .. }
            | Job::FetchRuntime { .. }
            | Job::FetchLenses
            | Job::FetchFilm { .. }
            | Job::Gpu
            | Job::Thumbnail { .. }
            | Job::CachedThumbnail { .. }
            | Job::ExportSet { .. }
            | Job::ExportFrame { .. }
            | Job::PersonOn(_)
            | Job::Keep { .. } => {
                unreachable!(
                    "fetches and thumbnails run on threads of their own; the device, a set's frames, a save and a person looked for are taken above"
                )
            }
        }));
        if held.is_ok() {
            fill_redo = None;
        }
        // A mask that panicked with the frame's pair lent: it goes with
        // the base, below.
        drop(ai.take_pair());
        // A round that panicked with the shelf lent has it back.
        if let Some(lent) = lent_shelf.take() {
            ai.set_shelf_let_go(None);
            ai.set_fill_room(None);
            ai.set_fill_available(None);
            shelf = unified::take_lent(&lent);
        }
        // And the worker's other models lent to it.
        unified::take_others(
            ai.take_others(),
            [&mut masks_ai, &mut people_ai, &mut set_ai],
        );
        if let Err(payload) = held {
            fills_due = None;
            whole_due = None;
            ai.release_fills();
            // A mask's or a fill's job that panicked leaves nothing of
            // its own behind for a develop's or a save's masks or fills
            // to call, nor a mask's choice of the CPU.
            open_frame_masks_done(&mut ai);
            give_back(
                &mut ai,
                [&mut people_ai, &mut set_ai, &mut masks_ai],
                false,
                lock,
            );
            lost_seen |= says_lost(&panic_message(payload.as_ref()));
            // The base in hand is not trusted; the shelf's stay, as
            // after a panic in a set's frame.
            discard_base(&mut base, gpu.as_ref());
            shown = None;
            // The next stamp restarts with the base; what was cached
            // under the old ones goes with them.
            ai.forget(opened_path.clone());
            let message = panic_message(payload.as_ref());
            // An open that panicked before its file was the worker's is
            // a failed open of that file, as one whose read failed.
            if let Some(path) = opening.filter(|p| opened_path.as_ref() != Some(p)) {
                landed = None;
                lock.lock().expect("worker queue").landed = None;
                failed_open = Some((path, super::panicked(&message)));
            }
            if let Some(outcome) = blame.outcome(message) {
                deliver(outcome);
            }
        }
        if developing {
            rested = edited.touch_at_rest(began).filter(|_| only_opened);
            if let Some(b) = &background {
                b.hold(false);
            }
        }
        // A save that was waiting for this develop, or for its corners: its
        // pictures now.
        if (developing || edged)
            && let Some(keep) = pending.take()
        {
            let hand = InHand {
                opened: opened_path.as_deref(),
                file: opened_file.as_ref(),
                shown: shown.as_ref(),
                base: base.as_mut(),
                gpu: gpu.as_ref(),
                lenses: lenses.as_deref(),
            };
            pending = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                keep_open(
                    keep,
                    false,
                    hand,
                    &mut ai,
                    &edited,
                    background.as_deref().map(|b| &*b.reducer),
                    &deliver,
                )
            }))
            .unwrap_or(None);
        }
        // No settle, no fill's round, and no develop to come (the settle
        // landed, a develop had none, the frame was left, or a job
        // failed): the picture on screen is the edit's at rest, and what
        // the context keeps only through an interaction goes. A slider
        // drag keeps it from its first develop to its last one's settle,
        // or to its last develop where none has a settle.
        if whole_due.is_none()
            && fills_due.is_none()
            && let Some(g) = &gpu
            && lock.lock().expect("worker queue").develop.is_none()
        {
            g.at_rest();
            if let Some(b) = base.as_mut() {
                b.kept.at_rest(g);
            }
        }
    }
}

/// The open frame's body and shot, for a look at the profile folder
/// behind its open ([`LensLook::ask`]): kept on the queue so the window
/// can ask one again ([`super::Worker::look_at_lens_profiles`]).
#[derive(Clone)]
pub(super) struct LensLook {
    lenses: Option<Arc<greycard_lens::Database>>,
    make: String,
    model: String,
    shot: greycard_core::raw::Shot,
    raw: bool,
    /// The open's generation, which the window takes the list for.
    generation: u64,
}

impl LensLook {
    pub(super) fn of(
        lenses: Option<Arc<greycard_lens::Database>>,
        (make, model, shot, raw): crate::lens::Identity,
        generation: u64,
    ) -> Self {
        Self {
            lenses,
            make: make.to_string(),
            model: model.to_string(),
            shot: shot.clone(),
            raw,
            generation,
        }
    }

    /// A look at the profile folder off the caller's thread, walking it
    /// again when `force` is set: the rows shown came from the listing
    /// of generation `used` (none for none held), so a look ending with
    /// another (a profile added, removed, or rewritten since, or the
    /// start's walk landing after the open) is another list, said as
    /// [`Outcome::LensOptions`] for the open, with `chosen` among them.
    pub(super) fn ask(
        self,
        chosen: &greycard_edit::LensChoice,
        used: Option<u64>,
        force: bool,
        deliver: &Deliver,
    ) {
        let Some(dir) = greycard_edit_io::profiles::store_dir() else {
            return;
        };
        let (chosen, deliver, profiles) = (chosen.clone(), deliver.clone(), dir.clone());
        greycard_lens::lcp::look_in(
            &dir,
            force,
            Box::new(move |listing| {
                if used == Some(listing.generation) {
                    return;
                }
                let options = crate::lens::options_from(
                    self.lenses.as_deref(),
                    (&self.make, &self.model, &self.shot, self.raw),
                    Some(&profiles),
                    &listing.entries,
                    &chosen,
                );
                deliver(Outcome::LensOptions {
                    generation: self.generation,
                    options,
                });
            }),
        );
    }
}

/// A develop sent for another file than the one in hand, which the
/// window does not send (`edit::develops_here`): made, it would be a
/// picture of the wrong file under this one's name, so it is left.
fn not_held(of: Option<&super::DevelopOf>, opened: Option<&std::path::Path>) {
    tracing::warn!(
        "a develop of {} left: the file in hand is {}",
        of.map_or_else(String::new, |o| file_label(&o.0)),
        opened.map_or_else(|| "none".to_string(), file_label)
    );
}

/// A newer open or develop of the window's, which a round making the
/// highlight fill gives way to. A develop aside does not: it leaves the
/// fills due as they are. A round making other fills, and an aside, give
/// way to the editor stopping alone ([`crate::walk::Leaving`]).
pub(super) struct Newer<'a>(pub &'a Mutex<Queue>);

/// Whether `patch`'s fill, being made, is still in the edit the window
/// last asked for: no develop waits, or the one that does has it too.
/// An open of another frame leaves LaMa's fill to finish, which is kept
/// for the frame's return, and has a removal put aside
/// ([`waits_on_fill`]). None is once the editor is leaving.
pub(super) fn still_wanted(queue: &Mutex<Queue>, patch: &greycard_edit::retouch::Patch) -> bool {
    let q = queue.lock().expect("worker queue");
    if q.stopping {
        return false;
    }
    match &q.develop {
        Some(Job::Develop { edit, .. } | Job::DevelopHeld { edit, .. }) => {
            edit.retouch.enabled
                && edit.retouch.patches.iter().any(|p| {
                    p.id == patch.id && p.seed == patch.seed && crate::ai::same_fill(p, patch)
                })
        }
        _ => true,
    }
}

/// Whether a develop waits on the removal in hand, which has made `made`
/// UNet calls since it was begun or gone on with. For a develop of the
/// frame it makes one before it is put aside, so it ends however often
/// one is asked for; for another frame's open it makes none, as nobody
/// looks at it any more.
pub(super) fn waits_on_fill(queue: &Mutex<Queue>, made: usize) -> bool {
    match &queue.lock().expect("worker queue").develop {
        Some(Job::Open { .. }) => true,
        Some(Job::Develop { .. } | Job::DevelopHeld { .. } | Job::DevelopAside { .. }) => made > 0,
        _ => false,
    }
}

/// How long the editor is quiet before a fill put aside `asides` times in
/// a row goes on: none for one that was not, [`super::keep::QUIET`] after
/// the first, and twice as long after each from there, to eight times it,
/// as a neighbor's prefetch waits. Where the card does not hold the UNet
/// each going on opens it again, seconds that a develop asked for
/// meanwhile waits out: someone who edits every few seconds would wait
/// more in all than for the fill run through.
pub(super) fn aside_quiet(asides: u32) -> std::time::Duration {
    match asides {
        0 => std::time::Duration::ZERO,
        n => super::keep::QUIET * (1 << (n - 1).min(3)),
    }
}

impl Newer<'_> {
    fn asked(&self) -> bool {
        #[allow(unused_mut)]
        let mut q = self.0.lock().expect("worker queue");
        // A test's develop, sent as the round asks its first.
        #[cfg(test)]
        if let Some(job) = q.develop_on_fill_ask.take() {
            q.develop = Some(job);
        }
        q.stopping
            || matches!(
                q.develop,
                Some(Job::Open { .. } | Job::Develop { .. } | Job::DevelopHeld { .. })
            )
    }
}

impl crate::walk::Hold for Newer<'_> {
    fn give_way(&self, _next: &crate::stages::Stage) -> bool {
        self.asked()
    }

    fn give_way_inside(&self, _stage: &crate::stages::Stage) -> bool {
        self.asked()
    }

    fn leaving(&self) -> bool {
        self.0.lock().expect("worker queue").stopping
    }
}

/// How many settles began their whole walk, how many gave way in it,
/// and how many first rounds a zoom in asked for: for the pan's
/// measurement.
#[cfg(test)]
pub(super) struct SettleCounts([std::sync::atomic::AtomicUsize; 3]);

#[cfg(test)]
impl SettleCounts {
    fn add(&self, i: usize) {
        self.0[i].fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    }

    pub(super) fn each(&self) -> [usize; 3] {
        self.0
            .each_ref()
            .map(|c| c.load(std::sync::atomic::Ordering::Relaxed))
    }
}

#[cfg(test)]
pub(super) static SETTLE_COUNTS: SettleCounts =
    SettleCounts([const { std::sync::atomic::AtomicUsize::new(0) }; 3]);

/// The develop on screen sharpened only as far as the window showed
/// it: what the settle walks.
pub(super) struct WholeDue {
    edit: Edit,
    turn: u8,
    generation: u64,
    /// What the picture on screen sharpened.
    quick: super::seen::Quick,
    /// The Original is up: the settle is not made, unless the frame is
    /// left or the editor closes with a save waiting on it.
    parked: bool,
}

/// Whether the save waiting, `pending`, is of the develop `due` is the
/// settle of: then the settle is made before it is let go.
fn save_waits(
    pending: Option<&Keep>,
    due: &WholeDue,
    base: Option<&FrameKept>,
    lenses: Option<&greycard_lens::Database>,
) -> bool {
    let (Some(keep), Some(b)) = (pending, base) else {
        return false;
    };
    keep.turn == due.turn
        && crate::stages::same_develop(&due.edit, &keep.edit, &b.facts_at(keep.turn), lenses)
}

/// The settle's hold: it gives way to a develop or an aside of the
/// frame (a save waiting on it then waits for the newer develop's, or
/// is let go for another edit's), to a view that needs more iterations
/// than the picture on screen ran ([`super::seen::Quick::wants_more`]),
/// and to the editor closing or an open, unless a save waits on it:
/// then the frame's pictures are made first. Never to a pan or a zoom
/// out, drawn from the picture on screen until the settle's lands.
struct Settling<'a> {
    lock: &'a Mutex<Queue>,
    /// What the picture on screen sharpened, for the view's ask; none
    /// for a zoom in's first round, which does not give way to it.
    quick: Option<super::seen::Quick>,
    held_for_save: bool,
}

impl Settling<'_> {
    fn asked(&self) -> bool {
        #[allow(unused_mut)]
        let mut q = self.lock.lock().expect("worker queue");
        #[cfg(test)]
        {
            if let Some(job) = q.develop_on_fill_ask.take() {
                q.develop = Some(job);
            }
            if let Some(seen) = q.seen_on_settle_ask.take() {
                q.seen = Some(seen);
            }
        }
        let leaving = q.stopping || matches!(q.develop, Some(Job::Open { .. }));
        let newer = matches!(
            q.develop,
            Some(Job::Develop { .. } | Job::DevelopHeld { .. } | Job::DevelopAside { .. })
        );
        (leaving && !self.held_for_save)
            || newer
            || self
                .quick
                .is_some_and(|quick| q.seen.is_some_and(|s| quick.wants_more(&s)))
    }
}

impl crate::walk::Hold for Settling<'_> {
    fn give_way(&self, _next: &crate::stages::Stage) -> bool {
        self.asked()
    }

    fn give_way_inside(&self, _stage: &crate::stages::Stage) -> bool {
        self.asked()
    }

    /// Nobody waits on the settle, and the window's frames (a pan over
    /// the first round's picture) share its queue.
    fn budget(&self) -> greycard_gpu::Budget {
        greycard_gpu::Budget::BACKGROUND
    }
}

/// The fills the open frame's develop left to make after its picture
/// landed: what the next round walks.
pub(super) struct FillsDue {
    edit: Edit,
    turn: u8,
    generation: u64,
    round: Round,
    /// How many are left to make.
    left: usize,
    /// The highlight fill is among them.
    highlight: bool,
    /// The frame's depth for a stage that reads it is among them: made
    /// before the round's walk ([`super::depth::round`]).
    depth: bool,
}

impl FillsDue {
    /// What a develop of `edit` at `turn` in `round` left to make, from
    /// its `outcome`: none when it failed or left none, nor when it was
    /// a fill's round, with `before` left before it, that made and
    /// failed none or left no fewer, so the rounds always end (a model
    /// that will not load fails the same fill each round). Rounds ended
    /// with fills left say none to come, so the window drops their
    /// outlines and its bar, and the frame's pictures are not kept for
    /// the edit's without them. Nor is its patched picture: a fill
    /// still to come may have had a stand-in there
    /// (`Models::stand_in`), which a later develop resuming from it
    /// would show for good; let go, the next walk asks again and shows
    /// the patch as it was.
    pub(super) fn after(
        outcome: &mut Outcome,
        edit: &Edit,
        turn: u8,
        round: Round,
        before: Option<usize>,
        mut base: Option<&mut FrameKept>,
    ) -> Option<Self> {
        let Outcome::Developed {
            generation, fills, ..
        } = outcome
        else {
            return None;
        };
        let moved = !fills.made.is_empty() || !fills.failed.is_empty();
        let stuck = before.is_some_and(|left| !moved || fills.pending.len() >= left);
        if stuck && !fills.pending.is_empty() {
            let left: Vec<String> = edit
                .retouch
                .patches
                .iter()
                .filter(|p| fills.pending.contains(&p.id))
                .map(|p| format!("fill {}: its rounds ended; left as it was", p.name()))
                .collect();
            for why in &left {
                tracing::info!("{why}");
            }
            fills.pending.clear();
            if let Some(h) = base.as_deref_mut() {
                h.filling = false;
                h.left_out.extend(left);
                h.kept.drop_unmade();
            }
        }
        // The depth is made in the first round after its picture, made
        // or failed there: a fill's round still without it (its edit's
        // key moved under it) leaves it, so the rounds end.
        let depth = fills.depth == DepthReport::Pending && before.is_none();
        if fills.depth == DepthReport::Pending && before.is_some() {
            tracing::info!("the depth map: its round ended without it");
            // The picture is without what reads the depth: not the
            // edit's, and not kept as it.
            if let Some(h) = base {
                h.filling = !fills.pending.is_empty();
                h.left_out
                    .push("the depth map: its round ended without it".into());
            }
        }
        if fills.pending.is_empty() && !fills.highlight_pending && !depth {
            return None;
        }
        Some(Self {
            edit: edit.clone(),
            turn,
            generation: *generation,
            round,
            left: fills.pending.len(),
            highlight: fills.highlight_pending,
            depth,
        })
    }
}

/// How many of the pool's `threads` may begin a thumbnail while a
/// develop runs: none. Those in hand finish; the rest wait for the
/// develop to be done. Measured on a cold folder of 300, eight
/// threads left running took the first develop from 1.28 s to 1.61 s
/// and four from 1.28 to 1.49, where holding them all kept it at
/// 1.21 and cost the folder 0.8 s of its 3.6. The develop runs rayon
/// over every core and the thumbnails' decodes take cores it wanted.
/// `GREYCARD_THUMB_DURING_DEVELOP` overrides it, for measuring.
pub(super) fn during_develop(threads: usize) -> usize {
    std::env::var("GREYCARD_THUMB_DURING_DEVELOP")
        .ok()
        .and_then(|v| v.parse::<usize>().ok())
        .map_or(0, |n| n.min(threads))
}

/// A path's file name, for a status line.
pub(super) fn file_label(path: &std::path::Path) -> String {
    path.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.display().to_string())
}

/// The device is lost: the context goes, and with it everything the
/// develop in hand kept on the device (the uploaded picture, the
/// sharpen's input, the dehaze's reduced copy), and the texture on
/// screen. The base's own picture is on the CPU and stays; one whose CA
/// or lens ran on the device is made again by the next develop, as the
/// export's would be. Said once. With `again`, the develop that left
/// its picture on the lost device is returned, to be made again on the
/// CPU under the same generation, so the window gets its picture back.
pub(super) fn lose_gpu(
    gpu: &mut Option<greycard_gpu::Context>,
    base: &mut Option<FrameKept>,
    shown: &mut Option<ShownTexture>,
    again: bool,
) -> Option<Job> {
    if let Some(ctx) = gpu.take() {
        ctx.mark_lost();
    }
    if let Some(b) = base.as_mut() {
        b.kept.forget_device();
    }
    let on_screen = shown.take();
    let redo = on_screen.filter(|_| again).map(|s| Job::Develop {
        edit: s.edit,
        generation: s.generation,
        turn: s.turn,
        of: None,
    });
    tracing::warn!(
        "the GPU device was lost; the engine's ops on the CPU from now on{}",
        if redo.is_some() {
            ", the picture on screen developed again there"
        } else {
            ""
        }
    );
    redo
}

/// Forget the base, and with it the ops' working textures on the GPU:
/// a develop that panicked is not trusted, and develops afresh.
fn discard_base(base: &mut Option<FrameKept>, gpu: Option<&greycard_gpu::Context>) {
    if base.take().is_some()
        && let Some(gpu) = gpu
    {
        gpu.release();
    }
}

/// A new lens database: the base in hand and every base on the shelf
/// were made under the old one, and the lens is in the base, so all of
/// them go, the learned pair with them, as the base alone went before
/// there was a shelf. A shelf not made yet stays unmade.
pub(super) fn forget_bases(
    base: &mut Option<FrameKept>,
    shelf: &mut Option<Shelf>,
    gpu: Option<&greycard_gpu::Context>,
) {
    discard_base(base, gpu);
    if let Some(shelf) = shelf {
        shelf.clear();
    }
}

/// The edit of the file at `path` changed without an open of it, to
/// what it holds `now` when the window had that: its bases on the
/// shelf that no open would take now are let go and said, rather than
/// sit until the budget pushes them out. A shelf not made yet stays
/// unmade.
pub(super) fn drop_changed(
    shelf: Option<&mut Shelf>,
    path: &std::path::Path,
    now: Option<&FileNow>,
    lenses: Option<&greycard_lens::Database>,
) {
    let Some(shelf) = shelf else {
        return;
    };
    let gone = shelf.drop_changed(path, now, lenses);
    if gone > 0 {
        prefetch::note(format!(
            "shelved base of {} dropped: edit changed{}",
            file_label(path),
            if gone > 1 {
                format!(" ({gone} bases)")
            } else {
                String::new()
            }
        ));
    }
}

/// Whether the engine's own path would stand in for the learned
/// denoiser an edit asks for on a frame, X-Trans or not ([`stands_in`]).
pub(super) type StandsIn<'a> = &'a dyn Fn(&Edit, bool) -> bool;

/// Whether a frame opened is an X-Trans raw, whose tier is its own
/// network.
fn input_xtrans(input: &Input) -> bool {
    matches!(input, Input::Raw(f)
        if matches!(&f.layout, greycard_core::raw::SensorLayout::Cfa(p) if p.is_xtrans()))
}

/// Whether the frame a base was made of is an X-Trans raw.
fn facts_xtrans(facts: &crate::stages::Facts) -> bool {
    matches!(&facts.input, crate::stages::InputKind::Raw { pattern: Some(p), .. } if p.is_xtrans())
}

/// [`swap_base_decoded`] with no decode kept beside the leaving base.
#[cfg(test)]
pub(super) fn swap_base(
    base: &mut Option<FrameKept>,
    shelf: &mut Shelf,
    (leaving, coming): (Option<FileKey>, Option<(&FileKey, &Input)>),
    made_under: (&Edit, u8, StandsIn<'_>),
    gpu: Option<&greycard_gpu::Context>,
    lenses: Option<&greycard_lens::Database>,
) {
    swap_base_decoded(
        base,
        shelf,
        (leaving, coming),
        None,
        made_under,
        gpu,
        lenses,
    );
}

/// The open frame's base set aside for the frame `coming` to be
/// opened under `edit` at `turn`: what the frame in hand kept put on
/// the shelf as the frame `leaving`'s, and the coming frame's taken
/// back from the shelf when it is there for
/// the same file with a base the walk of `edit` at `turn` starts from,
/// the engine's own path standing in for the learned denoiser where
/// `stands_in` says it would for an edit ([`stands_in`]): for the
/// coming frame's, and for the leaving frame's, whose stand-in is
/// shelved only while it would still stand in.
/// Whatever the GPU held for the base in hand goes, as when the base
/// was discarded; a base taken back is uploaded again by its develop.
///
/// The base in hand is shelved before the coming one is looked for, so
/// a frame opened again (another version of the same file) finds its
/// own; the shelf is brought under its budget only after, so the base
/// taken back is never one it lets go. A file the file system would
/// not answer for (`None`) is not shelved or taken.
///
/// The leaving frame's decode (`left_decode`) is kept beside its base,
/// so a return to the file takes it rather than decoding the file again
/// ([`Shelf::decoded`]).
pub(super) fn swap_base_decoded(
    base: &mut Option<FrameKept>,
    shelf: &mut Shelf,
    (leaving, coming): (Option<FileKey>, Option<(&FileKey, &Input)>),
    left_decode: Option<Decoded>,
    (edit, turn, stands_in): (&Edit, u8, StandsIn<'_>),
    gpu: Option<&greycard_gpu::Context>,
    lenses: Option<&greycard_lens::Database>,
) {
    if let Some(b) = base.take() {
        if let Some(gpu) = gpu {
            gpu.release();
        }
        if let Some(file) = leaving {
            let standing = stands_in(&b.edit, facts_xtrans(&b.facts));
            shelf.put_decoded(file, b, standing, left_decode);
        }
    }
    if let Some((file, opened)) = coming
        && let Some(mut b) = shelf.take(
            file,
            edit,
            turn,
            (gpu.is_some(), stands_in(edit, input_xtrans(opened))),
            lenses,
        )
    {
        // The shelf matched the file's path, stat, and decode: the
        // frame opened is the one the base was made from, read again
        // or kept beside the base.
        b.kept.adopt(&opened.walked());
        let line = format!("the base of {} from the shelf", file_label(&file.path));
        tracing::info!("{line}");
        prefetch::tap(&line);
        *base = Some(b);
    }
    let gone = shelf.fit();
    tracing::info!(
        "the shelf of frames left: {}{}",
        shelf.said(),
        if gone > 0 {
            format!(", {gone} let go")
        } else {
            String::new()
        }
    );
}

/// Whether the learned denoiser `edit` asks for is not to be had as a
/// walk of it starts on a frame, X-Trans where `xtrans`, so the
/// engine's own path stands in from the first step: the tier's model
/// for that mosaic is not in the store, or there is no runtime
/// ([`Ai::denoiser_there`], what the walk asks first). A stand-in the
/// walk falls to later, for the card's memory or a failed run, is not
/// this: the next walk asks the card again.
pub(super) fn stands_in(ai: &Ai, edit: &Edit, xtrans: bool) -> bool {
    edit.noise
        .tier()
        .and_then(|t| greycard_ai::denoiser_for(t, xtrans))
        .is_some_and(|model| ai.denoiser_there(model).is_err())
}

/// Whether a live Part is in `edit`'s masks.
fn has_live_part(edit: &Edit) -> bool {
    edit.adjustments.iter().any(|a| {
        a.enabled
            && a.mask
                .live()
                .any(|(_, c)| matches!(c.shape, Shape::Part { .. }))
    })
}

/// What a develop asks of the masks: those whose fills it moved at
/// once ([`ask_again`]), those its new base asks for held until the
/// develops settle ([`masks::settle`]).
pub(super) fn after_develop(
    lock: &Mutex<Queue>,
    (now, rebased): (Vec<masks::Ask>, Vec<masks::Ask>),
    of: Option<&std::path::Path>,
    at: Instant,
) {
    ask_again(lock, now, of);
    masks::settle(
        &mut lock.lock().expect("worker queue").settling,
        rebased,
        of.map(std::path::Path::to_path_buf),
        at,
    );
}

/// The masks a new base asked for moved to the masks wanted, once the
/// develops have been quiet long enough at `now`; a key the panel has
/// queued meanwhile keeps the panel's ask.
pub(super) fn settle_due(q: &mut Queue, now: Instant) {
    if let Some((asks, of)) = masks::settled(&mut q.settling, now) {
        for (key, shape, model) in asks {
            if !q.masks.iter().any(|(k, ..)| *k == key) {
                q.masks.push_back((key, shape, model, of.clone()));
            }
        }
    }
}

/// A fill's try again pressed on file `of` lets go of its failure only
/// where that file is the one open, `open`: patch ids are each edit's
/// own, so one of a frame since left would let another's go.
pub(super) fn fill_again(
    ai: &mut Ai,
    id: u64,
    of: Option<&std::path::Path>,
    open: Option<&std::path::Path>,
) {
    if let Some(of) = of
        && Some(of) != open
    {
        tracing::info!(
            "fill {id}: its try again on {} is let go: {} is open now",
            of.display(),
            open.map(|p| p.display().to_string()).unwrap_or_default()
        );
        return;
    }
    ai.try_fill_again(id);
}

/// The next mask wanted of the file open, `open`: one of a file left
/// since it was asked for is let go, its key and shape another frame's.
pub(super) fn next_mask(q: &mut Queue, open: Option<&std::path::Path>) -> Option<Job> {
    while let Some((key, shape, model, of)) = q.masks.pop_front() {
        if let Some(of) = of.as_deref()
            && Some(of) != open
        {
            tracing::info!(
                "mask: the {} mask at {key:?} asked for {} is let go: {} is open now",
                shape.name(),
                of.display(),
                open.map(|p| p.display().to_string()).unwrap_or_default()
            );
            continue;
        }
        return Some(Job::Mask { key, shape, model });
    }
    None
}

/// The learned masks a develop's retouch changed the patches of, queued
/// again behind it: the panel is given each one as it is made. A key
/// already queued is left as it is: that ask is the panel's, newer than
/// the shape recorded here, and is made under the same patches.
pub(super) fn ask_again(
    lock: &Mutex<Queue>,
    again: Vec<(Key, Shape, Option<&'static greycard_ai::Model>)>,
    of: Option<&std::path::Path>,
) {
    if again.is_empty() {
        return;
    }
    let mut q = lock.lock().expect("worker queue");
    for (key, shape, model) in again {
        if !q.masks.iter().any(|(k, ..)| *k == key) {
            q.masks
                .push_back((key, shape, model, of.map(std::path::Path::to_path_buf)));
        }
    }
}

/// The open frame's Mask, People, or Landscape job begins: a learned
/// mask short of the card may run on the CPU, after the engine lets go
/// of what it can ([`card_release`]), and the window is told before
/// the run with `status`, the line the parts' runs on the CPU say,
/// for the mask at `key` (none for People and Landscape) of `file`.
fn open_frame_masks(
    ai: &mut Ai,
    gpu: Option<&greycard_gpu::Context>,
    deliver: &Deliver,
    key: Option<crate::ai::Key>,
    file: Option<PathBuf>,
    status: &'static str,
) {
    ai.set_cpu_fallback(true);
    ai.set_card_release(gpu.map(card_release));
    let told = deliver.clone();
    ai.set_on_cpu(Some(Box::new(move || {
        told(Outcome::MaskOnCpu {
            key,
            file: file.clone(),
            status,
        })
    })));
}

/// The open frame's mask job is over, or panicked: the CPU is not to be
/// fallen to again until the next, and nothing of it is left to call.
fn open_frame_masks_done(ai: &mut Ai) {
    ai.set_cpu_fallback(false);
    ai.set_fill_fallback(false);
    ai.set_card_release(None);
    ai.set_fill_wanted(None);
    ai.set_fill_pauses(None);
    ai.set_on_cpu(None);
    ai.set_on_the_way(None);
}

/// What the open frame's learned masks, removals, and learned denoiser,
/// and an export's, may let go of the card when it is short of them
/// ([`Ai::set_card_release`]): the context's kept working sets, the
/// sharpen's and the local contrast's, which the next develop makes
/// again, as after an export of another size. The open frame's own
/// points on the device and the picture on screen are not the
/// context's and stay; the shelf and the prefetch hold nothing on the
/// device ([`crate::walk::Kept::shelve`]). Called on the worker's
/// thread inside a mask's job, with no develop running, or inside a
/// walk (a develop's or an export's at its learned denoiser or its
/// retouch), between the ops' runs; it takes each op's lock on its
/// set, which only a running op holds, never the queue's. The walk
/// makes the sets again past them.
pub(super) fn card_release(ctx: &greycard_gpu::Context) -> crate::ai::CardRelease {
    let releaser = ctx.releaser();
    Box::new(move || {
        let freed = releaser.release();
        vec![
            ("the sharpen's working set", freed.sharpen),
            ("the local contrast's working set", freed.local_contrast),
        ]
    })
}

/// A developed picture on the device read into memory a band of rows at
/// a time, its texture destroyed and the device polled so the card has
/// it back before anything reads the card again. A read that fails
/// leaves the texture as it was.
fn picture_to_memory(ctx: &greycard_gpu::Context, outcome: &mut Outcome) {
    let Outcome::Developed { image, .. } = outcome else {
        return;
    };
    let Developed::Texture(texture) = image else {
        return;
    };
    let (w, h) = (texture.width(), texture.height());
    // About 64 MB a band.
    let per_band = ((64u32 << 20) / (w * 8)).max(1);
    let mut pixels: Vec<half::f16> = Vec::with_capacity(w as usize * h as usize * 4);
    let mut y = 0;
    while y < h {
        let rows = per_band.min(h - y);
        match ctx.read_viewport_rows(texture, y, rows) {
            Ok(bytes) => pixels.extend_from_slice(bytemuck::cast_slice(&bytes)),
            Err(e) => {
                tracing::warn!("the fill's picture stays on the card: {e}");
                return;
            }
        }
        y += rows;
    }
    texture.destroy();
    *image = Developed::Halves(Arc::new(greycard_render::halves::Halves {
        width: w,
        height: h,
        pixels,
    }));
    let _ = ctx
        .device()
        .poll(greycard_gpu::wgpu::PollType::wait_indefinitely());
}

/// What a test has the open frame's develops, fills, and exports let go
/// of the card where the worker has no device: `bytes` a release, each
/// counted in `calls`.
#[cfg(test)]
#[derive(Clone)]
pub(super) struct FillsReleaseByTest {
    pub bytes: u64,
    pub calls: Arc<std::sync::atomic::AtomicUsize>,
}

#[cfg(test)]
impl FillsReleaseByTest {
    fn release(self) -> crate::ai::CardRelease {
        Box::new(move || {
            self.calls
                .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            vec![("a test's working set", self.bytes)]
        })
    }
}

/// [`crate::ai::give_back_card`] over the worker's models: its own and
/// those it keeps for People, an export's other frames, and the masks
/// of frames not open, which share ONNX Runtime's one WebGPU context.
fn give_back(ai: &mut Ai, others: [&mut Option<Ai>; 3], force: bool, lock: &Mutex<Queue>) -> bool {
    let mut all: Vec<&mut Ai> = vec![ai];
    all.extend(others.into_iter().filter_map(Option::as_mut));
    #[allow(unused_mut)]
    let mut gave = crate::ai::give_back_card(&mut all, force);
    #[cfg(test)]
    {
        let mut q = lock.lock().expect("worker queue");
        let elsewhere = if force { q.elsewhere_by_test } else { 0 };
        if elsewhere > 0
            && let Some(free) = all[0].free_memory_by_test.as_mut()
        {
            *free += elsewhere;
            gave = true;
        }
        if gave {
            q.gave_back_by_test += 1;
        }
    }
    #[cfg(not(test))]
    let _ = lock;
    gave
}

/// Sets whose frames met a short the card did not recover from, whose
/// later frames ask once: held weakly and matched by the set itself, so
/// one let go or canceled is forgotten and never mistaken for a new
/// set made where it was.
#[derive(Default)]
pub(super) struct ShortSets(Vec<std::sync::Weak<crate::queue::Set>>);

impl ShortSets {
    pub(super) fn contains(&self, set: &Arc<crate::queue::Set>) -> bool {
        self.0
            .iter()
            .any(|w| w.upgrade().is_some_and(|s| Arc::ptr_eq(&s, set)))
    }

    pub(super) fn insert(&mut self, set: &Arc<crate::queue::Set>) {
        self.0
            .retain(|w| w.upgrade().is_some_and(|s| !s.is_canceled()));
        if !self.contains(set) {
            self.0.push(Arc::downgrade(set));
        }
    }

    pub(super) fn remove(&mut self, set: &Arc<crate::queue::Set>) {
        self.0.retain(|w| {
            w.upgrade()
                .is_some_and(|s| !Arc::ptr_eq(&s, set) && !s.is_canceled())
        });
    }
}

/// After a develop round: a fill the card was short of gives the card
/// back across the worker's models, and when that let anything go, or
/// a removal at 1024 was refused, which now runs at 512 where 1024 is
/// still short ([`Ai::card_given_back`]), the fills are asked for again
/// with `again`, once a develop. True when the card was given back.
fn ask_fills_again(
    ai: &mut Ai,
    others: [&mut Option<Ai>; 3],
    lock: &Mutex<Queue>,
    asked_again: &mut bool,
    fills_due: &mut Option<FillsDue>,
    again: FillsDue,
) -> bool {
    if !ai.take_fill_short() {
        return false;
    }
    let gave = give_back(ai, others, true, lock);
    let large = ai.card_given_back();
    if (gave || large) && fills_due.is_none() && !*asked_again {
        *asked_again = true;
        *fills_due = Some(again);
    }
    gave
}

/// Whether [`give_back`] would let anything go now
/// ([`crate::ai::give_back_due`]).
fn give_back_due(ai: &Ai, others: [&Option<Ai>; 3]) -> bool {
    let mut all: Vec<&Ai> = vec![ai];
    all.extend(others.into_iter().filter_map(Option::as_ref));
    crate::ai::give_back_due(&all)
}

/// The thumbnails of the file at `source` that the reduced develop made
/// without the frame's depth, taken out where an export of it under
/// `edit` at `turn` made the map its lens blur reads, and their cells
/// told, so they are made again with it ([`Edited::depth_arrived`]).
pub(super) fn depth_made(
    edited: &crate::edited_pictures::Edited,
    ai: &Ai,
    (source, edit, turn): (&std::path::Path, &Edit, u8),
    deliver: &Deliver,
) {
    if edit.lens_blur.options().is_none()
        || !ai
            .develop_depth_file(source, edit, turn % 4)
            .is_some_and(|p| p.is_file())
    {
        return;
    }
    for frame in edited.depth_arrived(source) {
        deliver(Outcome::EditedKept { frame });
    }
}
