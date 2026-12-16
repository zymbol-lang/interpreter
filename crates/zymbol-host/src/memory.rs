//! What the system can still give a program, read live (D-35,
//! `zymbol-design/MEMORY_LIMITS.md` M-1).
//!
//! [`read`] is the [`zymbol_common::memory::Reader`] the CLI installs. It runs
//! inside the allocator, so it must not allocate: it reads into buffers on
//! the stack, through the operating system directly. What can be prepared —
//! the paths of the cgroups above the process — is prepared once, by
//! [`prepare`], before the guard is armed.
//!
//! * Linux: `MemAvailable` (+ `SwapFree`) from `/proc/meminfo`, and every
//!   cgroup v2 limit between the process's group and the root:
//!   `memory.max − (memory.current − inactive_file)`, since the kernel reclaims
//!   inactive page cache before it kills anything. `ulimit -v` and `ulimit -d`
//!   (`RLIMIT_AS` against `VmSize`, `RLIMIT_DATA` against `VmData`) are the
//!   process's own wall.
//! * Windows: `GlobalMemoryStatusEx` — the available physical memory, never
//!   more than the commit still available; with the swap, the commit alone —
//!   and, as the process's own wall, a Job Object's per-process limit.
//! * macOS: `kern.memorystatus_level` × `hw.memsize` (+ `vm.swapusage`).
//! * Anything else: `None`, and nothing is watched.

use zymbol_common::memory::Reading;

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

    pub(super) fn read(swap: bool) -> Option<Reading> {
        let mut buf = [0u8; 8192];
        let n = slurp(c"/proc/meminfo", &mut buf)?;
        let info = &buf[..n];
        let kib = |key: &[u8]| field(info, key).map(|v| v.saturating_mul(1024));
        let mut total = kib(b"MemTotal:")?;
        let mut available = kib(b"MemAvailable:")?;
        if swap {
            total = total.saturating_add(kib(b"SwapTotal:").unwrap_or(0));
            available = available.saturating_add(kib(b"SwapFree:").unwrap_or(0));
        }

        for g in GROUPS.get().map(Vec::as_slice).unwrap_or(&[]) {
            let Some(n) = slurp(&g.max, &mut buf) else { continue };
            if buf[..n].starts_with(b"max") {
                continue;
            }
            let Some(max) = number(&buf[..n]) else { continue };
            let current = slurp(&g.current, &mut buf).and_then(|n| number(&buf[..n])).unwrap_or(0);
            let inactive = slurp(&g.stat, &mut buf).and_then(|n| field(&buf[..n], b"inactive_file ")).unwrap_or(0);
            let used = current.saturating_sub(inactive);
            available = available.min(max.saturating_sub(used));
            total = total.min(max);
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
        let (mut own_limit, mut own_room) = (0u64, u64::MAX);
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
