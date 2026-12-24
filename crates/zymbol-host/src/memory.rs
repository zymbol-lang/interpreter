//! What the system can still give a program, read live (D-35,
//! `zymbol-design/MEMORY_LIMITS.md` M-1).
//!
//! [`read`] is the [`zymbol_common::memory::Reader`] the CLI installs. It runs
//! inside the allocator, so it must not allocate: it reads into buffers on
//! the stack, through the operating system directly. What can be prepared —
//! the paths of the cgroups above the process — is prepared once, by
//! [`prepare`], before the guard is armed.
//!
//! * Linux: `MemAvailable` from `/proc/meminfo`, plus — when the swap counts —
//!   the free swap on disk from `/proc/swaps`. A `/dev/zram*` device is not
//!   counted: it is compressed RAM, and what it holds is taken from the same
//!   `MemAvailable` already counted (on a Raspberry Pi, counting it left the
//!   system with 31 MiB). When the swap does not count, what the system is
//!   paying with it is taken out instead (`spell::paid_with_swap`): under
//!   pressure the kernel keeps `MemAvailable` up by writing pages out to disk,
//!   so it stops falling, and a reserve under where it stops was never reached.
//!   The process's own wall is the tightest of every cgroup v2 limit between
//!   its group and the root —
//!   `memory.max − (memory.current − inactive_file)`, since the kernel reclaims
//!   inactive page cache before it kills anything — the clean part of it only
//!   (less `file_dirty` and `file_writeback`), and no more than
//!   `memory.current` holds besides the program's own resident memory
//!   (GLB-159) — and of `ulimit -v` and
//!   `ulimit -d` (`RLIMIT_AS` against `VmSize`, `RLIMIT_DATA` against
//!   `VmData`). A cgroup is the program's box, not the host: the kernel kills
//!   inside it, never outside, so the host's reserve is not taken out of it.
//! * Windows: `GlobalMemoryStatusEx` — the available physical memory, never
//!   more than the commit still available; with the swap, the commit alone —
//!   and, as the process's own wall, a Job Object's per-process limit.
//! * macOS: `kern.memorystatus_level` × `hw.memsize` (+ `vm.swapusage`),
//!   the kernel's pressure level, and the room left in the memory compressor.
//! * Anything else: `None`, and nothing is watched.

use zymbol_common::memory::Reading;

/// The allocator a program runs under: `A`, asked through the memory guard
/// (D-35) and counted for `zymbol run --count`. The CLI and every executable
/// `zymbol build` writes install it, over the system's allocator or mimalloc:
///
/// ```ignore
/// #[global_allocator]
/// static ALLOCATOR: zymbol_host::memory::Guarded<std::alloc::System> =
///     zymbol_host::memory::Guarded(std::alloc::System);
/// ```
///
/// One block of thread-local cells per request (`count::alloc`) and, every
/// 16 MiB, a reading of the system: the counters have constant initializers
/// and no destructors, and the guard reads into buffers on the stack, so
/// nothing here can allocate or recurse. A request the guard refuses ends the
/// process with Zymbol's words (`zymbol_common::memory::refuse`) instead of
/// Rust's abort.
pub struct Guarded<A>(pub A);

#[inline(always)]
fn guard(bytes: usize) {
    if zymbol_common::count::alloc(bytes) {
        reading_due(bytes);
    }
}

/// Out of line and cold: inlined, the guard's slow path made every request pay
/// for the registers it might need (2 % of the tree-walker's instructions,
/// callgrind, 2026-12-15). Once every 16 MiB, it may.
#[cold]
#[inline(never)]
fn reading_due(bytes: usize) {
    if !zymbol_common::memory::on_request(bytes) {
        zymbol_common::memory::refuse(bytes);
    }
}

// SAFETY: every call is passed to `A` unchanged; the guard before it neither
// allocates nor touches the memory.
unsafe impl<A: std::alloc::GlobalAlloc> std::alloc::GlobalAlloc for Guarded<A> {
    unsafe fn alloc(&self, layout: std::alloc::Layout) -> *mut u8 {
        guard(layout.size());
        unsafe { self.0.alloc(layout) }
    }
    unsafe fn alloc_zeroed(&self, layout: std::alloc::Layout) -> *mut u8 {
        guard(layout.size());
        unsafe { self.0.alloc_zeroed(layout) }
    }
    unsafe fn realloc(&self, ptr: *mut u8, layout: std::alloc::Layout, new_size: usize) -> *mut u8 {
        // A growth is a request for the new size: that is what a `Vec` that
        // doubles costs, whether or not the block could be extended in place —
        // and moving it needs the old block and the new one at once.
        guard(new_size);
        unsafe { self.0.realloc(ptr, layout, new_size) }
    }
    unsafe fn dealloc(&self, ptr: *mut u8, layout: std::alloc::Layout) {
        unsafe { self.0.dealloc(ptr, layout) }
    }
}

/// Start watching: install the reader, resolve the policy from the
/// administrator's file, the user's file, `ZYMBOL_MEMORY_*` and `cli_max`
/// (`--max-memory`), and arm the guard. `Err` is a configuration nobody can
/// read, which must stop the program before it runs (exit status 2).
pub fn arm(cli_max: Option<String>) -> Result<(), String> {
    use crate::memory_config as config;
    prepare();
    zymbol_common::memory::install(read);
    let ram = read(false).map_or(0, |r| r.total);
    let admin = config::read_file(&config::system_file())?;
    let user = match config::user_file() {
        Some(p) => config::read_file(&p)?,
        None => None,
    };
    let env = config::env_layer(|k| std::env::var(k).ok())?;
    zymbol_common::memory::arm(config::resolve(ram, admin, user, env, cli_max)?);
    Ok(())
}

/// Prepare what [`read`] needs and must not allocate while reading. Call once,
/// at start.
pub fn prepare() {
    #[cfg(target_os = "linux")]
    linux::prepare();
}

/// Read the system now. `swap`: whether free swap counts as available.
pub fn read(swap: bool) -> Option<Reading> {
    #[cfg(target_os = "linux")]
    {
        linux::read(swap)
    }
    #[cfg(windows)]
    {
        windows::read(swap)
    }
    #[cfg(target_os = "macos")]
    {
        macos::read(swap)
    }
    #[cfg(not(any(target_os = "linux", windows, target_os = "macos")))]
    {
        let _ = swap;
        None
    }
}

/// The swap the system pays in the current spell of growth (M-1), shared by
/// the Linux and macOS readers: both systems keep their measure of what is
/// available up by writing pages out, and macOS lets its swap grow without a
/// cap (GLB-160).
#[cfg(any(target_os = "linux", target_os = "macos"))]
mod spell {
    use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

    /// The swap on disk in use when the system was last read, plus one: 0 is
    /// "not read yet".
    static SWAP_USED: AtomicU64 = AtomicU64::new(0);
    /// How much it has grown in the current spell of growth.
    static SWAP_RUN: AtomicU64 = AtomicU64::new(0);
    /// When it last grew, in nanoseconds of the monotonic clock.
    static SWAP_GREW: AtomicU64 = AtomicU64::new(0);
    /// How long the swap must stop growing for a spell of growth to be over.
    ///
    /// The kernel writes it out in batches — about 100 MiB at a time on a
    /// 15 GiB machine, 2 to 2.5 s apart while a program grew 50 MiB a second
    /// (2026-12-16) — so the quiet between two batches is as long as the
    /// growth is slow. Two seconds were reset by those quiets, and the
    /// tree-walker grew 2.9 GiB into the swap unstopped. A minute catches a
    /// program that pushes 100 MiB a minute into it; one slower takes hours
    /// to fill a swap, and is left to the kernel.
    const QUIET_NS: u64 = 60_000_000_000;

    pub(super) fn monotonic_ns() -> u64 {
        // SAFETY: a plain struct the call fills.
        let mut ts: libc::timespec = unsafe { std::mem::zeroed() };
        unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC, &mut ts) };
        (ts.tv_sec as u64).saturating_mul(1_000_000_000).saturating_add(ts.tv_nsec as u64)
    }

    /// What the system has paid with its swap on disk in the current spell of
    /// growth, given what is in use now: to be taken out of `MemAvailable`
    /// when the swap does not count.
    ///
    /// The kernel answers pressure by writing the coldest pages of the whole
    /// system to swap — this program's or anybody else's — and `MemAvailable`
    /// stops falling well above zero — 500 MiB to 1.4 GiB on one 15 GiB
    /// machine, from one hour to the next (2026-12-16). A program with a
    /// reserve under that line grew into the swap without the guard ever
    /// seeing it: with the reserve at 0 it took 6 GiB of it, and would have
    /// taken all. Its own swapped pages (`VmSwap`) would not do: beside an
    /// idle program holding 6 GiB, the kernel wrote out 4.8 GiB of the idle
    /// one's; in another run, neither's, only the desktop's.
    ///
    /// Every program reads the same counter, so two of them growing at once
    /// both see what they cost together; nothing is shared but the kernel.
    /// A spell ends when the swap has not grown for [`QUIET_NS`]: it is written
    /// out in batches, so a quiet reading proves nothing, and swap still held
    /// from pressure long past is not this program's growth.
    pub(super) fn paid_with_swap(used: u64, now: u64) -> u64 {
        let last = SWAP_USED.swap(used.saturating_add(1), Relaxed);
        let spell = Spell { last, run: SWAP_RUN.load(Relaxed), grew: SWAP_GREW.load(Relaxed) }.next(used, now);
        SWAP_RUN.store(spell.run, Relaxed);
        SWAP_GREW.store(spell.grew, Relaxed);
        spell.run
    }

    /// One spell of swap growth: what was in use at the last reading plus one
    /// (0: none yet), how much it has grown, and when it last grew.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub(super) struct Spell {
        last: u64,
        run: u64,
        grew: u64,
    }

    impl Spell {
        pub(super) fn next(self, used: u64, now: u64) -> Spell {
            let Spell { last, mut run, mut grew } = self;
            if last != 0 {
                let last = last - 1;
                if used > last {
                    run = run.saturating_add(used - last);
                    grew = now;
                } else {
                    run = run.saturating_sub(last - used);
                }
            }
            if now.saturating_sub(grew) > QUIET_NS {
                run = 0;
            }
            Spell { last: used.saturating_add(1), run, grew }
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn a_spell_of_swap_growth_is_paid_until_it_goes_quiet() {
            const M: u64 = 1 << 20;
            const S: u64 = 1_000_000_000;
            let first = Spell { last: 0, run: 0, grew: 0 }.next(4096 * M, 100 * S);
            assert_eq!(first.run, 0, "the first reading has nothing to compare with");
            // Pressure: the swap grows between readings, in bursts.
            let a = first.next(4096 * M + 300 * M, 100 * S + S / 2);
            assert_eq!(a.run, 300 * M);
            // The quiet between two batches of a slow growth: 30 s without a byte.
            let b = a.next(4096 * M + 300 * M, 130 * S);
            assert_eq!(b.run, 300 * M, "a quiet between batches does not end a spell");
            let c = b.next(4096 * M + 700 * M, 131 * S);
            assert_eq!(c.run, 700 * M);
            // Pages read back in give back what they cost.
            let d = c.next(4096 * M + 600 * M, 132 * S);
            assert_eq!(d.run, 600 * M);
            // A minute without growth: the spell is over, the swap still held is not counted.
            let e = d.next(4096 * M + 600 * M, 192 * S);
            assert_eq!(e.run, 0);
            let f = e.next(4096 * M + 616 * M, 193 * S);
            assert_eq!(f.run, 16 * M, "a new spell starts from zero");
        }
    }
}

#[cfg(target_os = "linux")]
mod linux {
    use std::ffi::{CStr, CString};
    use std::sync::OnceLock;

    use zymbol_common::memory::{self, Reading};

    use super::spell::{monotonic_ns, paid_with_swap};

    /// One cgroup with a memory limit: its three files.
    struct Group {
        max: CString,
        current: CString,
        stat: CString,
    }

    static GROUPS: OnceLock<Vec<Group>> = OnceLock::new();
    static PAGE: OnceLock<u64> = OnceLock::new();

    pub(super) fn prepare() {
        let _ = PAGE.set({
            // SAFETY: sysconf has no preconditions.
            let p = unsafe { libc::sysconf(libc::_SC_PAGESIZE) };
            if p > 0 { p as u64 } else { 4096 }
        });
        let _ = GROUPS.set(groups());
    }

    /// The cgroup v2 directories from the process's own up to the mount root,
    /// keeping those that have a `memory.max` (the host's root has none; a
    /// container's root, seen from inside, does).
    fn groups() -> Vec<Group> {
        let mut out = Vec::new();
        let Ok(text) = std::fs::read_to_string("/proc/self/cgroup") else { return out };
        let Some(path) = text.lines().find_map(|l| l.strip_prefix("0::")) else { return out };
        let mut dir = format!("/sys/fs/cgroup{}", path.trim_end_matches('/'));
        loop {
            let max = format!("{}/memory.max", dir);
            if !std::path::Path::new(&max).exists() {
                // no limit can be set here: the host's root
            } else if let (Ok(max), Ok(current), Ok(stat)) = (
                CString::new(max),
                CString::new(format!("{}/memory.current", dir)),
                CString::new(format!("{}/memory.stat", dir)),
            ) {
                out.push(Group { max, current, stat });
            }
            if dir == "/sys/fs/cgroup" {
                break;
            }
            match dir.rfind('/') {
                Some(i) if i >= "/sys/fs/cgroup".len() => dir.truncate(i),
                _ => break,
            }
        }
        out
    }

    /// Read a whole small file into `buf`; the length read.
    fn slurp(path: &CStr, buf: &mut [u8]) -> Option<usize> {
        // SAFETY: a NUL-terminated path; the descriptor is closed on every path.
        unsafe {
            let fd = libc::open(path.as_ptr(), libc::O_RDONLY | libc::O_CLOEXEC);
            if fd < 0 {
                return None;
            }
            let mut len = 0usize;
            while len < buf.len() {
                let n = libc::read(fd, buf[len..].as_mut_ptr().cast(), buf.len() - len);
                if n < 0 {
                    if std::io::Error::last_os_error().raw_os_error() == Some(libc::EINTR) {
                        continue;
                    }
                    libc::close(fd);
                    return None;
                }
                if n == 0 {
                    break;
                }
                len += n as usize;
            }
            libc::close(fd);
            Some(len)
        }
    }

    /// The first unsigned number in `bytes`.
    fn number(bytes: &[u8]) -> Option<u64> {
        let start = bytes.iter().position(u8::is_ascii_digit)?;
        let mut n: u64 = 0;
        for &b in &bytes[start..] {
            if !b.is_ascii_digit() {
                break;
            }
            n = n.checked_mul(10)?.checked_add((b - b'0') as u64)?;
        }
        Some(n)
    }

    /// The number after `key` at the start of a line.
    fn field(text: &[u8], key: &[u8]) -> Option<u64> {
        let mut i = 0;
        while i < text.len() {
            let end = text[i..].iter().position(|&b| b == b'\n').map_or(text.len(), |p| i + p);
            let line = &text[i..end];
            if line.starts_with(key) {
                return number(&line[key.len()..]);
            }
            i = end + 1;
        }
        None
    }

    /// The swap on disk in a `/proc/swaps` text, as `(total, free)` in bytes:
    /// every device but `/dev/zram*`, which is RAM.
    fn disk_swap(text: &[u8]) -> (u64, u64) {
        let (mut total, mut free) = (0u64, 0u64);
        // Filename  Type  Size  Used  Priority — sizes in KiB; the first line is the header.
        for line in text.split(|&b| b == b'\n').skip(1) {
            let mut cols = line.split(|&b| b == b' ' || b == b'\t').filter(|c| !c.is_empty());
            let (Some(name), Some(_kind), Some(size), Some(used)) = (cols.next(), cols.next(), cols.next(), cols.next())
            else {
                continue;
            };
            if name.starts_with(b"/dev/zram") {
                continue;
            }
            let (Some(size), Some(used)) = (number(size), number(used)) else { continue };
            total = total.saturating_add(size.saturating_mul(1024));
            free = free.saturating_add(size.saturating_sub(used).saturating_mul(1024));
        }
        (total, free)
    }


    /// A cgroup's room for this program: its limit, less what it holds that the
    /// kernel cannot reclaim. Clean inactive page cache is reclaimable at once;
    /// a page written and not yet written out (`file_dirty`, `file_writeback`)
    /// is not, until the disk has it. A file of 256 MiB written and read back
    /// at once was all dirty: the guard counted it as room, the program grew
    /// into it, and the kernel, unable to reclaim it in time, killed the
    /// program (GLB-159). `clean` is `inactive_file − file_dirty −
    /// file_writeback`, and the credit is never more than what
    /// `memory.current` holds besides the program's own resident memory.
    pub(super) fn cgroup_room(max: u64, current: u64, clean: u64, resident: u64) -> u64 {
        let reclaimable = clean.min(current.saturating_sub(resident));
        max.saturating_sub(current.saturating_sub(reclaimable))
    }

    pub(super) fn read(swap: bool) -> Option<Reading> {
        let mut buf = [0u8; 8192];
        let n = slurp(c"/proc/meminfo", &mut buf)?;
        let info = &buf[..n];
        let kib = |key: &[u8]| field(info, key).map(|v| v.saturating_mul(1024));
        let mut total = kib(b"MemTotal:")?;
        let mut available = kib(b"MemAvailable:")?;
        let mem_available = available;
        // Unreadable, no swap is counted, nor any growth of it.
        let (t, f) = slurp(c"/proc/swaps", &mut buf).map_or((0, 0), |n| disk_swap(&buf[..n]));
        if swap {
            total = total.saturating_add(t);
            available = available.saturating_add(f);
        } else {
            available = available.saturating_sub(paid_with_swap(t - f, monotonic_ns()));
        }

        let page = PAGE.get().copied().unwrap_or(4096);
        let resident = slurp(c"/proc/self/statm", &mut buf)
            .and_then(|n| {
                let s = &buf[..n];
                let sp = s.iter().position(|&b| b == b' ')?;
                number(&s[sp..])
            })
            .map_or(0, |pages| pages.saturating_mul(page));

        // The process's own wall: the tightest cgroup, then the rlimits.
        let (mut own_limit, mut own_room) = (0u64, u64::MAX);
        for g in GROUPS.get().map(Vec::as_slice).unwrap_or(&[]) {
            let Some(n) = slurp(&g.max, &mut buf) else { continue };
            if buf[..n].starts_with(b"max") {
                continue;
            }
            let Some(max) = number(&buf[..n]) else { continue };
            let current = slurp(&g.current, &mut buf).and_then(|n| number(&buf[..n])).unwrap_or(0);
            let clean = slurp(&g.stat, &mut buf).map_or(0, |n| {
                let stat = &buf[..n];
                let of = |key: &[u8]| field(stat, key).unwrap_or(0);
                of(b"inactive_file ").saturating_sub(of(b"file_dirty ")).saturating_sub(of(b"file_writeback "))
            });
            let room = cgroup_room(max, current, clean, resident);
            if room < own_room {
                own_room = room;
                own_limit = max;
            }
        }

        // `ulimit -v` and `ulimit -d`: limits on this process alone.
        let mut status_len = None;
        for (resource, key) in [(libc::RLIMIT_AS, &b"VmSize:"[..]), (libc::RLIMIT_DATA, &b"VmData:"[..])] {
            // SAFETY: a plain struct the call fills.
            let mut lim: libc::rlimit = unsafe { std::mem::zeroed() };
            if unsafe { libc::getrlimit(resource, &mut lim) } != 0 || lim.rlim_cur == libc::RLIM_INFINITY {
                continue;
            }
            let limit = lim.rlim_cur as u64;
            if status_len.is_none() {
                status_len = slurp(c"/proc/self/status", &mut buf);
            }
            let Some(n) = status_len else { break };
            let used = field(&buf[..n], key).map_or(0, |kb| kb.saturating_mul(1024));
            let room = limit.saturating_sub(used);
            if room < own_room {
                own_room = room;
                own_limit = limit;
            }
        }
        if own_limit == 0 {
            own_room = 0;
        }

        let ram = if swap { mem_available } else { available };
        Some(Reading { available, total, resident, own_limit, own_room, ram, pressure: memory::PRESSURE_NONE, compressor: None })
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn fields_are_read_by_their_key() {
            let t = b"MemTotal:       15756332 kB\nMemFree:  1 kB\nMemAvailable:   11551260 kB\n";
            assert_eq!(field(t, b"MemAvailable:"), Some(11551260));
            assert_eq!(field(t, b"MemTotal:"), Some(15756332));
            assert_eq!(field(t, b"SwapFree:"), None);
            assert_eq!(field(b"anon 5\ninactive_file 4096\n", b"inactive_file "), Some(4096));
        }

        #[test]
        fn only_clean_cache_the_group_holds_is_room() {
            const M: u64 = 1 << 20;
            // The file read back is clean page cache: 256 MiB the kernel can reclaim.
            assert_eq!(cgroup_room(1024 * M, 900 * M, 256 * M, 644 * M), 380 * M);
            // The same file still dirty: none of it is room yet (the caller passes
            // inactive_file − file_dirty − file_writeback).
            assert_eq!(cgroup_room(1024 * M, 900 * M, 0, 644 * M), 124 * M);
            // A count of cache the group no longer holds lends nothing.
            assert_eq!(cgroup_room(1024 * M, 1000 * M, 256 * M, 1000 * M), 24 * M);
            // A program that reads many files, small itself: the cache is credited.
            assert_eq!(cgroup_room(1024 * M, 1000 * M, 900 * M, 50 * M), 924 * M);
            // Pages charged elsewhere before it moved in: no credit, never a wrap.
            assert_eq!(cgroup_room(1024 * M, 100 * M, 80 * M, 300 * M), 924 * M);
            assert_eq!(cgroup_room(1024 * M, 2048 * M, 0, 0), 0);
        }

        #[test]
        fn zram_is_not_swap_on_disk() {
            let swaps = b"Filename\t\t\t\tType\t\tSize\t\tUsed\t\tPriority\n\
/dev/zram0                              partition\t2097148\t\t163816\t\t100\n\
/dev/nvme0n1p3                          partition\t16145404\t4182348\t\t-2\n\
/swapfile                               file\t\t1024\t\t0\t\t-3\n";
            assert_eq!(disk_swap(swaps), ((16145404 + 1024) * 1024, (16145404 - 4182348 + 1024) * 1024));
            let only_zram = b"Filename Type Size Used Priority\n/dev/zram0 partition 2097148 0 100\n";
            assert_eq!(disk_swap(only_zram), (0, 0));
        }

        #[test]
        fn this_machine_can_be_read() {
            prepare();
            let r = read(false).expect("/proc/meminfo");
            assert!(r.total > 0 && r.available <= r.total && r.resident > 0, "{r:?}");
            let s = read(true).unwrap();
            assert!(s.total >= r.total);
        }
    }
}

#[cfg(windows)]
mod windows {
    use windows_sys::Win32::System::JobObjects::{
        JobObjectExtendedLimitInformation, QueryInformationJobObject,
        JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JOB_OBJECT_LIMIT_PROCESS_MEMORY,
    };
    use windows_sys::Win32::System::ProcessStatus::{K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS};
    use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
    use windows_sys::Win32::System::Threading::GetCurrentProcess;

    use zymbol_common::memory::{self, Reading};

    pub(super) fn read(swap: bool) -> Option<Reading> {
        // SAFETY: plain structs, sized as the calls require; no pointer outlives the call.
        unsafe {
            let mut st: MEMORYSTATUSEX = std::mem::zeroed();
            st.dwLength = std::mem::size_of::<MEMORYSTATUSEX>() as u32;
            if GlobalMemoryStatusEx(&mut st) == 0 {
                return None;
            }
            // The commit charge is Windows's wall: there is no overcommit.
            let (available, total) = if swap {
                (st.ullAvailPageFile, st.ullTotalPageFile)
            } else {
                (st.ullAvailPhys.min(st.ullAvailPageFile), st.ullTotalPhys)
            };

            let mut pmc: PROCESS_MEMORY_COUNTERS = std::mem::zeroed();
            pmc.cb = std::mem::size_of::<PROCESS_MEMORY_COUNTERS>() as u32;
            let (resident, commit) = if K32GetProcessMemoryInfo(GetCurrentProcess(), &mut pmc, pmc.cb) != 0 {
                (pmc.WorkingSetSize as u64, pmc.PagefileUsage as u64)
            } else {
                (0, 0)
            };

            // A job's per-process limit is this process's own wall.
            let (mut own_limit, mut own_room) = (0u64, 0u64);
            let mut job: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
            let ok = QueryInformationJobObject(
                std::ptr::null_mut(),
                JobObjectExtendedLimitInformation,
                (&mut job as *mut JOBOBJECT_EXTENDED_LIMIT_INFORMATION).cast(),
                std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
                std::ptr::null_mut(),
            );
            if ok != 0 && job.BasicLimitInformation.LimitFlags & JOB_OBJECT_LIMIT_PROCESS_MEMORY != 0 {
                own_limit = job.ProcessMemoryLimit as u64;
                own_room = own_limit.saturating_sub(commit);
            }

            let ram = st.ullAvailPhys.min(st.ullAvailPageFile);
            Some(Reading { available, total, resident, own_limit, own_room, ram, pressure: memory::PRESSURE_NONE, compressor: None })
        }
    }
}

#[cfg(target_os = "macos")]
mod macos {
    use std::ffi::CStr;

    use zymbol_common::memory::{self, Reading};

    use super::spell::{monotonic_ns, paid_with_swap};

    /// One sysctl into a value of type `T`.
    fn sysctl<T: Copy>(name: &CStr) -> Option<T> {
        // SAFETY: `T` is a plain value of the size the kernel writes, checked after.
        unsafe {
            let mut value: T = std::mem::zeroed();
            let mut size = std::mem::size_of::<T>();
            let rc = libc::sysctlbyname(
                name.as_ptr(),
                (&mut value as *mut T).cast(),
                &mut size,
                std::ptr::null_mut(),
                0,
            );
            (rc == 0 && size == std::mem::size_of::<T>()).then_some(value)
        }
    }

    /// One sysctl that is a count, whether the kernel keeps it in 32 bits or
    /// in 64: both targets are little-endian, so 4 bytes written into a zeroed
    /// `u64` read as the same number.
    fn sysctl_count(name: &CStr) -> Option<u64> {
        // SAFETY: a buffer of 8 bytes, of which the kernel says how many it wrote.
        unsafe {
            let mut value: u64 = 0;
            let mut size = std::mem::size_of::<u64>();
            let rc = libc::sysctlbyname(
                name.as_ptr(),
                (&mut value as *mut u64).cast(),
                &mut size,
                std::ptr::null_mut(),
                0,
            );
            (rc == 0 && (size == 4 || size == 8)).then_some(value)
        }
    }

    /// What the compressor can still take, in bytes of the pages it would
    /// hold. XNU counts it exhausted — and jetsam kills the process with the
    /// most memory compressed — at 98 % of the pages it may hold
    /// (`c_segment_pages_compressed_nearing_limit`): on GitHub's runners the
    /// last two readings before the kill were 44 855 and 44 703 MiB of a
    /// limit of 45 806 (GLB-160, 2026-12-18). `None` when it cannot be read.
    fn compressor_room() -> Option<u64> {
        let limit = sysctl_count(c"vm.compressor_segment_pages_compressed_limit")?;
        let held = sysctl_count(c"vm.compressor_segment_pages_compressed")?;
        let page = sysctl_count(c"hw.pagesize")?;
        (limit != 0).then(|| (limit * 98 / 100).saturating_sub(held).saturating_mul(page))
    }

    pub(super) fn read(swap: bool) -> Option<Reading> {
        let ram: u64 = sysctl(c"hw.memsize")?;
        // The percentage of memory the kernel counts as available (what the
        // memory-pressure machinery itself reads).
        let level: i32 = sysctl(c"kern.memorystatus_level")?;
        let mut available = ram / 100 * level.clamp(0, 100) as u64;
        let mut total = ram;
        // macOS keeps that level up by compressing pages and growing its swap
        // on disk, which has no cap: on GitHub's runners it never fell under a
        // third of the memory while a program pushed 21.8 GB into the swap
        // (GLB-160). As on Linux, the swap the system pays in the current
        // spell is taken out when the swap does not count.
        let sw = sysctl::<libc::xsw_usage>(c"vm.swapusage");
        if swap {
            if let Some(sw) = sw {
                available = available.saturating_add(sw.xsu_avail);
                total = total.saturating_add(sw.xsu_total);
            }
        } else if let Some(sw) = sw {
            available = available.saturating_sub(paid_with_swap(sw.xsu_used, monotonic_ns()));
        }
        let mem = if swap { ram / 100 * level.clamp(0, 100) as u64 } else { available };
        // And the kernel's own word, which jetsam acts on: 1 normal, 2 warning,
        // 4 critical. It killed a program with the level still at 80 % — pages
        // of text compress well, and the compressor filled first.
        let pressure = match sysctl::<i32>(c"kern.memorystatus_vm_pressure_level") {
            Some(4) => memory::PRESSURE_CRITICAL,
            Some(2) => memory::PRESSURE_WARN,
            _ => memory::PRESSURE_NONE,
        };
        // SAFETY: a plain struct of the size passed.
        let resident = unsafe {
            let mut info: libc::proc_taskinfo = std::mem::zeroed();
            let size = std::mem::size_of::<libc::proc_taskinfo>() as i32;
            let n = libc::proc_pidinfo(
                libc::getpid(),
                libc::PROC_PIDTASKINFO,
                0,
                (&mut info as *mut libc::proc_taskinfo).cast(),
                size,
            );
            if n == size { info.pti_resident_size } else { 0 }
        };
        // And the compressor's room: it fills on pages that compress well (a
        // text of one letter, a buffer of zeros) with the level and the
        // pressure both quiet.
        let compressor = compressor_room();
        Some(Reading { available, total, resident, own_limit: 0, own_room: 0, ram: mem, pressure, compressor })
    }
}
