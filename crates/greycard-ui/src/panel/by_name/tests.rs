use std::path::Path;
use std::rc::Rc;

use greycard_core::dcp::{Dcp, HueSatMap};
use greycard_core::image::WorkingImage;
use greycard_edit::Edit;
use greycard_edit_io::Stores;
use greycard_edit_io::disk::touches_here;
use greycard_edit_io::kept::stall;

use super::*;
use crate::Shared;
use crate::panel::assets::land_next;
use crate::panel::picture::finish_shown;
use crate::testing::{LooksHere, PROFILE_STORE, folder, state_for, window};

/// A table of `n` nodes a side holding `v` at each.
fn cube(n: usize, v: f32) -> String {
    format!("LUT_3D_SIZE {n}\n") + &format!("{v:.6} {v:.6} {v:.6}\n").repeat(n * n * n)
}

fn put(here: &LooksHere, name: &str, v: f32) -> PathBuf {
    let path = here.dir().join(format!("{name}.cube"));
    std::fs::write(&path, cube(2, v)).unwrap();
    path
}

fn through(name: &str) -> Edit {
    Edit {
        look_lut: LookLut {
            enabled: true,
            lut: LutChoice::Named(name.into()),
            strength: 0.6,
        },
        ..Edit::default()
    }
}

struct Open {
    app: App,
    state: Rc<Shared>,
    _worker: Rc<crate::worker::Worker>,
    here: LooksHere,
}

/// A frame open, its look folder and its profile folder the test's own.
fn open(what: &str) -> Open {
    let here = LooksHere::new(what);
    let profiles = here.0.join("profiles");
    std::fs::create_dir_all(&profiles).unwrap();
    PROFILE_STORE.with(|s| *s.borrow_mut() = Some(profiles));
    let app = window(2);
    let (state, worker) = state_for(&app, folder(2));
    app.invoke_select(0);
    Open {
        app,
        state,
        _worker: worker,
        here,
    }
}

impl Drop for Open {
    fn drop(&mut self) {
        PROFILE_STORE.with(|s| *s.borrow_mut() = None);
    }
}

impl Open {
    /// The look a draw of `edit` is handed, and that the draw looked at
    /// nothing on disk.
    fn draw(&self, edit: &Edit) -> Option<Look> {
        let touched = touches_here();
        let mut st = self.state.borrow_mut();
        let kind = st.develop.drawn_kind;
        let look = finish_shown(&mut st, &self.app, edit, kind).1;
        assert_eq!(touches_here(), touched, "the draw touched the disk");
        look
    }

    /// What the threads answer taken in until `done`.
    fn until(&self, done: impl Fn(&State) -> bool) {
        while !done(&self.state.borrow()) {
            land_next(&self.state, &self.app);
        }
    }

    fn landed(&self) {
        self.until(|st| !st.develop.by_name.out());
    }

    /// The table a read made at once gives.
    fn table(&self, edit: &Edit) -> Look {
        edit.look_lut
            .look_under(&self.stores(), edit.display_curve)
            .expect("its table")
    }

    fn stores(&self) -> Stores {
        Stores {
            profiles: Some(self.here.0.join("profiles")),
            looks: Some(self.here.dir()),
        }
    }
}

fn value(look: &Option<Look>) -> Option<f32> {
    look.as_ref().map(|l| l.lut.sample([0.5; 3])[0])
}

fn near(look: &Option<Look>, v: f32) -> bool {
    value(look).is_some_and(|got| (got - v).abs() < 1e-4)
}

/// A look chosen is read on a thread, the last one drawn meanwhile, and
/// then it is the very table an export reads, at the edit's strength.
#[test]
fn a_look_chosen_is_drawn_when_its_table_is_in() {
    let o = open("chosen");
    put(&o.here, "One", 0.25);
    put(&o.here, "Two", 0.75);
    let (one, two) = (through("One"), through("Two"));
    assert!(o.draw(&one).is_none(), "nothing before it to stand on");
    assert!(!crate::panel::startup::nothing_to_come(&o.state.borrow()));
    o.landed();
    let drawn = o.draw(&one);
    assert!(near(&drawn, 0.25));
    assert!(Arc::ptr_eq(
        &drawn.as_ref().unwrap().lut,
        &o.table(&one).lut
    ));
    assert_eq!(drawn.unwrap().strength, 0.6);

    assert!(near(&o.draw(&two), 0.25), "the last look stands");
    assert!(o.state.borrow().develop.by_name.out());
    o.landed();
    assert!(near(&o.draw(&two), 0.75));

    // One read before is drawn at once; tried again, since other tests
    // of the process forget every table read.
    assert!((0..50).any(|_| {
        o.draw(&two);
        o.landed();
        let at_once = near(&o.draw(&one), 0.25);
        o.landed();
        at_once
    }));
}

/// A table replaced under its name, and one deleted: the next draw asks,
/// and stands on what it had until the answer.
#[test]
fn a_look_fitted_again_or_deleted_is_read_again_off_the_thread() {
    let o = open("refit");
    let path = put(&o.here, "One", 0.25);
    let one = through("One");
    o.draw(&one);
    o.landed();
    assert!(near(&o.draw(&one), 0.25));
    // Another length, so it is another file whatever its clock says.
    std::fs::write(&path, cube(3, 0.75)).unwrap();
    greycard_edit_io::looks::forget();
    o.state.borrow_mut().develop.look_for = None;
    assert!(near(&o.draw(&one), 0.25));
    o.landed();
    assert!(near(&o.draw(&one), 0.75));
    std::fs::remove_file(&path).unwrap();
    greycard_edit_io::looks::forget();
    o.state.borrow_mut().develop.look_for = None;
    o.draw(&one);
    o.landed();
    assert!(o.draw(&one).is_none(), "a missing look is no look");
}

/// Of looks chosen one after another the last is drawn, whichever's read
/// ends last; and a read that does not end holds up no other.
#[test]
fn the_last_look_chosen_is_drawn_and_a_read_that_hangs_holds_none() {
    let o = open("hang");
    let slow = put(&o.here, "Slow", 0.25);
    put(&o.here, "Quick", 0.75);
    let hung = stall::reads_of(&slow);
    o.draw(&through("Slow"));
    assert!(o.state.borrow().develop.by_name.out());
    // The window goes on: no look, then another one.
    assert!(o.draw(&Edit::default()).is_none());
    assert!(!o.state.borrow().develop.by_name.out());
    o.draw(&through("Quick"));
    o.landed();
    assert!(near(&o.draw(&through("Quick")), 0.75));
    drop(hung);
    // The slow one's answer comes, to nobody.
    o.until(|st| st.develop.by_name.look.asks().readers == 0);
    assert!(near(&o.draw(&through("Quick")), 0.75));
}

/// An export asked while the window still waits for the table waits for
/// it on its own thread, and is the export made with the table in.
#[test]
fn an_export_meanwhile_is_made_with_the_table_itself() {
    let o = open("export");
    let path = put(&o.here, "One", 0.25);
    let one = through("One");
    let render = |stores: Stores, edit: Edit| {
        let image = WorkingImage::from_data(4, 2, vec![0.2; 24]).unwrap();
        greycard_render::export::render(
            &image,
            &edit,
            &stores,
            (4, 2),
            &Default::default(),
            &Default::default(),
            1.0,
            None,
            crate::finish::Source::default(),
            None,
            None,
        )
        .pixels
    };
    let bytes = |p: greycard_render::export::Pixels| match p {
        greycard_render::export::Pixels::Eight(v) => v,
        greycard_render::export::Pixels::Sixteen(v) => {
            v.into_iter().flat_map(u16::to_le_bytes).collect()
        }
    };
    let hung = stall::reads_of(&path);
    assert!(o.draw(&one).is_none());
    let (stores, edit) = (o.stores(), one.clone());
    let export = std::thread::spawn(move || render(stores, edit));
    std::thread::sleep(std::time::Duration::from_millis(100));
    assert!(!export.is_finished(), "it waits for the table");
    drop(hung);
    let made = bytes(export.join().unwrap());
    assert_eq!(made, bytes(render(o.stores(), one.clone())));
    let mut plain = one.clone();
    plain.look_lut.enabled = false;
    assert_ne!(made, bytes(render(o.stores(), plain)));
    o.landed();
}

/// Another frame's look is no stand-in for this one's.
#[test]
fn the_look_of_the_frame_left_is_not_drawn_on_the_next() {
    let o = open("next");
    put(&o.here, "One", 0.25);
    let two = put(&o.here, "Two", 0.75);
    o.draw(&through("One"));
    o.landed();
    assert!(near(&o.draw(&through("One")), 0.25));
    let hung = stall::reads_of(&two);
    frame_opened(&mut o.state.borrow_mut());
    assert!(o.draw(&through("Two")).is_none());
    drop(hung);
    o.landed();
    assert!(near(&o.draw(&through("Two")), 0.75));
}

fn put_profile(at: &Path, name: &str, dcp: &Dcp) -> PathBuf {
    let path = at.join(format!("{name}.dcp"));
    std::fs::write(&path, dcp.to_bytes()).unwrap();
    path
}

fn synthetic() -> Dcp {
    Dcp::from_bytes(&greycard_core::testing::dcp::synthetic()).unwrap()
}

/// A profile's tone curve is made when its file is in, and nothing reads
/// a value through a profile on its way.
#[test]
fn a_profile_s_curve_is_drawn_when_its_file_is_in() {
    let o = open("profile");
    let path = put_profile(&o.here.0.join("profiles"), "Own", &synthetic());
    let mut edit = Edit::default();
    edit.camera.profile = ProfileChoice::Named("Own".into());
    edit.camera.tone_curve = true;
    let tone = |o: &Open| {
        let touched = touches_here();
        let mut st = o.state.borrow_mut();
        let tone = crate::panel::startup::profile_tone(&mut st, &edit);
        assert_eq!(touches_here(), touched, "the draw touched the disk");
        tone
    };
    let hung = stall::reads_of(&path);
    assert!(tone(&o).is_none());
    {
        let mut st = o.state.borrow_mut();
        st.develop.edit = edit.clone();
        let touched = touches_here();
        assert!(!crate::panel::color::profile_in_hand(&mut st));
        assert_eq!(touches_here(), touched, "the panel touched the disk");
    }
    drop(hung);
    o.landed();
    assert!(crate::panel::color::profile_in_hand(
        &mut o.state.borrow_mut()
    ));
    let read = greycard_render::profile_tone::ProfileTone::of(&edit, &o.stores());
    assert!(read.is_some());
    assert!(tone(&o) == read);
}

/// How long the window's thread is held by a look and a profile chosen
/// and not read before, with the read on it as it was, and off it.
#[test]
#[ignore = "a measurement"]
fn measure_a_large_table_and_a_large_profile() {
    let o = open("measure");
    let looks: Vec<PathBuf> = (0..6)
        .map(|i| {
            let path = o.here.dir().join(format!("L{i}.cube"));
            std::fs::write(&path, cube(64, 0.1 * i as f32)).unwrap();
            path
        })
        .collect();
    let mut large = synthetic();
    large.look = Some(HueSatMap::identity(90, 30, 30));
    let profiles: Vec<PathBuf> = (0..6)
        .map(|i| put_profile(&o.here.0.join("profiles"), &format!("P{i}"), &large))
        .collect();
    let bytes = |p: &PathBuf| std::fs::metadata(p).unwrap().len();
    println!(
        "table {} bytes, profile {} bytes",
        bytes(&looks[0]),
        bytes(&profiles[0])
    );
    let ms = |t: std::time::Instant| t.elapsed().as_secs_f64() * 1e3;
    let stores = o.stores();
    for i in 0..3 {
        let edit = through(&format!("L{i}"));
        let t = std::time::Instant::now();
        edit.look_lut
            .look_under(&stores, edit.display_curve)
            .unwrap();
        let before = ms(t);
        let edit = through(&format!("L{}", i + 3));
        let t = std::time::Instant::now();
        o.draw(&edit);
        let after = ms(t);
        let t = std::time::Instant::now();
        o.landed();
        println!(
            "look: before {before:.1} ms, after {after:.3} ms, in after {:.1} ms",
            ms(t)
        );
        let t = std::time::Instant::now();
        greycard_edit::Loader::profile(&stores, &format!("P{i}")).unwrap();
        let before = ms(t);
        let mut st = o.state.borrow_mut();
        let t = std::time::Instant::now();
        let choice = ProfileChoice::Named(format!("P{}", i + 3));
        let known = profile(&mut st, |st| &mut st.develop.by_name.profile, &choice);
        let after = ms(t);
        assert!(known.is_none());
        drop(st);
        o.landed();
        println!("profile: before {before:.1} ms, after {after:.3} ms");
    }
}

/// The frame stepped to names the look the last one was still waiting
/// for: what stood in for it there does not stand in here.
#[test]
fn a_stand_in_is_not_carried_to_a_frame_of_the_same_look() {
    let o = open("same");
    put(&o.here, "One", 0.25);
    let two = put(&o.here, "Two", 0.75);
    o.draw(&through("One"));
    o.landed();
    assert!(near(&o.draw(&through("One")), 0.25));
    let hung = stall::reads_of(&two);
    assert!(near(&o.draw(&through("Two")), 0.25));
    frame_opened(&mut o.state.borrow_mut());
    assert!(o.draw(&through("Two")).is_none());
    drop(hung);
    o.landed();
    assert!(near(&o.draw(&through("Two")), 0.75));
}

/// A tone curve switched off while its profile is out leaves nothing to
/// wait for.
#[test]
fn a_tone_curve_switched_off_waits_for_no_profile() {
    let o = open("tone-off");
    let path = put_profile(&o.here.0.join("profiles"), "Own", &synthetic());
    let mut edit = Edit::default();
    edit.camera.profile = ProfileChoice::Named("Own".into());
    edit.camera.tone_curve = true;
    let _hung = stall::reads_of(&path);
    let mut st = o.state.borrow_mut();
    assert!(crate::panel::startup::profile_tone(&mut st, &edit).is_none());
    assert!(st.develop.by_name.out());
    edit.camera.tone_curve = false;
    assert!(crate::panel::startup::profile_tone(&mut st, &edit).is_none());
    assert!(!st.develop.by_name.out());
}
