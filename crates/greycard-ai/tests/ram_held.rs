//! What the process holds, and where a freed block goes, read off the
//! system (`ram::held`, `ram::freed_memory`): one test in a binary of
//! its own, since the reading is the whole process's and a test beside
//! it would move it.

use greycard_ai::ram::{Freed, PROBE, freed_memory, held, physical};

/// A block written to is counted while it is held, where the system has
/// a reader. glibc maps one of the try's size on its own and gives it
/// back at once; the Mac's answer is printed, not known here.
#[test]
fn what_the_process_holds_is_read() {
    let read = cfg!(any(target_os = "linux", target_os = "macos"));
    let before = held();
    assert_eq!(before.is_some(), read);
    let block = std::hint::black_box(vec![1u8; PROBE]);
    let with = held();
    if let Some((before, with)) = before.zip(with) {
        assert!(before > 0 && before < physical().unwrap(), "{before}");
        assert!(
            with > before + PROBE as u64 / 2,
            "{before} before, {with} with"
        );
    }
    drop(block);
    let here = freed_memory();
    println!("a freed block here is {here:?}");
    if !read || cfg!(all(target_os = "linux", target_env = "gnu")) {
        assert_eq!(here, Freed::GivenBack);
    }
}
