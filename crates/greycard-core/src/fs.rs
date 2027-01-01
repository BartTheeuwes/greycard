//! A rename into place that waits out a moment's hold: on Windows a
//! scanner, a sync client, or an indexer that has the old file open
//! refuses the rename over it for as long as it holds it, often a few
//! milliseconds. Elsewhere a rename over an open file succeeds, so
//! there it is a plain rename.
//!
//! And a flush that a volume cannot do in full falls back to the one
//! it can ([`sync_file`]): on Apple's systems std's sync is
//! `F_FULLFSYNC`, which a network share often refuses.

use std::io;
use std::path::Path;
use std::time::Duration;

/// `ERROR_ACCESS_DENIED`: what Windows returns for a rename over a
/// file someone holds open without delete sharing, and for a folder
/// renamed while a file under it is open.
pub(crate) const ERROR_ACCESS_DENIED: i32 = 5;
/// `ERROR_SHARING_VIOLATION`: the file is open in a way that does not
/// share what the rename needs.
pub(crate) const ERROR_SHARING_VIOLATION: i32 = 32;
/// `ERROR_LOCK_VIOLATION`: a part of the file is locked.
pub(crate) const ERROR_LOCK_VIOLATION: i32 = 33;

/// The waits between tries: ten tries, the waits growing by 40 ms, so
/// 1.8 s in all before the last error is given up.
#[cfg_attr(not(any(windows, test)), allow(dead_code))]
pub(crate) const WAITS: [Duration; 9] = {
    let mut w = [Duration::ZERO; 9];
    let mut i = 0;
    while i < 9 {
        w[i] = Duration::from_millis(40 * (i as u64 + 1));
        i += 1;
    }
    w
};

/// Why a file was refused unread ([`open_regular`], [`read_regular`]):
/// what an error of theirs carries, told from the system's own of the
/// same kind by [`is_refused`]. It reads as any failed read does, since
/// a window may show it; which it was goes to the log.
#[derive(Debug)]
struct Refused;

impl std::fmt::Display for Refused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        #[cfg(unix)]
        let code = libc::EIO;
        // `ERROR_READ_FAULT`.
        #[cfg(not(unix))]
        let code = 30;
        io::Error::from_raw_os_error(code).fmt(f)
    }
}

impl std::error::Error for Refused {}

/// Whether `e` is our own refusal of a file, no regular one or too
/// large, and not an error the system gave.
pub fn is_refused(e: &io::Error) -> bool {
    e.get_ref().is_some_and(|e| e.is::<Refused>())
}

/// The refusal of the file at `path`, and `why` said in the log, once a
/// run: a folder's pass and a frame's saves meet it again and again.
fn refuse(path: &Path, kind: io::ErrorKind, why: &str) -> io::Error {
    use std::collections::BTreeSet;
    static SAID: std::sync::Mutex<BTreeSet<std::path::PathBuf>> =
        std::sync::Mutex::new(BTreeSet::new());
    let mut said = SAID.lock().unwrap_or_else(|e| e.into_inner());
    if said.insert(path.to_path_buf()) {
        log::warn!("{}: {why}; not read", path.display());
    }
    io::Error::new(kind, Refused)
}

/// The file at `path` opened for reading, a regular one after any link.
/// Anything else is an error: a pipe would hold the open until somebody
/// wrote to it, and a device may never end. A folder is the system's own
/// error for one read, the rest our refusal ([`is_refused`]) of kind
/// `InvalidInput`. For a file found beside a picture, which anybody may
/// have put there.
pub fn open_regular(path: &Path) -> io::Result<std::fs::File> {
    regular(path).map(|(file, _)| file)
}

/// [`open_regular`], and what the open file says of itself.
fn regular(path: &Path) -> io::Result<(std::fs::File, std::fs::Metadata)> {
    let checked = |meta: std::fs::Metadata| {
        if meta.is_file() {
            Ok(meta)
        } else if meta.is_dir() {
            #[cfg(unix)]
            let code = libc::EISDIR;
            #[cfg(not(unix))]
            let code = ERROR_ACCESS_DENIED;
            Err(io::Error::from_raw_os_error(code))
        } else {
            let kind = io::ErrorKind::InvalidInput;
            Err(refuse(path, kind, "not a regular file"))
        }
    };
    checked(std::fs::metadata(path)?)?;
    // A pipe swapped in between the two still holds this open; accepted.
    let file = std::fs::File::open(path)?;
    let meta = checked(file.metadata()?)?;
    Ok((file, meta))
}

/// `len` zeros, as `vec![0; len]` gives them: a large buffer is pages of
/// the system's nobody has touched. An error where they cannot be had,
/// for a length a file claims and nobody has read.
pub fn zeroed(len: usize) -> io::Result<Vec<u8>> {
    if len == 0 {
        return Ok(Vec::new());
    }
    let none = || io::Error::from(io::ErrorKind::OutOfMemory);
    let layout = std::alloc::Layout::array::<u8>(len).map_err(|_| none())?;
    // SAFETY: the layout's size is not zero, seen above.
    let at = unsafe { std::alloc::alloc_zeroed(layout) };
    if at.is_null() {
        return Err(none());
    }
    // SAFETY: `at` is the global allocator's, of `len` bytes at a `u8`'s
    // alignment, all of them zeros and so initialized, and nobody else's.
    Ok(unsafe { Vec::from_raw_parts(at, len, len) })
}

/// An empty buffer with room for `len` bytes, as `Vec::with_capacity`
/// makes one. An error where the room cannot be had.
pub fn with_room(len: usize) -> io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    bytes.try_reserve_exact(len)?;
    Ok(bytes)
}

/// The bytes of the regular file at `path` ([`open_regular`]), `most` of
/// them at the most: a larger one is our refusal ([`is_refused`]) of kind
/// `FileTooLarge`, its size asked first and the read stopped there
/// whatever it said. One there is no memory for is an error too.
pub fn read_regular(path: &Path, most: u64) -> io::Result<Vec<u8>> {
    #[cfg(any(test, feature = "testing"))]
    crate::testing::stalled(path);
    let (file, meta) = regular(path)?;
    if let Some(bytes) = read_to(file, meta.len(), most)? {
        return Ok(bytes);
    }
    let kind = io::ErrorKind::FileTooLarge;
    Err(refuse(path, kind, &format!("past {most} bytes")))
}

/// `file` whole, said to be `len` long, none when it is past `most`. The
/// room is made first and filled by one read, over a share a round trip,
/// and a second finds the end.
fn read_to(mut file: impl io::Read, len: u64, most: u64) -> io::Result<Option<Vec<u8>>> {
    use std::io::Read;
    if len > most {
        return Ok(None);
    }
    let room = usize::try_from(len).unwrap_or(usize::MAX);
    let mut bytes = zeroed(room)?;
    let mut at = 0;
    while at < room {
        match file.read(&mut bytes[at..]) {
            Ok(0) => break,
            Ok(n) => at += n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
    bytes.truncate(at);
    if at == room {
        // It may have grown since it was asked.
        let rest = (most - len).saturating_add(1);
        file.take(rest).read_to_end(&mut bytes)?;
    }
    Ok((bytes.len() as u64 <= most).then_some(bytes))
}

/// Whether the regular files at `a` and `b` ([`open_regular`]) hold the
/// same bytes: their lengths asked first, then a piece of each at a
/// time, so their size costs no memory.
pub fn same_bytes(a: &Path, b: &Path) -> io::Result<bool> {
    use std::io::Read;
    const PIECE: u64 = 64 << 10;
    let (mut a, mut b) = (open_regular(a)?, open_regular(b)?);
    if a.metadata()?.len() != b.metadata()?.len() {
        return Ok(false);
    }
    let (mut of_a, mut of_b) = (Vec::new(), Vec::new());
    loop {
        of_a.clear();
        of_b.clear();
        a.by_ref().take(PIECE).read_to_end(&mut of_a)?;
        b.by_ref().take(PIECE).read_to_end(&mut of_b)?;
        if of_a != of_b {
            return Ok(false);
        }
        if of_a.is_empty() {
            return Ok(true);
        }
    }
}

/// Rename `from` over `to`. On Windows a refusal because another
/// process holds `to` (or `from`) open is tried again, ten tries over
/// 1.8 s in all; any other error, or the hold lasting past the last
/// try, is returned as the rename gave it.
pub fn rename_into_place(from: &Path, to: &Path) -> io::Result<()> {
    rename_into_place_while(from, to, || true).map(drop)
}

/// [`rename_into_place`] while `still` holds, asked before each try: the
/// process that held `to` may have written it before it let go. False,
/// and nothing renamed, once it does not.
pub fn rename_into_place_while(
    from: &Path,
    to: &Path,
    still: impl FnMut() -> bool,
) -> io::Result<bool> {
    let renamed = while_still(
        still,
        || std::fs::rename(from, to),
        |op| when_let_go(op, to),
    );
    // What a look kept of either file, or of their folders' names, is
    // read again after it ([`crate::kept`]).
    crate::kept::forget(from);
    crate::kept::forget(to);
    renamed
}

/// `op` as `tries` makes it, `still` asked before each try; false once
/// that says no.
fn while_still(
    mut still: impl FnMut() -> bool,
    mut op: impl FnMut() -> io::Result<()>,
    tries: impl FnOnce(&mut dyn FnMut() -> io::Result<()>) -> io::Result<()>,
) -> io::Result<bool> {
    let mut holds = true;
    tries(&mut || {
        holds = still();
        if holds { op() } else { Ok(()) }
    })?;
    Ok(holds)
}

/// `op`, a rename onto `to`, tried again on Windows while another
/// process holds a file it needs, as [`rename_into_place`] does. A
/// read-only file at `to` gives the same error for as long as it is one,
/// so that is returned at once ([`marked_read_only`]).
pub fn when_let_go(op: impl FnMut() -> io::Result<()>, to: &Path) -> io::Result<()> {
    #[cfg(windows)]
    {
        retry_held(op, &WAITS, to)
    }
    #[cfg(not(windows))]
    {
        let _ = to;
        let mut op = op;
        op()
    }
}

/// Rename `from` to `to` only when nothing is at `to`, by what the
/// system has for it: `greycard_edit::rename_noreplace`, where its
/// contract is written, everywhere but on Windows.
#[cfg(not(windows))]
pub fn rename_noreplace(from: &Path, to: &Path) -> io::Result<&'static str> {
    #[cfg(any(all(target_os = "linux", target_env = "gnu"), target_os = "macos"))]
    {
        use std::os::unix::ffi::OsStrExt;
        let c = |p: &Path| std::ffi::CString::new(p.as_os_str().as_bytes());
        let (f, t) = (c(from)?, c(to)?);
        // SAFETY: both are null-terminated paths that outlive the
        // call, which only reads them.
        #[cfg(target_os = "linux")]
        let r = unsafe {
            libc::renameat2(
                libc::AT_FDCWD,
                f.as_ptr(),
                libc::AT_FDCWD,
                t.as_ptr(),
                libc::RENAME_NOREPLACE,
            )
        };
        // SAFETY: as above.
        #[cfg(target_os = "macos")]
        let r = unsafe { libc::renamex_np(f.as_ptr(), t.as_ptr(), libc::RENAME_EXCL) };
        if r == 0 {
            return Ok(if cfg!(target_os = "macos") {
                "renamex_np(RENAME_EXCL)"
            } else {
                "renameat2(RENAME_NOREPLACE)"
            });
        }
        let e = std::io::Error::last_os_error();
        let unsupported = matches!(
            e.raw_os_error(),
            Some(libc::EINVAL) | Some(libc::ENOSYS) | Some(libc::ENOTSUP)
        );
        if !unsupported {
            return Err(e);
        }
    }
    link_noreplace(from, to)
}

/// [`rename_noreplace`] where the system has no call for it, or the
/// volume does not support that call: a hard link under the new name,
/// refused when the name is taken, and the old name removed. A volume
/// without hard links gets a check and a rename.
#[cfg(not(windows))]
fn link_noreplace(from: &Path, to: &Path) -> io::Result<&'static str> {
    match std::fs::hard_link(from, to) {
        Ok(()) => std::fs::remove_file(from).map(|()| "a hard link and an unlink"),
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => Err(e),
        Err(_) => {
            if std::fs::symlink_metadata(to).is_ok() {
                return Err(std::io::Error::from(std::io::ErrorKind::AlreadyExists));
            }
            std::fs::rename(from, to).map(|()| "a check and a rename")
        }
    }
}

/// Whether `e` is Windows saying another process holds the file: one
/// of the three codes above. The codes are Windows' own, so this is
/// only asked there (and in the tests).
pub(crate) fn is_held(e: &io::Error) -> bool {
    matches!(
        e.raw_os_error(),
        Some(ERROR_ACCESS_DENIED | ERROR_SHARING_VIOLATION | ERROR_LOCK_VIOLATION)
    )
}

/// Whether the file at `to` is marked read-only: Windows refuses a
/// rename over it with [`ERROR_ACCESS_DENIED`], as it does one over a
/// file held open, and no wait ends that. Not a folder, whose mark there
/// says nothing of the kind.
#[cfg_attr(not(any(windows, test)), allow(dead_code))]
fn marked_read_only(to: &Path) -> bool {
    std::fs::metadata(to).is_ok_and(|m| m.is_file() && m.permissions().readonly())
}

/// `op` tried, then tried again after each of `waits` while it fails
/// with [`is_held`] and `what`, the file renamed over, is not
/// [`marked_read_only`]. Logs once, at the end, how long it waited when
/// it waited at all.
#[cfg_attr(not(any(windows, test)), allow(dead_code))]
pub(crate) fn retry_held(
    op: impl FnMut() -> io::Result<()>,
    waits: &[Duration],
    what: &Path,
) -> io::Result<()> {
    retry(op, waits, |e| is_held(e) && !marked_read_only(what), what)
}

/// `op` tried, then tried again after each of `waits` while it fails
/// with an error `again` admits; the last error when none is left.
#[cfg_attr(not(any(windows, test, feature = "testing")), allow(dead_code))]
pub(crate) fn retry(
    mut op: impl FnMut() -> io::Result<()>,
    waits: &[Duration],
    again: impl Fn(&io::Error) -> bool,
    what: &Path,
) -> io::Result<()> {
    let mut waited = Duration::ZERO;
    let mut last = None;
    let mut waits = waits.iter();
    let result = loop {
        match op() {
            Err(e) if again(&e) => match waits.next() {
                Some(&w) => {
                    std::thread::sleep(w);
                    waited += w;
                    last = Some(e);
                }
                None => break Err(e),
            },
            other => break other,
        }
    };
    if !waited.is_zero() {
        match &result {
            Ok(()) => log::info!(
                "{}: renamed after {} ms of refusals, the last: {}",
                what.display(),
                waited.as_millis(),
                last.map(|e| e.to_string()).unwrap_or_default()
            ),
            Err(e) => log::warn!(
                "{}: still refused after {} ms: {e}",
                what.display(),
                waited.as_millis()
            ),
        }
    }
    result
}

/// Wait until `file`'s contents (with `all`, its metadata too) are on
/// the disk, as `sync_all` or `sync_data` do, with the fullest flush
/// the volume has. A volume that refuses that flush as unsupported
/// ([`sync_is_unsupported`]) gets the plain one: on Apple's systems
/// std's flush is `F_FULLFSYNC`, which SMB shares refuse, and the
/// plain `fsync` is what they have. Elsewhere std's flush is already
/// the plain one, so a refusal there falls back to no flush at all.
/// Any other error, from either, is returned. `path` is the file's,
/// for the log.
pub fn sync_file(file: &std::fs::File, path: &Path, all: bool) -> io::Result<()> {
    let full = if all {
        file.sync_all()
    } else {
        file.sync_data()
    };
    sync_or_plain(full, path, || plain_sync(file))
}

/// What a full flush gave, with `plain` tried in its place when the
/// flush was refused as unsupported; the decision [`sync_file`] makes,
/// apart so a test can hand it any result. The first fallback in a
/// process is logged with `path`, so the volume can be found.
pub fn sync_or_plain(
    full: io::Result<()>,
    path: &Path,
    plain: impl FnOnce() -> io::Result<()>,
) -> io::Result<()> {
    match full {
        Err(e) if sync_is_unsupported(&e) => {
            static SAID: std::sync::Once = std::sync::Once::new();
            SAID.call_once(|| {
                log::debug!(
                    "{}: no full flush on this volume ({e}); a plain one instead",
                    path.display()
                )
            });
            plain()
        }
        other => other,
    }
}

/// The plain flush, for after the full one was refused. On Apple's
/// systems `fsync`, which on a volume that has no flush at all is
/// refused in turn and then skipped, as before; elsewhere std's flush
/// was already the plain one, and a volume that refused it has none.
pub fn plain_sync(file: &std::fs::File) -> io::Result<()> {
    #[cfg(target_vendor = "apple")]
    {
        use std::os::fd::AsRawFd;
        loop {
            // SAFETY: the descriptor is `file`'s, open for the call.
            if unsafe { libc::fsync(file.as_raw_fd()) } == 0 {
                return Ok(());
            }
            let e = io::Error::last_os_error();
            // Interrupted by a signal: tried again, as std's flush is.
            if e.kind() == io::ErrorKind::Interrupted {
                continue;
            }
            return if sync_is_unsupported(&e) {
                Ok(())
            } else {
                Err(e)
            };
        }
    }
    #[cfg(not(target_vendor = "apple"))]
    {
        let _ = file;
        Ok(())
    }
}

/// Whether a flush failed because the volume or the file cannot be
/// flushed that way, rather than because the data did not land:
/// `Unsupported`, or on unix `ENOTSUP`, `ENOTTY`, or `EINVAL`.
pub fn sync_is_unsupported(e: &io::Error) -> bool {
    let unsupported = e.kind() == io::ErrorKind::Unsupported;
    #[cfg(unix)]
    let unsupported = unsupported
        || matches!(
            e.raw_os_error(),
            Some(code) if code == libc::ENOTSUP || code == libc::ENOTTY || code == libc::EINVAL
        );
    unsupported
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A length no memory holds is an error; any other is so many zeros.
    #[test]
    fn a_buffer_is_so_many_zeros_or_an_error() {
        for len in [0, 1, 4097, 1 << 20] {
            assert_eq!(zeroed(len).unwrap(), vec![0; len]);
            let room = with_room(len).unwrap();
            assert!(room.is_empty() && room.capacity() >= len);
        }
        for len in [usize::MAX, usize::MAX / 2] {
            let none = Some(io::ErrorKind::OutOfMemory);
            assert_eq!(zeroed(len).err().map(|e| e.kind()), none);
            assert_eq!(with_room(len).err().map(|e| e.kind()), none);
        }
    }

    /// A full flush refused as unsupported is replaced by the plain
    /// one; a real error from the full flush, or from the plain one,
    /// fails.
    #[test]
    fn a_refused_full_flush_falls_back_and_a_real_error_fails() {
        let refused = || Err(io::Error::from(io::ErrorKind::Unsupported));
        let mut plain = 0;
        assert!(
            sync_or_plain(refused(), Path::new("x"), || {
                plain += 1;
                Ok(())
            })
            .is_ok()
        );
        assert_eq!(plain, 1);
        #[cfg(unix)]
        for code in [libc::ENOTSUP, libc::ENOTTY, libc::EINVAL] {
            let mut plain = 0;
            let full = Err(io::Error::from_raw_os_error(code));
            assert!(
                sync_or_plain(full, Path::new("x"), || {
                    plain += 1;
                    Ok(())
                })
                .is_ok(),
                "{code}"
            );
            assert_eq!(plain, 1, "{code}");
        }
        // A real error is the flush's, and the plain one is not tried.
        #[cfg(unix)]
        let real = [libc::EIO, libc::ENOSPC, libc::EDQUOT, libc::EROFS]
            .map(io::Error::from_raw_os_error)
            .into_iter()
            .chain([
                io::Error::other("lost"),
                io::Error::from(io::ErrorKind::PermissionDenied),
            ]);
        #[cfg(not(unix))]
        let real = [
            io::Error::other("lost"),
            io::Error::from(io::ErrorKind::PermissionDenied),
        ]
        .into_iter();
        for e in real {
            let what = e.to_string();
            let mut plain = 0;
            assert!(
                sync_or_plain(Err(e), Path::new("x"), || {
                    plain += 1;
                    Ok(())
                })
                .is_err(),
                "{what}"
            );
            assert_eq!(plain, 0, "{what}");
        }
        // A plain flush that fails fails.
        let r = sync_or_plain(refused(), Path::new("x"), || Err(io::Error::other("lost")));
        assert_eq!(r.unwrap_err().to_string(), "lost");
        // And one that worked is left alone.
        let mut plain = 0;
        assert!(
            sync_or_plain(Ok(()), Path::new("x"), || {
                plain += 1;
                Ok(())
            })
            .is_ok()
        );
        assert_eq!(plain, 0);
    }

    #[test]
    fn a_real_file_is_flushed() {
        let dir = std::env::temp_dir().join(format!("greycard-fs-sync-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("a");
        std::fs::write(&path, b"a").unwrap();
        let f = std::fs::OpenOptions::new().write(true).open(&path).unwrap();
        sync_file(&f, &path, true).unwrap();
        sync_file(&f, &path, false).unwrap();
        drop(f);
        crate::testing::remove_dir_retry(&dir);
    }

    fn held() -> io::Error {
        io::Error::from_raw_os_error(ERROR_SHARING_VIOLATION)
    }

    const QUICK: [Duration; 9] = [Duration::from_millis(1); 9];

    #[test]
    fn the_schedule_is_ten_tries_over_under_two_seconds() {
        assert_eq!(WAITS.len() + 1, 10);
        assert_eq!(WAITS.iter().sum::<Duration>(), Duration::from_millis(1800));
        assert!(WAITS.windows(2).all(|w| w[0] < w[1]));
    }

    #[test]
    fn a_hold_let_go_is_renamed() {
        let mut tries = 0;
        let r = retry_held(
            || {
                tries += 1;
                if tries <= 2 { Err(held()) } else { Ok(()) }
            },
            &QUICK,
            Path::new("x"),
        );
        assert!(r.is_ok());
        assert_eq!(tries, 3);
    }

    /// A file held open is asked after again before each try: written by
    /// its holder and then let go, it is not renamed over.
    #[test]
    fn a_file_written_while_it_was_held_is_not_renamed_over() {
        for written in [true, false] {
            let (mut asked, mut tries) = (0, 0);
            let renamed = while_still(
                || {
                    asked += 1;
                    !(written && asked == 3)
                },
                || {
                    tries += 1;
                    if tries <= 2 { Err(held()) } else { Ok(()) }
                },
                |op| retry_held(op, &QUICK, Path::new("x")),
            );
            assert_eq!(renamed.unwrap(), !written);
            assert_eq!((asked, tries), (3, if written { 2 } else { 3 }));
        }
    }

    #[test]
    fn a_hold_kept_gives_the_last_error_after_the_bound() {
        let mut tries = 0;
        let r = retry_held(
            || {
                tries += 1;
                Err(io::Error::from_raw_os_error(if tries == 10 {
                    ERROR_LOCK_VIOLATION
                } else {
                    ERROR_SHARING_VIOLATION
                }))
            },
            &QUICK,
            Path::new("x"),
        );
        assert_eq!(tries, 10);
        assert_eq!(r.unwrap_err().raw_os_error(), Some(ERROR_LOCK_VIOLATION));
    }

    #[test]
    fn another_error_is_not_tried_again() {
        let mut tries = 0;
        let r = retry_held(
            || {
                tries += 1;
                Err(io::Error::from(io::ErrorKind::NotFound))
            },
            &QUICK,
            Path::new("x"),
        );
        assert_eq!(tries, 1);
        assert_eq!(r.unwrap_err().kind(), io::ErrorKind::NotFound);
    }

    #[test]
    fn the_three_codes_are_held_and_no_other() {
        for code in [
            ERROR_ACCESS_DENIED,
            ERROR_SHARING_VIOLATION,
            ERROR_LOCK_VIOLATION,
        ] {
            assert!(is_held(&io::Error::from_raw_os_error(code)));
        }
        assert!(!is_held(&io::Error::from_raw_os_error(2)));
        assert!(!is_held(&io::Error::other("no code")));
    }

    /// A file the user marked read-only is no hold to wait out: on
    /// Windows the rename over it fails at once, and it stays.
    #[test]
    fn a_read_only_file_is_not_waited_for() {
        let dir = crate::testing::Scratch::new("fs-read-only");
        let (from, to) = (dir.join("new"), dir.join("old"));
        std::fs::write(&from, b"new").unwrap();
        std::fs::write(&to, b"old").unwrap();
        assert!(!marked_read_only(&to));
        assert!(!marked_read_only(&dir.join("none")));
        let writable = std::fs::metadata(&to).unwrap().permissions();
        let mut mark = writable.clone();
        mark.set_readonly(true);
        std::fs::set_permissions(&to, mark).unwrap();
        assert!(marked_read_only(&to));
        let mut tries = 0;
        let refused = retry_held(
            || {
                tries += 1;
                Err(io::Error::from_raw_os_error(ERROR_ACCESS_DENIED))
            },
            &QUICK,
            &to,
        );
        assert!(refused.is_err());
        assert_eq!(tries, 1);
        #[cfg(windows)]
        {
            let asked = std::time::Instant::now();
            assert!(rename_into_place(&from, &to).is_err());
            assert!(asked.elapsed() < Duration::from_millis(1000));
            assert_eq!(std::fs::read(&to).unwrap(), b"old");
        }
        std::fs::set_permissions(&to, writable).unwrap();
    }

    #[test]
    fn a_real_rename_replaces_the_file() {
        let dir = std::env::temp_dir().join(format!("greycard-fs-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (from, to) = (dir.join("new"), dir.join("old"));
        std::fs::write(&from, b"new").unwrap();
        std::fs::write(&to, b"old").unwrap();
        rename_into_place(&from, &to).unwrap();
        assert_eq!(std::fs::read(&to).unwrap(), b"new");
        assert!(!from.exists());
        crate::testing::remove_dir_retry(&dir);
    }

    /// Without the system's own call, a file goes to a free name by a
    /// hard link, and its old name is gone.
    #[cfg(not(windows))]
    #[test]
    fn a_link_moves_a_file_to_a_free_name() {
        let dir = crate::testing::Scratch::new("fs-link");
        let (from, to) = (dir.join("from"), dir.join("to"));
        std::fs::write(&from, b"moved").unwrap();
        assert_eq!(
            link_noreplace(&from, &to).unwrap(),
            "a hard link and an unlink"
        );
        assert_eq!(std::fs::read(&to).unwrap(), b"moved");
        assert!(!from.exists());
    }

    /// Nor does it replace: a name already taken is an error, and both
    /// files keep their own bytes.
    #[cfg(not(windows))]
    #[test]
    fn a_link_never_replaces_a_file() {
        let dir = crate::testing::Scratch::new("fs-link-taken");
        let (from, to) = (dir.join("from"), dir.join("to"));
        std::fs::write(&from, b"new").unwrap();
        std::fs::write(&to, b"old").unwrap();
        let e = link_noreplace(&from, &to).unwrap_err();
        assert_eq!(e.kind(), io::ErrorKind::AlreadyExists);
        assert_eq!(std::fs::read(&from).unwrap(), b"new");
        assert_eq!(std::fs::read(&to).unwrap(), b"old");
    }

    /// A refusal reads as a failed read does, for a window shows it, and
    /// is told from the system's own errors of its kind.
    #[test]
    fn a_refused_read_reads_as_a_failed_one() {
        let dir = crate::testing::Scratch::new("fs-refused");
        let path = dir.join("a");
        std::fs::write(&path, b"four").unwrap();
        assert_eq!(read_regular(&path, 4).unwrap(), b"four");
        let e = read_regular(&path, 3).unwrap_err();
        assert_eq!(e.kind(), io::ErrorKind::FileTooLarge);
        assert!(is_refused(&e));
        #[cfg(unix)]
        {
            let failed = io::Error::from_raw_os_error(libc::EIO).to_string();
            assert_eq!(e.to_string(), failed);
            let device = open_regular(Path::new("/dev/zero")).unwrap_err();
            assert_eq!(device.kind(), io::ErrorKind::InvalidInput);
            assert!(is_refused(&device));
            assert_eq!(device.to_string(), failed);
            let invalid = io::Error::from_raw_os_error(libc::EINVAL);
            assert_eq!(invalid.kind(), io::ErrorKind::InvalidInput);
            assert!(!is_refused(&invalid));
            let folder = read_regular(&dir.join("."), 3).unwrap_err();
            let system = std::fs::read(dir.join(".")).unwrap_err();
            assert_eq!(folder.to_string(), system.to_string());
        }
        let folder = read_regular(&dir.join("."), 3).unwrap_err();
        assert!(!is_refused(&folder));
        assert_ne!(folder.kind(), io::ErrorKind::InvalidData);
    }

    /// A file as long as it said is one read and the one that finds its
    /// end; one that shrank or grew since is read to where it ends now.
    #[test]
    fn a_file_is_read_in_one_go() {
        struct Counted<'a>(&'a [u8], usize);
        impl io::Read for &mut Counted<'_> {
            fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
                self.1 += 1;
                io::Read::read(&mut self.0, buf)
            }
        }
        let bytes = vec![7u8; 100_000];
        let read = |len, most| {
            let mut file = Counted(&bytes, 0);
            let read = read_to(&mut file, len, most).unwrap();
            (read, file.1)
        };
        assert_eq!(read(100_000, 100_000), (Some(bytes.clone()), 2));
        assert_eq!(read(100_001, 200_000).0, Some(bytes.clone()));
        assert_eq!(read(10, 100_000).0, Some(bytes.clone()));
        assert_eq!(read(10, 99_999).0, None);
        assert_eq!(read(100_000, 99_999), (None, 0));
    }

    #[cfg(unix)]
    #[test]
    fn two_files_are_compared_whole_at_no_cost_in_memory() {
        let dir = crate::testing::Scratch::new("fs-same");
        let (a, b) = (dir.join("a"), dir.join("b"));
        let mut bytes = vec![7u8; 200_000];
        std::fs::write(&a, &bytes).unwrap();
        std::fs::write(&b, &bytes).unwrap();
        assert!(same_bytes(&a, &b).unwrap());
        *bytes.last_mut().unwrap() = 8;
        std::fs::write(&b, &bytes).unwrap();
        assert!(!same_bytes(&a, &b).unwrap(), "the last byte is another");
        assert!(same_bytes(&a, &dir.join("none")).is_err());
        // Two of a terabyte, all hole, differing in their first bytes:
        // told apart with neither held.
        for (path, first) in [(&a, b"a"), (&b, b"b")] {
            std::fs::write(path, first).unwrap();
            let file = std::fs::File::options().write(true).open(path).unwrap();
            file.set_len(1 << 40).unwrap();
        }
        assert!(!same_bytes(&a, &b).unwrap());
    }
}
