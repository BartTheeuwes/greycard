use std::sync::mpsc::{Receiver, channel};
use std::time::Duration;

use super::*;

/// The state's file manager taken over: what it is asked for, in turn.
pub(crate) fn asked(state: &Rc<Shared>) -> Receiver<Target> {
    let (tx, rx) = channel();
    let tx = std::sync::Mutex::new(tx);
    state.borrow_mut().work.export_reveal.opener = Arc::new(move |target| {
        tx.lock().unwrap().send(target.clone()).unwrap();
        Ok(())
    });
    rx
}

/// The next thing the file manager is asked for.
pub(crate) fn next(rx: &Receiver<Target>) -> Target {
    rx.recv_timeout(Duration::from_secs(30))
        .expect("the file manager asked")
}

fn written(paths: &[PathBuf]) -> Written {
    let mut w = Written::default();
    paths.iter().for_each(|p| w.add(p));
    w
}

/// One file is shown itself, and its folder once it has gone; of
/// several, the first one's folder; and nothing written is nothing.
#[test]
fn a_lone_file_is_shown_and_several_open_the_firsts_folder() {
    let dir = crate::testing::scratch_dir("reveal-target");
    let (a, b) = (dir.join("a"), dir.join("b"));
    std::fs::create_dir_all(&a).unwrap();
    std::fs::create_dir_all(&b).unwrap();
    let (one, two) = (a.join("IMG_1.jpg"), b.join("IMG_2.jpg"));
    std::fs::write(&one, b"").unwrap();
    let target = |paths: &[PathBuf]| written(paths).target().map(|t| t.map_err(|(f, _)| f));
    assert_eq!(target(&[]), None);
    assert_eq!(
        target(std::slice::from_ref(&one)),
        Some(Ok(Target::File(one.clone())))
    );
    assert_eq!(
        target(&[one, two.clone()]),
        Some(Ok(Target::Folder(a))),
        "the first frame's, of several folders"
    );
    // The file deleted since.
    assert_eq!(
        target(std::slice::from_ref(&two)),
        Some(Ok(Target::Folder(b.clone())))
    );
    // Its folder gone as well.
    let gone = b.join("gone").join("IMG_3.jpg");
    assert_eq!(target(&[gone]), Some(Err(b.join("gone"))));
    // And a file in the folder's place is not opened for it.
    std::fs::write(b.join("file"), b"").unwrap();
    let inside = b.join("file").join("IMG_4.jpg");
    assert_eq!(target(&[inside]), Some(Err(b.join("file"))));
    crate::testing::remove_dir_retry(&dir);
}

/// A folder gone since, and a file manager that would not start, are
/// said, and the first asks no file manager.
#[test]
fn a_folder_that_is_gone_is_said_and_not_asked_for() {
    let dir = crate::testing::scratch_dir("reveal-gone");
    let file = dir.join("IMG_1.jpg");
    let fails: Opener = Arc::new(|_| anyhow::bail!("none here"));
    let never: Opener = Arc::new(|t| panic!("asked for {t:?}"));
    std::fs::write(&file, b"").unwrap();
    assert_eq!(
        shown(&written(std::slice::from_ref(&file)), &fails),
        Some(tr!(
            "could not show {}: {e}",
            file.display(),
            e = "none here"
        ))
    );
    let gone = dir.join("gone");
    assert_eq!(
        shown(&written(&[gone.join("IMG_1.jpg")]), &never),
        Some(tr!("{folder} is not there", folder = gone.display()))
    );
    assert_eq!(shown(&Written::default(), &never), None);
    crate::testing::remove_dir_retry(&dir);
}

/// The switch is kept across a restart, and is off until flipped.
#[test]
fn the_switch_is_remembered() {
    use crate::panel::startup::remember;
    let app = crate::testing::window(1);
    assert!(!remember(&app).export_reveal_done);
    app.set_export_reveal_done(true);
    let kept = serde_json::to_string(&remember(&app)).unwrap();
    let read: crate::settings::Settings = serde_json::from_str(&kept).unwrap();
    assert!(read.export_reveal_done);
}
