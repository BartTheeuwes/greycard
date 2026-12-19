//! A frame's sidecar as an open reads it from disk: the `.gcd`, or the
//! default when there is none or it will not read, what an `.xmp`
//! beside the frame says that the sidecar has not taken yet, a
//! Lightroom develop in it taken and written when the reader knows
//! where sidecars go and the frame has no edit of ours
//! ([`crate::lightroom::beside`]), and a sidecar from an older build
//! brought up to date from the frame's shape. Here, below the window,
//! since the reduced develop, the masks, and the headless export read
//! a sidecar as the window's open does.

use std::path::Path;

pub use greycard_edit::baseline::FrameStart;
use greycard_edit::mask::Shape;
use greycard_edit::{Edit, Line, Placement, Sidecar};

use crate::xmp;

pub fn file_name(p: &std::path::Path) -> String {
    p.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// A turn in words, for the log: which way and how far.
fn turn_words(quarters: i32) -> &'static str {
    match quarters.rem_euclid(4) {
        1 => "a quarter turn to the right of its tag",
        2 => "a half turn from its tag",
        3 => "a quarter turn to the left of its tag",
        _ => "as its tag says",
    }
}

/// How a reader of a sidecar says its frame's shape when a state waits
/// on it (§724): the frame's path and the frame's turn in, the developed
/// picture's width over its height out, none when it cannot say now.
/// The edit crate reads no file; the reader holding the frame does,
/// with [`frame_shape`] off the window's thread, or the window's mapped
/// header read, or says nothing (`|_, _| None`).
pub type FrameShape = fn(&Path, u8) -> Option<f32>;

/// The shape of the frame at `frame` under the frame's turn `turn`, as
/// its file's header says it (no pixel decoded): width over height, the
/// camera's tag and the turn applied. None when the file will not say.
/// Never through a memory map: this is reached from a folder's open,
/// the library's pass, the headless export, and the command line, over
/// volumes that can go away under a mapping. A raw is read from its ends
/// where its format allows and whole otherwise, so never on the
/// window's thread.
pub fn frame_shape(frame: &Path, turn: u8) -> Option<f32> {
    #[cfg(test)]
    HEADERS_READ.with(|n| n.set(n.get() + 1));
    let (w, h) = greycard_core::decode::stance_path_unmapped(frame)
        .ok()?
        .shown_size(turn % 4)?;
    (w > 0 && h > 0).then(|| w as f32 / h as f32)
}

#[cfg(test)]
thread_local! {
    /// How many times this thread asked a frame's header for its shape.
    pub(crate) static HEADERS_READ: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// What went wrong reading a sidecar from disk, the default edit
/// standing in for it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Trouble {
    /// No `.gcd` beside the frame.
    Missing,
    /// There is one, and it could not be read: the error.
    Unreadable(String),
}

/// One file's sidecar, read from disk: what the library's `held::from_disk`
/// reads for a frame the index has no row for, and for a frame whose
/// row stood in until now. Beside it, what went wrong when the `.gcd`
/// was not there or could not be read and the default stands in for it,
/// so a frame whose row says it has a develop is not given the default
/// in its place. Whether a line of it still waits for its ISO's blend
/// is the line's to say (`rows::wants_seed`).
///
/// `sidecars` is where the editor's setting puts a sidecar, none with
/// sidecars off, when nothing is read and the default stands in. A
/// Lightroom develop beside a raw with no edit of ours is taken and the
/// sidecar written there ([`crate::lightroom::beside`]).
///
/// `fresh` is what a raw with no sidecar starts from, by the editor's
/// settings; `shape` says the frame's shape when a state waits on it.
pub fn load_sidecar_said(
    f: &Path,
    sidecars: Option<Placement>,
    fresh: Fresh,
    shape: FrameShape,
    lift: Lift,
) -> (Sidecar, Option<Trouble>) {
    load_sidecar_stars(f, sidecars, fresh, shape, lift, CameraStars::Read)
}

/// Where a read of a frame with no `.gcd` takes what its file says
/// inside it ([`xmp::inside_under`]: the stars its camera wrote, the
/// words another program wrote into its packet): laid into the sidecar
/// as it is loaded, as read, so no reader ever holds one whose stars or
/// words are still to come.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CameraStars {
    /// From the file's head, once, at the load. A file that will not
    /// read (a share away) loads with none, and the next load reads
    /// again.
    Read,
    /// As a reader that knows them has them (the index's row), with no
    /// file read. Boxed: the words are a whole meta, which would make
    /// every `Read` as large.
    Given(Box<xmp::Inside>),
}

impl CameraStars {
    /// Given: these stars, and no words.
    pub fn stars(stars: Option<u8>) -> Self {
        CameraStars::Given(Box::new(xmp::Inside {
            stars,
            ..xmp::Inside::default()
        }))
    }
}

/// [`load_sidecar_said`] with the camera's stars taken as `stars`
/// says.
pub fn load_sidecar_stars(
    f: &Path,
    sidecars: Option<Placement>,
    fresh: Fresh,
    shape: FrameShape,
    lift: Lift,
    stars: CameraStars,
) -> (Sidecar, Option<Trouble>) {
    match sidecars {
        Some(placement) => load(f, Some(placement), fresh, true, shape, lift, stars, true),
        None => {
            let mut sidecar = fresh_sidecar(f, fresh);
            lift_unrecorded(f, &mut sidecar, lift);
            (sidecar, None)
        }
    }
}

/// What a reader of a frame's sidecar knows of the frame's start fact
/// ([`FrameStart`]: its capture lift, its file's own render), which
/// every line of it that holds no state carries from the moment it is
/// read ([`lift_unrecorded`]).
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Lift {
    /// Known, from the frame's index row.
    Known(FrameStart),
    /// Not known: read from a RAF's or a DNG's head when a line holds
    /// no state, and never otherwise.
    Read,
    /// Not wanted: a reader that shows nothing of a line with no state
    /// (a thumbnail's key check, the index's Lightroom take). Its lines
    /// are left as they read, and nothing is opened.
    Left,
}

/// Every line of `sidecar` that holds no state (§724) given the frame's
/// capture lift, as `lift` knows it: the one place a line in memory
/// takes it, so a first state recorded on any line, by anything, starts
/// from it. A line with a recorded state is never touched, and with
/// none such the frame is not opened. Picture files have no lift.
///
/// The sidecar's start ([`Sidecar::start`]) takes it too, whenever it
/// is known: a line with no state this copy never read (a version
/// another writer made from the Original) starts from it when a save
/// or a join reads the file, and so carries the lift as well.
pub fn lift_unrecorded(f: &Path, sidecar: &mut Sidecar, lift: Lift) {
    let lines = || std::iter::once(&sidecar.line).chain(sidecar.versions.iter().map(|v| &v.line));
    let unrecorded = lines().any(|l| !l.recorded());
    let start = match lift {
        Lift::Left => return,
        Lift::Known(start) => start,
        Lift::Read if unrecorded => frame_start(f),
        Lift::Read => return,
    };
    let start = if greycard_core::picture::is_picture_path(f) {
        FrameStart::default()
    } else {
        start
    };
    sidecar.start = start.start(std::mem::take(&mut sidecar.start));
    if !unrecorded {
        return;
    }
    for line in
        std::iter::once(&mut sidecar.line).chain(sidecar.versions.iter_mut().map(|v| &mut v.line))
    {
        line.frame_start(start);
    }
}

/// [`Lift::Known`] of the start a line nobody developed holds.
pub fn start_of(edit: &Edit) -> Lift {
    Lift::Known(FrameStart::of(edit))
}

/// The stars the camera wrote into raw `f`, read from its head; none
/// for a file that is not a raw, or says none. Off the window's thread.
pub fn camera_stars_of(f: &Path) -> Option<u8> {
    camera_stars_read(f).flatten()
}

/// What the file at `f` says inside it ([`xmp::Inside`]), read from its
/// head: nothing for a file that keeps no packet where one is looked
/// for; none at all when it could not be read (a share away, no
/// permission), which says nothing of it: said in the log. Off the
/// window's thread.
pub fn inside_read(f: &Path) -> Option<xmp::Inside> {
    match greycard_core::decode::camera_rating_read(f) {
        Ok(found) => Some(xmp::inside(&found)),
        Err(e) => {
            log::warn!("{}: what it says inside not read: {e}", f.display());
            None
        }
    }
}

/// [`camera_stars_of`], none when the raw could not be read at all (a
/// share away, no permission), which says nothing of its stars: said
/// in the log.
pub fn camera_stars_read(f: &Path) -> Option<Option<u8>> {
    match greycard_core::decode::camera_rating_read(f) {
        Ok(found) => Some(xmp::camera_stars(&found)),
        Err(e) => {
            log::warn!("{}: its camera's rating not read: {e}", f.display());
            None
        }
    }
}

/// The camera's stars laid into `sidecar`, the first sidecar a writer
/// makes for raw `f` from an edit of its own (an import of another
/// tool's develop) rather than an open's read, which lays them itself:
/// read from the raw's head, as read; none for a frame with a `.gcd`,
/// and none over a rating the writer has already said.
pub fn camera_stars_on_first(f: &Path, sidecar: &mut Sidecar) {
    if sidecar.meta.rating == 0
        && greycard_core::decode::is_raw_path(f)
        && Sidecar::find(f).is_none()
    {
        camera_stars_on_new(f, sidecar);
    }
}

/// [`camera_stars_on_first`] for a writer that has looked for the
/// frame's `.gcd` itself and found none: the look is two stats, a round
/// trip each over a share, and its answer is the writer's already.
pub fn camera_stars_on_new(f: &Path, sidecar: &mut Sidecar) {
    if sidecar.meta.rating == 0
        && greycard_core::decode::is_raw_path(f)
        && let Some(Some(stars)) = camera_stars_read(f)
    {
        sidecar.rating_as_read(stars);
    }
}

/// What the editor's settings say a raw's fresh edit starts with: the
/// part of a new sidecar that is a preference rather than the
/// schema's default. A picture that is not a raw starts from its own
/// default whatever this says, and a sidecar already written keeps
/// what it holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Fresh {
    /// The lens section on: the profile's corrections and the rest of
    /// the section as the default has them. Off, the section's switch
    /// is off and nothing else of it changes.
    pub lens: bool,
}

impl Default for Fresh {
    fn default() -> Self {
        Fresh { lens: true }
    }
}

/// The sidecar of a frame nothing has been written for: a raw's
/// default, its lens section as `fresh` says, and for a picture that
/// is not a raw its own ([`Edit::for_picture`]).
pub fn fresh_sidecar(f: &Path, fresh: Fresh) -> Sidecar {
    // Known as the frame's start, so a save that finds a sidecar some
    // other writer made meanwhile takes it rather than joining a default
    // edit over it (`Sidecar::save_checked`). There are three starts,
    // each made and remembered once: a folder's open holds thousands,
    // and remembering one prints it.
    static STARTS: std::sync::OnceLock<[Sidecar; 3]> = std::sync::OnceLock::new();
    let starts = STARTS.get_or_init(|| {
        let of = |edit: Edit| Sidecar::starting_at(&edit);
        [
            of(Edit::for_picture()),
            Sidecar::default(),
            of(Edit::raw_without_lens()),
        ]
        .map(|mut s| {
            s.remember_fresh();
            s
        })
    });
    let start = if greycard_core::picture::is_picture_path(f) {
        0
    } else if fresh.lens {
        1
    } else {
        2
    };
    starts[start].clone()
}

/// Raw `f`'s sidecar, held since it was read, brought to what `fresh`
/// says now: each line nobody developed (§724) restarted as
/// [`fresh_sidecar`] would start it (its seed and lift kept), and the
/// start a line read later takes. A line with a recorded state, and a
/// picture that is not a raw, are left as they are. Nothing is recorded,
/// so nothing is written and the frame stays untouched. True when a
/// line's start changed.
pub fn follow_fresh(f: &Path, sidecar: &mut Sidecar, fresh: Fresh) -> bool {
    if greycard_core::picture::is_picture_path(f) {
        return false;
    }
    let lens = |e: &mut Edit| e.lens.enabled = fresh.lens;
    lens(&mut sidecar.start);
    // Asked of every frame a list holds: what already follows costs a
    // look, not a copy.
    let follows = |l: &Line| l.recorded() || l.current().lens.enabled == fresh.lens;
    if sidecar.lines().all(follows) {
        return false;
    }
    let mut changed = false;
    for line in sidecar.lines_mut() {
        if !follows(line) {
            changed |= line.restart(lens);
        }
    }
    changed
}

/// [`fresh_sidecar`] with its line given the frame's lift as `lift`
/// knows it ([`lift_unrecorded`]): the sidecar of a frame nothing has
/// been written for, as a reader that holds no file makes it.
pub fn fresh_sidecar_lifted(f: &Path, fresh: Fresh, lift: Lift) -> Sidecar {
    let mut s = fresh_sidecar(f, fresh);
    lift_unrecorded(f, &mut s, lift);
    s
}

/// The start fact of the frame at `f` ([`FrameStart`]): the lift a new
/// edit of it carries ([`greycard_edit::Edit::lift`],
/// `baseline::start_lift`), its capture's read from a RAF's head and its
/// file's from a DNG's own `BaselineExposure` (`baseline::file_lift`),
/// and whether a DNG carries its own render, read from its IFDs. What
/// [`Lift::Read`] reads, and what a maker of a first state with no line
/// to start from asks (Reset's fallback, a version from the Original).
/// Nothing for a picture and any other raw, which are not opened.
pub fn frame_start(f: &Path) -> FrameStart {
    if greycard_core::picture::is_picture_path(f) {
        return FrameStart::default();
    }
    let dng = greycard_core::decode::dng_start_path(f);
    FrameStart {
        lift: greycard_edit::baseline::start_lift(
            greycard_core::decode::exposure_lift_path(f),
            greycard_edit::baseline::file_lift(dng.makers_baseline, &dng.make, &dng.model),
        ),
        own_render: dng.own_render,
    }
}

/// The lift a probed raw's file gives a new edit of it
/// (`baseline::file_lift`): its DNG's own `BaselineExposure` against its
/// body's number; none for any other file and for none probed.
pub fn file_lift_of(probe: Option<&greycard_core::decode::Probe>) -> Option<f32> {
    let p = probe?;
    greycard_edit::baseline::file_lift(p.makers_baseline, &p.make, &p.model)
}

/// [`load_sidecar_said`] for a reader that does not know where
/// sidecars go (the reduced develop, the masks): the sidecar as it is,
/// nothing taken and nothing written, a raw with none at the default.
/// Each of those readers gives up on a sidecar that is not there, and
/// takes only the edit, so no raw is read for its camera's stars. Off
/// the window's thread: what waits on the frame's shape asks the
/// frame's header ([`frame_shape`]).
pub fn read_sidecar_said(f: &Path, lift: Lift) -> (Sidecar, Option<Trouble>) {
    read_edit_fresh(f, Fresh::default(), frame_shape, lift)
}

/// [`read_sidecar_said`] with a raw with no sidecar starting as
/// `fresh` says, and the frame's shape said by `shape`, for a reader
/// that writes what it read (an export's record, a preset from the
/// command line): the camera's stars read in, as an open lays them.
pub fn read_sidecar_fresh(
    f: &Path,
    fresh: Fresh,
    shape: FrameShape,
    lift: Lift,
) -> (Sidecar, Option<Trouble>) {
    load(f, None, fresh, true, shape, lift, CameraStars::Read, true)
}

/// [`read_sidecar_fresh`] for a reader that takes only the edit (a
/// merge's frame the window has not read): no raw read for its stars.
pub fn read_edit_fresh(
    f: &Path,
    fresh: Fresh,
    shape: FrameShape,
    lift: Lift,
) -> (Sidecar, Option<Trouble>) {
    load(
        f,
        None,
        fresh,
        true,
        shape,
        lift,
        CameraStars::stars(None),
        true,
    )
}

/// [`read_sidecar_said`] for a reader that only looks ahead (the
/// prefetch of a neighbor), which says for itself what it does about a
/// sidecar that will not read, and says nothing else of it: nothing
/// starts from the default edit and nothing is turned or left out, so
/// the reader says none of what it says for an open, nor reads the
/// raw for its stars. The window's own read says it when the frame is
/// opened. A raw's line nobody developed starts as `fresh` says, the
/// edit the open will send.
pub fn peek_sidecar(f: &Path, fresh: Fresh, lift: Lift) -> (Sidecar, Option<Trouble>) {
    load(
        f,
        None,
        fresh,
        false,
        frame_shape,
        lift,
        CameraStars::stars(None),
        true,
    )
}

/// The sidecar of the frame at `f` for a reader on the window's thread
/// that takes only its words and records (an export of a frame the
/// window has not read): the `.gcd`, a raw with none starting as
/// `fresh` says, with what the XMP beside it says taken over its meta
/// by the open's own rules ([`xmp::adopt`]), and the frame's own file
/// never opened, so a share that is slow or gone costs the window no
/// more than the sidecars beside the frame. Nothing measures the frame
/// (a turn the XMP asks for is not taken, and a state that waits on the
/// frame's shape waits), what the file says inside it (its camera's
/// stars, the words in its packet) is as `inside` gives it, nothing is
/// written, and nothing is said.
pub fn read_words(f: &Path, fresh: Fresh, inside: xmp::Inside) -> Sidecar {
    let (sidecar, _) = load(
        f,
        None,
        fresh,
        false,
        |_, _| None,
        Lift::Left,
        CameraStars::Given(Box::new(inside)),
        false,
    );
    sidecar
}

/// The sidecar read, and with `takes` a Lightroom develop beside it
/// taken and written there. `say` is whether what the read found (a
/// sidecar that will not read, shapes this build does not know, a turn
/// taken from an XMP, an orientation that could not be read) is said in
/// the log ([`said`]). `shape` says the frame's shape where a state, or a
/// turn the XMP asks for, waits on it. `lift` is what the reader knows
/// of the frame's capture lift, which every line with no state takes
/// ([`lift_unrecorded`]); `stars` where the camera's stars come from
/// ([`load_sidecar_stars`]); `opens` whether the frame's own file may
/// be opened for the camera's orientation a turn in the XMP is measured
/// against.
#[allow(clippy::too_many_arguments)]
fn load(
    f: &Path,
    takes: Option<Placement>,
    fresh: Fresh,
    say: bool,
    shape: FrameShape,
    lift: Lift,
    stars: CameraStars,
    opens: bool,
) -> (Sidecar, Option<Trouble>) {
    let mut trouble = None;
    // A picture that is not a raw starts from its own default.
    let fresh = || fresh_sidecar(f, fresh);
    // A line nobody developed holds no state (§724): its start is the
    // frame's, by the settings.
    let mut sidecar = match Sidecar::load(f, fresh().line.current()) {
        Ok(Some(s)) => {
            // A shape from a later build: loaded as nothing, the
            // rest of the edit kept. One of a kind this build has
            // not heard of is gone on the next save; a known kind
            // with a route or a group it has not (a Part, a
            // Landscape) is written back as it came.
            let unknown: usize = s
                .current()
                .adjustments
                .iter()
                .map(|a| a.mask.unknown())
                .sum();
            let dropped: usize = s
                .current()
                .adjustments
                .iter()
                .flat_map(|a| &a.mask.components)
                .filter(|c| c.shape == Shape::Unknown)
                .count();
            if unknown > 0 {
                said(
                    say,
                    module_path!(),
                    log::Level::Warn,
                    format!(
                        "{}: sidecar: {unknown} mask shape(s) this build does not know, left \
                         out of their masks; {dropped} of a kind it has not heard of, dropped \
                         when the edit is saved, and {} kept as they came",
                        file_name(f),
                        unknown - dropped
                    ),
                );
            }
            s
        }
        Ok(None) => {
            trouble = Some(Trouble::Missing);
            fresh()
        }
        Err(e) => {
            said(
                say,
                module_path!(),
                log::Level::Warn,
                format!(
                    "{}: sidecar: {e}; starting from the default edit",
                    file_name(f)
                ),
            );
            trouble = Some(Trouble::Unreadable(format!("{e}")));
            fresh()
        }
    };
    // What waits on the frame's shape, shown by what the reader says
    // of it (§724), before the XMP's turn is made over it.
    sidecar.settle_shape(|turn| shape(f, turn));
    // What an XMP beside the frame has to say, when it has
    // changed since the sidecar last took its word. Reading
    // one is not behind the setting: writing an XMP is a
    // choice about somebody else's folder, believing one
    // that is already there is not. Nothing is written
    // here — the meta and the mark ride in memory until the
    // frame's next real save — so opening a folder of
    // somebody else's raws deposits nothing in it.
    // The camera's tag, for the one field of a packet that
    // is measured against it. The closure is called only for
    // a packet that carries `tiff:Orientation` at all, so a
    // folder whose XMPs are silent about it opens without
    // reading a byte of any raw.
    let took = xmp::adopt_said(
        f,
        &mut sidecar,
        || {
            if !opens {
                return None;
            }
            greycard_core::decode::orientation_path(f)
                .inspect_err(|e| {
                    said(
                        say,
                        module_path!(),
                        log::Level::Warn,
                        format!("{}: orientation: {e}", file_name(f)),
                    )
                })
                .ok()
        },
        |turn| shape(f, turn),
        say,
    );
    // What the file says inside it, for a frame with no `.gcd`: its
    // camera's rating, and the words in its packet where no XMP is
    // beside it; read from the pieces a metadata read kept, where one
    // did, or from the file's head; or as `stars` gives it.
    // Over a `.gcd` with no XMP beside the frame, the packet's words
    // fill only what the `.gcd` never said.
    let inside = || match stars {
        CameraStars::Read => inside_read(f),
        CameraStars::Given(given) => Some(*given),
    };
    match &trouble {
        Some(Trouble::Missing) => xmp::inside_under(&mut sidecar, took, inside),
        // Only a file that may hold words is read for them: a camera's
        // raw keeps none, and its stars are the `.gcd`'s here.
        None if greycard_core::decode::may_hold_words(f) => {
            xmp::inside_over_ours(&mut sidecar, took, inside)
        }
        None | Some(Trouble::Unreadable(_)) => {}
    }
    // A turn taken from somebody else's file turns the
    // picture under the user without their having pressed
    // anything, and records no state to undo it with, so it
    // is said out loud and by name.
    if took.turned.is_some() {
        said(
            say,
            module_path!(),
            log::Level::Info,
            format!(
                "{}: the XMP beside it says the frame stands {}; turned to match",
                file_name(f),
                // Where it now stands, not how far it moved to
                // get there: a reader of the log wants the frame,
                // not the delta.
                turn_words(i32::from(sidecar.turn))
            ),
        );
    }
    // A state placed under another turn than the file's, with
    // something placed on the picture, is shown by the shape the file
    // writes beside its turn, or failing that by what `shape` says
    // (§724). One that still waits has a frame nothing here measured,
    // and is read-only until something does.
    if sidecar.current_waits() {
        said(
            say,
            module_path!(),
            log::Level::Warn,
            format!(
                "{}: nothing can measure the frame, so its masks and repair patches \
                 wait where they were placed, and no step is recorded on it",
                file_name(f)
            ),
        );
    }
    // A Lightroom develop in the XMP beside a raw with no edit of ours,
    // taken as a catalog's is and written, so every reader after this
    // one finds it. Never over a `.gcd` that will not read.
    if !matches!(trouble, Some(Trouble::Unreadable(_)))
        && let Some(placement) = takes
    {
        use crate::lightroom::beside;
        beside::take_and_save(f, &mut sidecar, placement);
        // Taken here, or by another reader while this one waited.
        if trouble == Some(Trouble::Missing)
            && !beside::no_edit_of_ours(&sidecar)
            && Sidecar::find(f).is_some()
        {
            trouble = None;
        }
    }
    // Last, over whatever a take recorded: a line still holding no state
    // carries the frame's lift.
    lift_unrecorded(f, &mut sidecar, lift);
    (sidecar, trouble)
}

/// `line` in the log at `level` under `target` (the caller's module, as
/// its own `log::warn!` would have it) when `say`; in the tests, also
/// kept for them to read ([`SAID`]).
pub(crate) fn said(say: bool, target: &str, level: log::Level, line: String) {
    if !say {
        return;
    }
    log::log!(target: target, level, "{line}");
    #[cfg(test)]
    SAID.with(|s| s.borrow_mut().push(format!("{target} {line}")));
}

#[cfg(test)]
thread_local! {
    /// What [`said`] has logged on this thread.
    static SAID: std::cell::RefCell<Vec<String>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// A raw's starting edit, its learned blend at its ISO, and the body
/// that shot it as the library names one, from its probe (none for a
/// file that would not probe): what an import lays a develop over.
pub fn starting_of(probe: Option<&greycard_core::decode::Probe>) -> (Edit, Option<String>) {
    let mut edit = Edit::default();
    edit.noise.learned_strength = greycard_edit::Noise::blend_for_iso(probe.and_then(|p| p.iso));
    let edit = FrameStart {
        lift: greycard_edit::baseline::start_lift(
            probe.and_then(|p| p.exposure_lift),
            file_lift_of(probe),
        ),
        own_render: probe.is_some_and(|p| p.own_render),
    }
    .start(edit);
    let camera = probe.map(|p| greycard_core::raw::camera_name(&p.make, &p.model));
    (edit, camera)
}

/// Whether a raw's sidecar has nothing in it that a develop put
/// there: the edit is the default, and there is no history and no
/// snapshot behind it. A file rated but never developed has a
/// sidecar, and that is not the same as having been developed —
/// its learned blend is still waiting for its ISO.
pub fn never_developed(sidecar: &Sidecar) -> bool {
    line_never_developed(&sidecar.line)
}

/// [`never_developed`] of one line of a sidecar: a version made from the
/// original before the raw was opened is at the default too, and waits
/// for its ISO on its own; one made from an edited version, or edited
/// since, is not.
///
/// A raw's default is any of [`Edit::raw_defaults`]: one with the
/// lens section off is how a fresh edit starts with lens corrections
/// off for new edits.
pub fn line_never_developed(line: &Line) -> bool {
    // No state recorded (§724), and its start not seeded yet.
    !line.recorded()
        && Edit::raw_defaults()
            .iter()
            .any(|d| line.current().develops_as(d))
}

/// A sidecar read with no window holding the frame (`Sidecar::from_json`,
/// a copy), told it is `frame`'s: what still waits on the frame's shape
/// (a state placed under another turn the file has no shape for, or one
/// from before version 4) shown by the shape `frame`'s header says
/// ([`Sidecar::settle_shape`]), as the window does with the frame it
/// opens (`panel::browser::migrate_frame`). Left as it is when the file
/// will not say.
pub fn migrate_from_file(sidecar: &mut Sidecar, frame: &Path, shape: FrameShape) {
    sidecar.settle_shape(|turn| shape(frame, turn));
    if sidecar.needs_frame() {
        log::warn!(
            "{}: nothing can say which way up it is, so what waits on its \
             shape waits on",
            frame.display()
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A frame whose file offers its own render: every line nobody
    /// developed starts with it on, and the start too, with no lift and
    /// still untouched; a recorded line is left as it was, as an edit
    /// made before keeps its picture; and the fact goes back and forth
    /// from a start ([`start_of`], [`FrameStart::start`]).
    #[test]
    fn a_frame_offering_its_own_render_starts_with_it_on() {
        let own = FrameStart {
            lift: None,
            own_render: true,
        };
        let dng = Path::new("/nowhere/IMG_0001.DNG");
        let s = fresh_sidecar_lifted(dng, Fresh::default(), Lift::Known(own));
        let start = s.line.current();
        assert!(start.wants_own_render() && start.lift.is_none());
        assert!(s.start.wants_own_render());
        assert!(never_developed(&s));
        assert!(Edit::raw_defaults().iter().any(|d| start.develops_as(d)));
        assert_eq!(start_of(start), Lift::Known(own));
        assert_eq!(own.start(Edit::default()), *start);
        // A picture has none.
        let jpg = Path::new("/nowhere/IMG_0001.JPG");
        let p = fresh_sidecar_lifted(jpg, Fresh::default(), Lift::Known(own));
        assert_eq!(p.line.current().own_render, None);
        // A recorded line keeps what it was recorded with: every state
        // made before the own render, none.
        let mut recorded = Sidecar::default();
        let mut step = Edit::default();
        step.light.exposure = 0.5;
        assert!(recorded.record(step));
        lift_unrecorded(dng, &mut recorded, Lift::Known(own));
        assert_eq!(recorded.line.current().own_render, None);
        assert!(recorded.start.wants_own_render());
    }

    /// A DNG carrying its maker's `BaselineExposure` starts every new
    /// edit with the lift that puts it at the neutral plus the tag
    /// (`baseline::file_lift`), read alike from its head, its probe, and
    /// its decode; a recorded line keeps what it was recorded with, as
    /// an edit made before the rule keeps its brightness; and a DNG of
    /// ours, or one with no tag, starts with none.
    #[test]
    fn a_dngs_own_baseline_lifts_its_start() {
        use greycard_core::testing::own_render::{Linear, linear_dng};
        use greycard_edit::baseline::{DEFAULT, NEUTRAL};
        let dir = greycard_core::testing::Scratch::new("dng-baseline-start");
        let write = |name: &str, baseline: Option<f32>| {
            let f = dir.path().join(name);
            let bytes = linear_dng(Linear {
                level: 1500,
                gain: None,
                curve: false,
                baseline,
            });
            std::fs::write(&f, bytes).unwrap();
            f
        };
        let tagged = write("tagged.dng", Some(1.0));
        let want = ((NEUTRAL + 1.0 - DEFAULT) * 100.0).round() / 100.0;
        let start = frame_start(&tagged);
        assert_eq!(start.lift, Some(want));
        let probe = greycard_core::decode::probe_ends_path(&tagged).unwrap();
        assert_eq!(probe.makers_baseline, Some(1.0));
        assert_eq!(starting_of(Some(&probe)).0.lift, Some(want));
        let frame = greycard_core::decode::decode_path(&tagged).unwrap();
        assert_eq!(FrameStart::of_frame(&frame), start);
        let s = fresh_sidecar_lifted(&tagged, Fresh::default(), Lift::Read);
        assert_eq!(s.line.current().lift, Some(want));
        let mut recorded = Sidecar::default();
        let mut step = Edit::default();
        step.light.exposure = 0.5;
        assert!(recorded.record(step));
        lift_unrecorded(&tagged, &mut recorded, Lift::Read);
        assert_eq!(recorded.line.current().lift, None);
        assert_eq!(frame_start(&write("plain.dng", None)).lift, None);
    }

    /// An import starts a phone's DNG with its own render on, as an
    /// open does: the probe says the file carries one. Any other raw
    /// starts with none.
    #[test]
    fn an_import_starts_a_phones_dng_with_its_own_render() {
        let probe = |own_render| greycard_core::decode::Probe {
            own_render,
            ..Default::default()
        };
        let (phone, _) = starting_of(Some(&probe(true)));
        assert!(phone.wants_own_render());
        let (other, _) = starting_of(Some(&probe(false)));
        assert_eq!(other.own_render, None);
        assert_eq!(starting_of(None).0.own_render, None);
    }

    /// With sidecars off nothing is read, and a picture still starts
    /// from its own default, lens corrections and capture sharpen off;
    /// a raw from the raw's.
    #[test]
    fn with_sidecars_off_a_picture_starts_from_its_own_default() {
        let (picture, _) = load_sidecar_said(
            Path::new("/nowhere/IMG_0001.JPG"),
            None,
            Fresh::default(),
            frame_shape,
            Lift::Read,
        );
        assert_eq!(*picture.line.current(), Edit::for_picture());
        assert!(!picture.line.current().lens.wants_profile());
        let (raw, _) = load_sidecar_said(
            Path::new("/nowhere/IMG_0001.CR3"),
            None,
            Fresh::default(),
            frame_shape,
            Lift::Read,
        );
        assert_eq!(raw, Sidecar::default());
    }

    /// The setting decides a fresh raw edit's lens section and nothing
    /// else: on, the default; off, the default with the section's
    /// switch off, still never developed. A picture starts from its
    /// own default either way.
    #[test]
    fn a_fresh_raw_edit_takes_its_lens_section_from_the_setting() {
        let raw = Path::new("/nowhere/IMG_0001.CR3");
        let off = Fresh { lens: false };
        assert_eq!(fresh_sidecar(raw, Fresh::default()), Sidecar::default());
        let without = fresh_sidecar(raw, off);
        assert!(!without.line.current().lens.enabled);
        let mut back = without.line.current().clone();
        back.lens.enabled = true;
        assert_eq!(back, Edit::default(), "only the switch moves");
        assert!(never_developed(&without));
        let (read, _) = load_sidecar_said(raw, None, off, frame_shape, Lift::Read);
        assert_eq!(read, without);
        let picture = Path::new("/nowhere/IMG_0001.JPG");
        assert_eq!(
            fresh_sidecar(picture, off),
            fresh_sidecar(picture, Fresh::default())
        );
    }

    /// A sidecar held since it was read follows the setting as it
    /// changes, both ways, its lift and its ISO's seed kept and nothing
    /// recorded; a line with a recorded state, and a picture, do not.
    #[test]
    fn a_held_start_follows_the_setting_and_a_recorded_line_does_not() {
        let raw = Path::new("/nowhere/IMG_0003.CR3");
        let off = Fresh { lens: false };
        let mut held = fresh_sidecar_lifted(
            raw,
            Fresh::default(),
            Lift::Known(FrameStart::lifted(Some(1.0))),
        );
        held.line.seed(|e| e.noise.learned_strength = 0.25);
        let seeded = held.line.current().clone();
        assert!(follow_fresh(raw, &mut held, off));
        assert!(!held.line.recorded());
        assert!(!held.start.lens.enabled);
        let mut want = seeded.clone();
        want.lens.enabled = false;
        assert_eq!(held.line.current(), &want, "only the switch moves");
        assert!(!follow_fresh(raw, &mut held, off), "nothing more to do");
        assert!(follow_fresh(raw, &mut held, Fresh::default()));
        assert_eq!(held.line.current(), &seeded, "and back");

        let mut recorded = fresh_sidecar(raw, Fresh::default());
        let mut brighter = Edit::default();
        brighter.light.exposure = 0.5;
        recorded.record(brighter);
        assert!(recorded.line.recorded());
        assert!(!follow_fresh(raw, &mut recorded, off));
        assert!(recorded.line.current().lens.enabled, "its own");

        let picture = Path::new("/nowhere/IMG_0003.JPG");
        let mut shown = fresh_sidecar(picture, Fresh::default());
        let was = shown.clone();
        assert!(!follow_fresh(picture, &mut shown, off));
        assert_eq!(shown, was);
    }

    /// A sidecar with an edit recorded keeps its lens section whatever
    /// the setting says; one that is not there, or that holds a rating
    /// and no state (§724), starts as it says.
    #[test]
    fn an_existing_sidecar_keeps_its_lens_section() {
        let dir = greycard_core::testing::Scratch::new("fresh-lens");
        let raw = dir.join("IMG_0002.CR3");
        let off = Fresh { lens: false };
        let (missing, trouble) =
            load_sidecar_said(&raw, Some(Placement::Beside), off, frame_shape, Lift::Read);
        assert_eq!(trouble, Some(Trouble::Missing));
        assert!(!missing.line.current().lens.enabled);
        let mut written = Sidecar::default();
        written.meta.rating = 3;
        written.save(&raw).unwrap();
        let (read, trouble) =
            load_sidecar_said(&raw, Some(Placement::Beside), off, frame_shape, Lift::Read);
        assert_eq!(trouble, None);
        assert!(!read.line.recorded());
        assert!(
            !read.line.current().lens.enabled,
            "no state: the setting's start"
        );
        assert_eq!(read.meta.rating, 3);
        let mut brighter = Edit::default();
        brighter.light.exposure = 0.5;
        written.record(brighter);
        written.save(&raw).unwrap();
        let (read, _) =
            load_sidecar_said(&raw, Some(Placement::Beside), off, frame_shape, Lift::Read);
        assert!(read.line.current().lens.enabled, "the file's own");
        let (read, _) = read_sidecar_fresh(&raw, off, frame_shape, Lift::Read);
        assert!(read.line.current().lens.enabled);
    }

    /// Every line a reader brings into memory with no state carries its
    /// frame's capture lift from that moment, as the reader knows it:
    /// from the row (nothing opened), read from a RAF's head (once a
    /// frame, a picture or another maker's raw never opened), or not
    /// wanted (a key's check: nothing opened, nothing given). A frame
    /// with no sidecar and one with a rating alone take it; a line with
    /// a recorded state never does, its history ending at the default
    /// included, and the head is not even read for it. A first state
    /// recorded on a lifted start keeps the lift through the file.
    #[test]
    fn every_line_with_no_state_carries_its_frames_lift_from_its_read() {
        use greycard_core::testing::raf::raf_head;
        use greycard_edit::{Preset, Section};
        let dir = greycard_core::testing::Scratch::new("fresh-lift");
        let heads = || greycard_core::decode::lift_heads_read_under(&dir);
        let dr400 = dir.join("DSCF0400.RAF");
        std::fs::write(&dr400, raf_head(Some(1), Some(400), None)).unwrap();
        let dr100 = dir.join("DSCF0100.RAF");
        std::fs::write(&dr100, raf_head(Some(1), Some(100), None)).unwrap();
        let auto = dir.join("DSCF0200.raf");
        std::fs::write(&auto, raf_head(Some(0), Some(100), Some(200))).unwrap();
        let before = heads();
        assert_eq!(frame_start(&dr400).lift, Some(2.0));
        assert_eq!(frame_start(&auto).lift, Some(1.0));
        assert_eq!(frame_start(&dr100).lift, None);
        assert_eq!(heads() - before, 3, "one head each");
        assert_eq!(frame_start(Path::new("/nowhere/IMG_0001.CR3")).lift, None);
        assert_eq!(frame_start(Path::new("/nowhere/IMG_0001.JPG")).lift, None);
        assert_eq!(heads() - before, 3, "no other file opened");

        let load = |f: &Path, lift: Lift| {
            let (s, _) = load_sidecar_said(
                f,
                Some(Placement::Beside),
                Fresh::default(),
                frame_shape,
                lift,
            );
            s
        };
        let lift_of = |s: &Sidecar| s.line.current().lift;
        // No sidecar: the row's lift, nothing opened; read, once; or
        // not wanted, nothing opened and nothing given.
        let before = heads();
        assert_eq!(
            lift_of(&load(&dr400, Lift::Known(FrameStart::lifted(Some(2.0))))),
            Some(2.0)
        );
        assert_eq!(
            lift_of(&load(&dr400, Lift::Known(FrameStart::default()))),
            None
        );
        assert_eq!(lift_of(&read_sidecar_said(&dr400, Lift::Left).0), None);
        assert_eq!(heads(), before, "nothing opened");
        assert_eq!(lift_of(&load(&dr400, Lift::Read)), Some(2.0));
        assert_eq!(
            lift_of(&peek_sidecar(&dr400, Fresh::default(), Lift::Read).0),
            Some(2.0)
        );
        assert_eq!(lift_of(&load(&auto, Lift::Read)), Some(1.0));
        assert_eq!(heads() - before, 3, "one head a read");
        let (off, _) = load_sidecar_said(&dr400, None, Fresh::default(), frame_shape, Lift::Read);
        assert_eq!(lift_of(&off), Some(2.0), "sidecars off too");
        let jpg = Path::new("/nowhere/IMG_0001.JPG");
        let picture = fresh_sidecar_lifted(
            jpg,
            Fresh::default(),
            Lift::Known(FrameStart::lifted(Some(2.0))),
        );
        assert_eq!(lift_of(&picture), None, "a picture has none");
        let s = fresh_sidecar_lifted(
            &dr400,
            Fresh::default(),
            Lift::Known(FrameStart::lifted(Some(2.0))),
        );
        assert!(never_developed(&s), "the frame untouched");

        // A hundred frames with no sidecar: from their rows, no head;
        // with rows not read for it, a head each.
        let many: Vec<std::path::PathBuf> = (0..100)
            .map(|i| {
                let f = dir.join(format!("DSCF1{i:03}.RAF"));
                std::fs::write(&f, raf_head(Some(1), Some(400), None)).unwrap();
                f
            })
            .collect();
        let before = heads();
        for f in &many {
            assert_eq!(
                lift_of(&load(f, Lift::Known(FrameStart::lifted(Some(2.0))))),
                Some(2.0)
            );
        }
        assert_eq!(heads(), before, "a hundred from their rows: none read");
        for f in &many {
            assert_eq!(lift_of(&load(f, Lift::Read)), Some(2.0));
        }
        assert_eq!(heads() - before, 100, "a hundred read: one head each");

        // A step recorded on the lifted start (a sync of the Noise
        // section, which seeds nothing) keeps the lift through the file.
        let mut s = load(&dr400, Lift::Read);
        let mut noisy = Edit::default();
        noisy.noise.strength = 0.9;
        let sync = Preset::from_edit("", &noisy, &[Section::Noise]);
        assert!(s.record(sync.applied(s.line.current())));
        s.save(&dr400).unwrap();
        let before = heads();
        let back = load(&dr400, Lift::Read);
        assert!(back.line.recorded());
        assert_eq!(lift_of(&back), Some(2.0));
        assert_eq!(back.line.current().noise.strength, 0.9);
        assert_eq!(heads(), before, "a recorded line: the head not read");

        // A rating alone holds no state: lifted.
        let mut rated = Sidecar::default();
        rated.meta.rating = 2;
        rated.save(&dr400).unwrap();
        let read = load(&dr400, Lift::Read);
        assert_eq!(read.meta.rating, 2);
        assert_eq!(lift_of(&read), Some(2.0));
        // An earlier build's edit, and one whose history ends back at
        // the default: recorded, never lifted, the head never read.
        let mut earlier = Sidecar::default();
        let mut e = Edit::default();
        e.light.exposure = 0.3;
        earlier.record(e);
        earlier.save(&dr400).unwrap();
        let before = heads();
        assert_eq!(lift_of(&load(&dr400, Lift::Read)), None);
        assert!(earlier.record(Edit::default()));
        earlier.save(&dr400).unwrap();
        let back = load(&dr400, Lift::Read);
        assert!(back.line.recorded());
        assert_eq!(back.line.current(), &Edit::default());
        assert_eq!(lift_of(&back), None);
        assert_eq!(heads(), before, "no head read for a recorded line");
    }

    /// A version another writer made with no state (one from the
    /// Original), met by a save of a copy read before it: the file is
    /// taken or joined, and that version's line, which the copy never
    /// read, still carries the frame's lift, so its first state does.
    #[test]
    fn a_version_with_no_state_met_by_a_save_carries_the_lift() {
        use greycard_core::testing::raf::raf_head;
        let dir = greycard_core::testing::Scratch::new("met-lift");
        let dr400 = dir.join("DSCF0400.RAF");
        std::fs::write(&dr400, raf_head(Some(1), Some(400), None)).unwrap();
        let mut rated = Sidecar::default();
        rated.meta.rating = 1;
        rated.save(&dr400).unwrap();
        let load = || {
            load_sidecar_said(
                &dr400,
                Some(Placement::Beside),
                Fresh::default(),
                frame_shape,
                Lift::Read,
            )
            .0
        };
        for meta_too in [false, true] {
            let mut ours = load();
            assert_eq!(ours.line.current().lift, Some(2.0));
            let mut theirs = load();
            let id = theirs
                .new_version_from_original(
                    Edit {
                        lift: frame_start(&dr400).lift,
                        ..Edit::default()
                    },
                    None,
                )
                .unwrap();
            let stamp = greycard_edit::sync::Stamp::now();
            theirs
                .save_checked(&dr400, Placement::Beside, &stamp)
                .unwrap();
            if meta_too {
                ours.meta.rating = 4;
            }
            ours.save_checked(&dr400, Placement::Beside, &stamp)
                .unwrap();
            let v = ours.version(&id).expect("their version taken");
            assert!(!v.line.recorded());
            assert_eq!(v.line.current().lift, Some(2.0), "meta {meta_too}");
        }
    }

    /// A star is not a develop: the sidecar a rating makes still has
    /// nothing of a develop in it, so the frame's learned blend is
    /// still waiting for its ISO.
    #[test]
    fn a_rated_sidecar_is_still_undeveloped() {
        let mut sidecar = Sidecar::default();
        assert!(never_developed(&sidecar));
        sidecar.meta.rating = 3;
        assert!(never_developed(&sidecar));
        let mut edit = Edit::default();
        edit.light.exposure = 0.5;
        assert!(sidecar.record(edit));
        assert!(!never_developed(&sidecar));
    }

    /// A peek says nothing of what it found, where the window's read of
    /// the same files says each thing: a sidecar that will not read and
    /// an orientation an XMP asks to be measured against a raw that will
    /// not say it.
    #[test]
    fn a_peek_is_quiet_where_a_read_says_what_it_found() {
        let dir = greycard_core::testing::Scratch::new("peek-quiet");
        let raw = dir.join("IMG_0001.CR3");
        std::fs::write(&raw, b"not a raw").unwrap();
        std::fs::write(Sidecar::path_in(&raw, Placement::Beside), b"{ not json").unwrap();
        std::fs::write(
            xmp::short_path(&raw),
            r#"<x:xmpmeta xmlns:x="adobe:ns:meta/">
 <rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#">
  <rdf:Description rdf:about=""
    xmlns:tiff="http://ns.adobe.com/tiff/1.0/" tiff:Orientation="6"/>
 </rdf:RDF>
</x:xmpmeta>"#,
        )
        .unwrap();
        let said_now = || SAID.with(|s| std::mem::take(&mut *s.borrow_mut()));
        said_now();
        let (_, trouble) = peek_sidecar(&raw, Fresh::default(), Lift::Read);
        assert!(matches!(trouble, Some(Trouble::Unreadable(_))));
        assert_eq!(said_now(), Vec::<String>::new(), "the peek says nothing");
        let (_, trouble) = read_sidecar_said(&raw, Lift::Read);
        assert!(matches!(trouble, Some(Trouble::Unreadable(_))));
        let lines = said_now();
        assert!(
            lines
                .iter()
                .any(|l| l.starts_with("greycard_edit_io::on_disk ")
                    && l.ends_with("; starting from the default edit")),
            "{lines:?}"
        );
        assert!(
            lines.iter().any(|l| l.contains(": orientation: ")),
            "{lines:?}"
        );
        // An XMP beside it that will not parse.
        let broken = dir.join("IMG_0002.CR3");
        std::fs::write(&broken, b"not a raw").unwrap();
        std::fs::write(xmp::short_path(&broken), b"<x:xmpmeta <<< not xml").unwrap();
        peek_sidecar(&broken, Fresh::default(), Lift::Read);
        assert_eq!(said_now(), Vec::<String>::new(), "the peek says nothing");
        read_sidecar_said(&broken, Lift::Read);
        let lines = said_now();
        assert!(
            lines.iter().any(|l| l.starts_with("greycard_edit_io::xmp ")
                && l.ends_with("; the sidecar's meta stands")),
            "{lines:?}"
        );
    }

    /// An uncompressed grey TIFF `w` by `h`, its pixels black: a frame
    /// whose header says its shape, made here rather than kept as a file.
    fn tiny_tiff(w: u16, h: u16) -> Vec<u8> {
        let entries: [(u16, u16, u32); 9] = [
            (256, 3, u32::from(w)),
            (257, 3, u32::from(h)),
            (258, 3, 8),
            (259, 3, 1),
            (262, 3, 1),
            (273, 4, 8 + 2 + 9 * 12 + 4),
            (277, 3, 1),
            (278, 3, u32::from(h)),
            (279, 4, u32::from(w) * u32::from(h)),
        ];
        let mut out = b"II*\0".to_vec();
        out.extend(8u32.to_le_bytes());
        out.extend((entries.len() as u16).to_le_bytes());
        for (tag, kind, value) in entries {
            out.extend(tag.to_le_bytes());
            out.extend(kind.to_le_bytes());
            out.extend(1u32.to_le_bytes());
            if kind == 3 {
                out.extend((value as u16).to_le_bytes());
                out.extend([0, 0]);
            } else {
                out.extend(value.to_le_bytes());
            }
        }
        out.extend(0u32.to_le_bytes());
        out.extend(std::iter::repeat_n(0u8, usize::from(w) * usize::from(h)));
        out
    }

    /// A file whose turned states it has no shape for (a copy turned by
    /// a build before version 10 joined with one placed under the old
    /// turn here, or a file cut by hand): read by a reader off the
    /// window's thread, the frame's own header says the shape, and every
    /// state shows right. Read by one that measures later (the window),
    /// nothing of the frame is read and the states wait. A turned file
    /// with nothing waiting reads no header at all.
    #[test]
    fn a_state_waiting_on_the_shape_is_shown_by_its_frame_s_header() {
        let dir = greycard_core::testing::Scratch::new("header");
        let raw = dir.join("IMG_0001.tif");
        std::fs::write(&raw, tiny_tiff(6, 4)).unwrap();
        let mut s = Sidecar::default();
        let mut placed = Edit::default();
        placed
            .retouch
            .patches
            .push(greycard_edit::retouch::Patch::default());
        s.record(placed);
        assert!(s.turn_by(1, Some(1.5)).is_some());
        let mut cut = s.clone();
        cut.shape = None;
        std::fs::write(Sidecar::path_for(&raw), cut.to_json()).unwrap();
        let headers = || HEADERS_READ.with(std::cell::Cell::get);
        let was = headers();
        let (read, _) = read_sidecar_said(&raw, Lift::Read);
        assert!(!read.needs_frame());
        assert_eq!(read.line.current(), s.line.current());
        assert_eq!(headers(), was + 1);
        let (later, _) = load_sidecar_said(
            &raw,
            Some(Placement::Beside),
            Fresh::default(),
            |_, _| None,
            Lift::Read,
        );
        assert!(later.current_waits(), "measured later, by its reader");
        assert_eq!(headers(), was + 1, "no header read");
        // Nothing waiting: nothing read.
        let mut cropped = Sidecar::default();
        let mut crop = Edit::default();
        crop.geometry.crop = Some(greycard_edit::geometry::Crop::of([0.1, 0.2, 0.5, 0.6]));
        cropped.record(crop);
        assert!(cropped.turn_by(1, None).is_some());
        cropped.save(&raw).unwrap();
        let (read, _) = read_sidecar_said(&raw, Lift::Read);
        assert_eq!(read.turn, 1);
        assert_eq!(headers(), was + 1, "no header read");
    }

    /// The packet Lightroom saves into a picture: a title, a caption,
    /// two keywords, four stars, and a green label.
    const THEIR_WORDS: &str = r#"<x:xmpmeta xmlns:x="adobe:ns:meta/">
 <rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#">
  <rdf:Description rdf:about=""
    xmlns:dc="http://purl.org/dc/elements/1.1/"
    xmlns:xmp="http://ns.adobe.com/xap/1.0/"
    xmp:Rating="4" xmp:Label="Green">
   <dc:title><rdf:Alt><rdf:li xml:lang="x-default">Dusk</rdf:li></rdf:Alt></dc:title>
   <dc:description><rdf:Alt><rdf:li xml:lang="x-default">From the quay</rdf:li></rdf:Alt></dc:description>
   <dc:subject><rdf:Bag><rdf:li>sea</rdf:li><rdf:li>rocks</rdf:li></rdf:Bag></dc:subject>
  </rdf:Description>
 </rdf:RDF>
</x:xmpmeta>"#;

    /// A JPEG's head made here: its start, its XMP segment holding
    /// `packet`, and its scan with a few bytes; nothing a decoder would
    /// show, and nothing a load of the sidecar asks it to.
    fn jpeg_holding(packet: &[u8]) -> Vec<u8> {
        let header = b"http://ns.adobe.com/xap/1.0/\0";
        let mut file = vec![0xff, 0xd8, 0xff, 0xe1];
        file.extend(((2 + header.len() + packet.len()) as u16).to_be_bytes());
        file.extend(header);
        file.extend(packet);
        file.extend([0xff, 0xda, 0, 4, 1, 2, 0x55, 0x55, 0xff, 0xd9]);
        file
    }

    /// A load of a JPEG with nothing beside it lays the words in its
    /// packet, as read; an XMP beside it wins outright, its words alone;
    /// a `.gcd` keeps what it says and its rating, the packet filling
    /// only what it never said; a packet cut short gives nothing; and
    /// a read on the window's thread lays what the row gives and opens
    /// nothing.
    #[test]
    fn a_picture_s_own_words_are_laid_where_nothing_beside_says_any() {
        let dir = greycard_core::testing::Scratch::new("words-inside");
        let load = |f: &Path| {
            let beside = Some(Placement::Beside);
            load_sidecar_said(f, beside, Fresh::default(), |_, _| None, Lift::Left).0
        };
        let bare = dir.join("a.jpg");
        std::fs::write(&bare, jpeg_holding(THEIR_WORDS.as_bytes())).unwrap();
        let s = load(&bare);
        assert_eq!(
            (s.meta.title.as_str(), s.meta.caption.as_str()),
            ("Dusk", "From the quay")
        );
        assert_eq!(s.meta.keywords, ["sea", "rocks"]);
        assert_eq!(
            (s.meta.rating, s.meta.label),
            (4, greycard_edit::meta::Label::Green)
        );
        assert!(Sidecar::find(&bare).is_none(), "nothing written");

        let beside = dir.join("b.jpg");
        std::fs::write(&beside, jpeg_holding(THEIR_WORDS.as_bytes())).unwrap();
        std::fs::write(
            xmp::short_path(&beside),
            r#"<x:xmpmeta xmlns:x="adobe:ns:meta/"><rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#"><rdf:Description rdf:about="" xmlns:dc="http://purl.org/dc/elements/1.1/"><dc:subject><rdf:Bag><rdf:li>harbor</rdf:li></rdf:Bag></dc:subject></rdf:Description></rdf:RDF></x:xmpmeta>"#,
        )
        .unwrap();
        let s = load(&beside);
        assert_eq!(s.meta.keywords, ["harbor"], "the XMP beside wins");
        assert!(s.meta.title.is_empty() && s.meta.caption.is_empty());
        assert_eq!(s.meta.label, greycard_edit::meta::Label::None);

        let ours = dir.join("c.jpg");
        std::fs::write(&ours, jpeg_holding(THEIR_WORDS.as_bytes())).unwrap();
        let mut gcd = Sidecar::default();
        gcd.meta.set_caption("Ours");
        gcd.save(&ours).unwrap();
        let before = std::fs::read(Sidecar::path_in(&ours, Placement::Beside)).unwrap();
        let s = load(&ours);
        assert_eq!(s.meta.caption, "Ours", "the .gcd's word stands");
        assert_eq!(
            s.meta.keywords,
            ["sea", "rocks"],
            "what it never said, filled"
        );
        assert_eq!(s.meta.title, "Dusk");
        assert_eq!(s.meta.rating, 0, "the .gcd's rating, none included");
        let after = std::fs::read(Sidecar::path_in(&ours, Placement::Beside)).unwrap();
        assert_eq!(before, after, "nothing written");

        let cut = dir.join("d.jpg");
        let whole = jpeg_holding(THEIR_WORDS.as_bytes());
        std::fs::write(&cut, &whole[..whole.len() / 2]).unwrap();
        assert!(
            load(&cut).meta.is_empty(),
            "a packet cut short gives nothing"
        );

        // The window's read for an export: what the row gives, the file
        // never opened (a file that is not there is not missed).
        let gone = dir.join("gone.jpg");
        let given = xmp::inside(&greycard_core::decode::CameraRating {
            packet: Some(THEIR_WORDS.as_bytes().to_vec()),
            tag: None,
        });
        let s = read_words(&gone, Fresh::default(), given);
        assert_eq!(s.meta.keywords, ["sea", "rocks"]);
        assert_eq!(s.meta.title, "Dusk");
        assert!(
            read_words(&gone, Fresh::default(), Default::default())
                .meta
                .is_empty()
        );
    }
}
