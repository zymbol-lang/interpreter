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
//!   system with 31 MiB). The process's own wall is the tightest of every
//!   cgroup v2 limit between its group and the root —
//!   `memory.max − (memory.current − inactive_file)`, since the kernel reclaims
//!   inactive page cache before it kills anything — and of `ulimit -v` and
//!   `ulimit -d` (`RLIMIT_AS` against `VmSize`, `RLIMIT_DATA` against
//!   `VmData`). A cgroup is the program's box, not the host: the kernel kills
//!   inside it, never outside, so the host's reserve is not taken out of it.
//! * Windows: `GlobalMemoryStatusEx` — the available physical memory, never
//!   more than the commit still available; with the swap, the commit alone —
//!   and, as the process's own wall, a Job Object's per-process limit.
//! * macOS: `kern.memorystatus_level` × `hw.memsize` (+ `vm.swapusage`).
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

#[cfg(target_os = "linux")]
mod linux {
    use std::ffi::{CStr, CString};
    use std::sync::OnceLock;

    use zymbol_common::memory::Reading;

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

    pub(super) fn read(swap: bool) -> Option<Reading> {
        let mut buf = [0u8; 8192];
        let n = slurp(c"/proc/meminfo", &mut buf)?;
        let info = &buf[..n];
        let kib = |key: &[u8]| field(info, key).map(|v| v.saturating_mul(1024));
        let mut total = kib(b"MemTotal:")?;
        let mut available = kib(b"MemAvailable:")?;
        if swap {
            // Unreadable, no swap is counted: the safe side.
            let (t, f) = slurp(c"/proc/swaps", &mut buf).map_or((0, 0), |n| disk_swap(&buf[..n]));
            total = total.saturating_add(t);
            available = available.saturating_add(f);
        }

        // The process's own wall: the tightest cgroup, then the rlimits.
        let (mut own_limit, mut own_room) = (0u64, u64::MAX);
        for g in GROUPS.get().map(Vec::as_slice).unwrap_or(&[]) {
            let Some(n) = slurp(&g.max, &mut buf) else { continue };
            if buf[..n].starts_with(b"max") {
                continue;
            }
            let Some(max) = number(&buf[..n]) else { continue };
            let current = slurp(&g.current, &mut buf).and_then(|n| number(&buf[..n])).unwrap_or(0);
            let inactive = slurp(&g.stat, &mut buf).and_then(|n| field(&buf[..n], b"inactive_file ")).unwrap_or(0);
            let room = max.saturating_sub(current.saturating_sub(inactive));
            if room < own_room {
                own_room = room;
                own_limit = max;
            }
        }

        let page = PAGE.get().copied().unwrap_or(4096);
        let resident = slurp(c"/proc/self/statm", &mut buf)
            .and_then(|n| {
                let s = &buf[..n];
                let sp = s.iter().position(|&b| b == b' ')?;
                number(&s[sp..])
            })
            .map_or(0, |pages| pages.saturating_mul(page));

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

        Some(Reading { available, total, resident, own_limit, own_room })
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

    use zymbol_common::memory::Reading;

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

            Some(Reading { available, total, resident, own_limit, own_room })
        }
    }
}

#[cfg(target_os = "macos")]
mod macos {
    use std::ffi::CStr;

    use zymbol_common::memory::Reading;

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

    pub(super) fn read(swap: bool) -> Option<Reading> {
        let ram: u64 = sysctl(c"hw.memsize")?;
        // The percentage of memory the kernel counts as available (what the
        // memory-pressure machinery itself reads).
        let level: i32 = sysctl(c"kern.memorystatus_level")?;
        let mut available = ram / 100 * level.clamp(0, 100) as u64;
        let mut total = ram;
        if swap {
            if let Some(sw) = sysctl::<libc::xsw_usage>(c"vm.swapusage") {
                available = available.saturating_add(sw.xsu_avail);
                total = total.saturating_add(sw.xsu_total);
            }
        }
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
        Some(Reading { available, total, resident, own_limit: 0, own_room: 0 })
    }
}
