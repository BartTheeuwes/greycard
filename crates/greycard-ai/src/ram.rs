//! The machine's memory, for what a model or the editor's worker may
//! keep in it: what it has ([`physical`]) and what it could still give
//! ([`available`]).
//!
//! Asked of the system once per call: `sysconf` on Linux, the Mac, and
//! the other Unixes, `GlobalMemoryStatusEx` on Windows. `None` where
//! the answer is not to be had, and the caller keeps to its smallest
//! use.

/// The bytes of physical memory the machine has, or `None` when the
/// system will not say.
pub fn physical() -> Option<u64> {
    let bytes = query()?;
    (bytes > 0).then_some(bytes)
}

/// The bytes the system could give a process now without swapping:
/// `MemAvailable` on Linux, the share of physical memory
/// `kern.memorystatus_level` says is free on the Mac, `ullAvailPhys`
/// on Windows. [`physical`] where the system has no such reader or it
/// fails.
pub fn available() -> Option<u64> {
    measured_available().or_else(physical)
}

/// [`available`] as the system read it, with no stand-in: `None` where
/// it has no reader or the read failed, for a caller that must not take
/// the whole of the memory for what is free. A zero reading stays
/// `Some(0)` so [`available`] does not mistake memory exhaustion for a
/// failed read.
pub fn measured_available() -> Option<u64> {
    read_available()
}

/// The bytes the system counts against this process now: the resident
/// set on Linux, the footprint on the Mac, which is what Activity
/// Monitor shows and holds what the allocator keeps of memory given
/// back to it. `None` where there is no reader or the read failed.
pub fn held() -> Option<u64> {
    query_held()
}

/// The bytes of the block [`freed_memory`] tries: large enough to stand
/// over what else the process takes and frees meanwhile, and past what
/// glibc keeps on its heap.
pub const PROBE: usize = 256 << 20;

/// Where a large block goes once it is freed ([`freed_memory`]), the
/// least to ask for first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Freed {
    /// Back to the system at once.
    GivenBack,
    /// Kept by the allocator until it is told to give back what it has
    /// free ([`crate::runtime::trim_heap`]).
    WhenTold,
    /// Kept, told or not.
    Kept,
}

/// What this process's allocator does with a large block, tried on one
/// of [`PROBE`], written to and freed. A caller that reckons what it
/// will hold has its freed buffers to count as well where they are kept.
/// [`Freed::GivenBack`] where [`held`] has no reader; [`Freed::Kept`],
/// which asks for the most, where it has one and the reading failed.
///
/// Another thread that takes memory during a try hides what went, so a
/// block not seen to go at once is tried again, and the best answer
/// stands: the process's figure does not fall by a block that was kept.
pub fn freed_memory() -> Freed {
    if !cfg!(any(target_os = "linux", target_os = "macos")) {
        return Freed::GivenBack;
    }
    let mut seen = Freed::Kept;
    for _ in 0..3 {
        seen = seen.min(try_freed());
        if seen == Freed::GivenBack {
            break;
        }
    }
    seen
}

/// One try of [`freed_memory`].
fn try_freed() -> Freed {
    let block = std::hint::black_box(vec![1u8; PROBE]);
    let with = held();
    drop(block);
    let freed = held();
    crate::runtime::trim_heap();
    freed_of(with, freed, held(), PROBE as u64)
}

/// [`try_freed`] from what was held with a `block`, once it was freed,
/// and once the allocator was told: it has gone when more than half of
/// it is seen to have. A reading that failed shows nothing gone.
fn freed_of(with: Option<u64>, freed: Option<u64>, told: Option<u64>, block: u64) -> Freed {
    let gone = |after: Option<u64>| {
        with.zip(after)
            .is_some_and(|(with, after)| after.saturating_add(block / 2) <= with)
    };
    if gone(freed) {
        Freed::GivenBack
    } else if gone(told) {
        Freed::WhenTold
    } else {
        Freed::Kept
    }
}

/// The share of the machine's memory the models may count as the GPU's
/// on unified memory off Apple's hardware (an integrated GPU on Linux
/// or Windows): half. Both systems hold such a GPU to about that much
/// themselves (Windows' shared GPU memory is half the system's; Linux's
/// TTM, which amdgpu's system memory goes through, limits what it pins
/// to half by default), so a model sized past it is one the driver
/// would refuse or the system would swap for. The other half is the system's, the
/// desktop's, and the editor's own develop and shelf of frames, which
/// size themselves from the whole machine (`greycard-engine`'s
/// `memory::Machine`). Measured against issue 450: on a 30 GiB machine
/// with a Radeon 780M the remove, sized from the whole machine, kept
/// the UNet open with the decoder whole (a 9.5 GiB peak) beside a shelf
/// allowed 17.7 GiB, and the system killed the editor with 10.3 GB on
/// the GPU. A Mac is not capped here: its remove's way is fitted at
/// each fill to the room the editor's account leaves (§826), as Metal's
/// own working-set limit, about two thirds to three quarters of the
/// machine, is far over what any of the remove's ways peaks at.
pub const UNIFIED_SHARE: (u64, u64) = (1, 2);

/// What is kept out of what the system could give at a fill when the
/// room for the remove is read ([`unified_room`]): the making of a 45 MP
/// base beside the open frame, 45 bytes a pixel on unified memory,
/// about 2 GB, so a removal sized under pressure leaves the develop
/// after it its room.
pub const UNIFIED_KEEP: u64 = 2 << 30;

/// What the models may count as the GPU's memory on unified memory off
/// Apple's hardware: [`UNIFIED_SHARE`] of the machine's `physical`
/// bytes. Read from the machine alone, so a moment of pressure when a
/// model loads does not hold it small for the session; the pressure is
/// read at each fill ([`unified_room`]).
pub fn unified_share(physical: u64) -> u64 {
    physical / UNIFIED_SHARE.1 * UNIFIED_SHARE.0
}

/// The room for a removal about to run on unified memory: the models'
/// `share`, and no more than the system could give now (`available`,
/// as [`measured_available`] reads it) and what the remove holds already
/// (`own`, which it gives back for its own use) less [`UNIFIED_KEEP`].
/// Where the system will not say what it could give, the share.
pub fn unified_room(share: u64, available: Option<u64>, own: u64) -> u64 {
    match available {
        Some(a) => share.min(a.saturating_add(own).saturating_sub(UNIFIED_KEEP)),
        None => share,
    }
}

#[cfg(test)]
thread_local! {
    static TEST_AVAILABLE: std::cell::Cell<Option<Option<u64>>> =
        const { std::cell::Cell::new(None) };
}

fn read_available() -> Option<u64> {
    #[cfg(test)]
    if let Some(answer) = TEST_AVAILABLE.with(std::cell::Cell::get) {
        return answer;
    }
    query_available()
}

#[cfg(unix)]
fn query() -> Option<u64> {
    // SAFETY: `sysconf` reads a system constant and has no
    // preconditions; a name it does not know answers -1.
    let (pages, size) = unsafe {
        (
            libc::sysconf(libc::_SC_PHYS_PAGES),
            libc::sysconf(libc::_SC_PAGESIZE),
        )
    };
    let pages = u64::try_from(pages).ok()?;
    let size = u64::try_from(size).ok()?;
    pages.checked_mul(size)
}

#[cfg(windows)]
fn memory_status() -> Option<windows_sys::Win32::System::SystemInformation::MEMORYSTATUSEX> {
    use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
    // SAFETY: the struct is plain data, zero is a valid value for each
    // field, and its length is set as the call requires before it.
    let mut status: MEMORYSTATUSEX = unsafe { std::mem::zeroed() };
    status.dwLength = std::mem::size_of::<MEMORYSTATUSEX>() as u32;
    // SAFETY: `status` is a live, writable MEMORYSTATUSEX with its
    // length set.
    let ok = unsafe { GlobalMemoryStatusEx(&mut status) };
    (ok != 0).then_some(status)
}

#[cfg(windows)]
fn query() -> Option<u64> {
    memory_status().map(|s| s.ullTotalPhys)
}

#[cfg(not(any(unix, windows)))]
fn query() -> Option<u64> {
    None
}

#[cfg(target_os = "linux")]
fn query_available() -> Option<u64> {
    mem_available(&std::fs::read_to_string("/proc/meminfo").ok()?)
}

/// The Mac's memory pressure as the share of physical memory free, in
/// percent, read by `sysctlbyname`; the kernel keeps it for its own
/// pressure notifications.
#[cfg(target_os = "macos")]
fn query_available() -> Option<u64> {
    let mut level: libc::c_int = 0;
    let mut size = std::mem::size_of::<libc::c_int>();
    // SAFETY: the name is a NUL-terminated string, `level` is a live
    // int and `size` its length, and nothing is written to the system.
    let failed = unsafe {
        libc::sysctlbyname(
            c"kern.memorystatus_level".as_ptr(),
            (&raw mut level).cast(),
            &mut size,
            std::ptr::null_mut(),
            0,
        )
    };
    if failed != 0 || size != std::mem::size_of::<libc::c_int>() {
        return None;
    }
    let level = u64::try_from(level).ok().filter(|&l| l <= 100)?;
    Some(physical()? / 100 * level)
}

#[cfg(windows)]
fn query_available() -> Option<u64> {
    memory_status().map(|s| s.ullAvailPhys)
}

#[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
fn query_available() -> Option<u64> {
    None
}

#[cfg(target_os = "linux")]
fn query_held() -> Option<u64> {
    amount_of(
        "VmRSS:",
        &std::fs::read_to_string("/proc/self/status").ok()?,
    )
}

/// The process's physical footprint, as `proc_pid_rusage` has it.
#[cfg(target_os = "macos")]
fn query_held() -> Option<u64> {
    // SAFETY: the struct is plain data and zero is a valid value for
    // each field.
    let mut usage: libc::rusage_info_v0 = unsafe { std::mem::zeroed() };
    // SAFETY: the call writes a `rusage_info_v0`, the flavor asked, to
    // the live one its last argument points at.
    let failed = unsafe {
        libc::proc_pid_rusage(
            libc::getpid(),
            libc::RUSAGE_INFO_V0,
            (&raw mut usage).cast(),
        )
    };
    (failed == 0 && usage.ri_phys_footprint > 0).then_some(usage.ri_phys_footprint)
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
fn query_held() -> Option<u64> {
    None
}

/// `MemAvailable` out of the text of `/proc/meminfo`, in bytes: the
/// kernel's estimate of what could be given without swapping, the
/// reclaimable caches counted in.
#[cfg(any(target_os = "linux", test))]
fn mem_available(meminfo: &str) -> Option<u64> {
    amount_of("MemAvailable:", meminfo)
}

/// The bytes on the line that starts with `name` in one of `/proc`'s
/// lists of amounts.
#[cfg(any(target_os = "linux", test))]
fn amount_of(name: &str, list: &str) -> Option<u64> {
    list.lines().find_map(|line| {
        let mut words = line.strip_prefix(name)?.split_whitespace();
        let amount: u64 = words.next()?.parse().ok()?;
        match words.next() {
            Some("kB") => amount.checked_mul(1024),
            None => Some(amount),
            Some(_) => None,
        }
    })
}

#[cfg(test)]
mod tests {
    /// This machine says how much memory it has, and it is more than
    /// a gigabyte and less than a petabyte: a number read in the
    /// right unit.
    #[test]
    fn the_machine_says_how_much_memory_it_has() {
        let bytes = super::physical().expect("the system says");
        assert!(bytes > 1 << 30, "{bytes}");
        assert!(bytes < 1 << 50, "{bytes}");
    }

    /// What it could give is something, and no more than it has.
    #[test]
    fn the_machine_says_what_it_could_give() {
        let available = super::available().expect("the system says");
        let physical = super::physical().expect("the system says");
        assert!(
            available > 0 && available <= physical,
            "{available} of {physical}"
        );
    }

    /// A block has gone where what the process holds falls by it, at
    /// once or when told, and is kept where it does not; a reading that
    /// failed is taken for a block kept. The try itself is in
    /// `tests/ram_held.rs`.
    #[test]
    fn a_freed_block_has_gone_or_is_kept() {
        use super::{Freed, freed_of};
        const G: u64 = 1 << 30;
        let of = |freed, told| freed_of(Some(5 * G), Some(freed), Some(told), G);
        assert_eq!(of(4 * G, 4 * G), Freed::GivenBack);
        assert_eq!(of(5 * G, 4 * G), Freed::WhenTold);
        assert_eq!(of(5 * G, 5 * G), Freed::Kept);
        assert_eq!(of(6 * G, 6 * G), Freed::Kept);
        let (held, gone) = (Some(5 * G), Some(4 * G));
        assert_eq!(freed_of(None, None, None, G), Freed::Kept);
        assert_eq!(freed_of(None, gone, gone, G), Freed::Kept);
        assert_eq!(freed_of(held, None, None, G), Freed::Kept);
        assert_eq!(freed_of(held, None, gone, G), Freed::WhenTold);
        assert!(Freed::GivenBack < Freed::WhenTold && Freed::WhenTold < Freed::Kept);
    }

    /// Where the system has a reader (Linux, the Mac, Windows) what it
    /// read is what `available` says; elsewhere nothing is read and
    /// `available` stands the whole memory in for it.
    #[test]
    fn what_is_free_is_measured_or_none() {
        let measured = super::measured_available();
        if cfg!(any(target_os = "linux", target_os = "macos", windows)) {
            let read = measured.expect("the system says");
            assert!(read <= super::physical().unwrap());
        } else {
            assert_eq!(measured, None);
            assert_eq!(super::available(), super::physical());
        }
    }

    /// `MemAvailable` read in kilobytes, wherever it sits in the file,
    /// and nothing made of a file without it or a line gone wrong.
    #[test]
    fn mem_available_is_read_from_meminfo() {
        let meminfo = "MemTotal:       65536000 kB\n\
                       MemFree:         7340032 kB\n\
                       MemAvailable:   33554432 kB\n\
                       Buffers:          123456 kB\n";
        assert_eq!(super::mem_available(meminfo), Some(33_554_432 * 1024));
        assert_eq!(
            super::mem_available("MemTotal: 1 kB\nMemFree: 1 kB\n"),
            None
        );
        assert_eq!(super::mem_available("MemAvailable: lots kB\n"), None);
        assert_eq!(super::mem_available("MemAvailable: 12 MB\n"), None);
        assert_eq!(super::mem_available("MemAvailable: 4096\n"), Some(4096));
        assert_eq!(super::mem_available("MemAvailable: 0 kB\n"), Some(0));
        assert_eq!(super::mem_available("MemAvailable: 0\n"), Some(0));
        assert_eq!(super::mem_available("MemAvailableX: 1 kB\n"), None);
    }

    /// The models' share of a unified machine is half of it, whatever
    /// the system could give; a fill's room is that share, less where
    /// the system could give less now (what the remove holds counted as
    /// its own to give, the keep left out), and the share alone where
    /// the system will not say.
    #[test]
    fn the_models_share_of_unified_memory() {
        const G: u64 = 1 << 30;
        assert_eq!(super::UNIFIED_SHARE, (1, 2));
        for gib in [8, 16, 32, 64] {
            let share = super::unified_share(gib * G);
            assert_eq!(share, gib * G / 2);
            assert_eq!(super::unified_room(share, None, 0), share);
            assert_eq!(super::unified_room(share, Some(gib * G - G), 0), share);
        }
        let share = super::unified_share(32 * G);
        assert_eq!(super::unified_room(share, Some(9 * G), 0), 7 * G);
        assert_eq!(super::unified_room(share, Some(9 * G), 5 * G), 12 * G);
        assert_eq!(super::unified_room(share, Some(G), 0), 0);
        assert_eq!(super::unified_room(share, Some(0), 0), 0);
    }

    struct RestoreAvailable(Option<Option<u64>>);

    impl Drop for RestoreAvailable {
        fn drop(&mut self) {
            super::TEST_AVAILABLE.with(|cell| cell.set(self.0));
        }
    }

    fn with_query_available<R>(reading: Option<u64>, f: impl FnOnce() -> R) -> R {
        let prev = super::TEST_AVAILABLE.with(|cell| cell.replace(Some(reading)));
        let _restore = RestoreAvailable(prev);
        f()
    }

    /// Zero bytes free is a real reading under memory pressure, not a
    /// failed read: `measured_available` keeps `Some(0)` and `available`
    /// does not stand physical memory in for it. Only a failed read
    /// (`None`) falls back to `physical`.
    #[test]
    fn zero_available_is_preserved_and_does_not_fall_back_to_physical() {
        let physical = super::physical().expect("the system says");
        with_query_available(Some(0), || {
            assert_eq!(super::measured_available(), Some(0));
            assert_eq!(super::available(), Some(0));
        });
        with_query_available(Some(4096), || {
            assert_eq!(super::measured_available(), Some(4096));
            assert_eq!(super::available(), Some(4096));
        });
        with_query_available(None, || {
            assert_eq!(super::measured_available(), None);
            assert_eq!(super::available(), Some(physical));
        });
    }
}
