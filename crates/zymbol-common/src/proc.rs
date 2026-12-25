//! `std/proc` — starting another program and talking to it while it runs
//! (`zymbol-design/PROCESSES.md`, phase 1: pipes, no terminal).
//!
//! One implementation for the two Rust engines, as [`crate::shell`] is for
//! `<\ \>`: they turn their values into [`Arg`]s and what comes back into
//! values, and nothing else.
//!
//! **The program never waits on the child, except for as long as it said.** A
//! child that does not read fills its pipe, and one that writes to a pipe nobody
//! empties stops; so three threads of the host sit between: one feeds stdin from
//! a queue, and two drain stdout and stderr into buffers `read` and `read_err`
//! empty. A fourth learns when the child ends. The language has no threads: a
//! program sees a name, and bytes that came or did not.
//!
//! **A process ends with the program** (P-7), and what it started with it: each
//! is the leader of a process group of its own, and the group is killed by
//! `stop`, at any exit of this process, and by the signals that end it.
//!
//! The leader is not reaped until `stop`: while it is a zombie its number is
//! nobody else's, so a signal to its group can never reach a stranger (GLB-150
//! is what a wrong number costs).

use std::collections::HashMap;
use std::io::{Read, Write};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Condvar, LazyLock, Mutex, MutexGuard};
use std::time::{Duration, Instant};

/// An argument, as either engine hands it over.
pub enum Arg {
    Text(String),
    Int(i64),
    /// An array whose every element is a String or a Char.
    Texts(Vec<String>),
    /// Anything else.
    Other,
}

/// What a function gives back.
#[derive(Debug, PartialEq, Eq)]
pub enum Answer {
    Unit,
    /// Bytes, one Char 0x00–0xFF each (D-22).
    Bytes(String),
    Int(i64),
}

#[derive(Debug, PartialEq, Eq)]
pub enum Failure {
    /// The program's own mistake: raised.
    Hard(String),
    /// Something outside it: a soft `##IO`, a value.
    Io(String),
}

/// `(name, arity)` of every function.
pub const FUNCTIONS: &[(&str, i8)] = &[
    ("start", 3),
    ("write", 2),
    ("read", 2),
    ("read_err", 2),
    ("close_input", 1),
    ("wait", 2),
    ("stop", 1),
];

struct Process {
    child: Child,
    shared: Arc<Shared>,
}

#[derive(Default)]
struct Shared {
    state: Mutex<State>,
    changed: Condvar,
}

#[derive(Default)]
struct State {
    /// Written by the program and not yet taken by the child.
    input: Vec<u8>,
    /// No more will be written: the program closed it, or the child did.
    input_closed: bool,
    out: Stream,
    err: Stream,
    /// The exit status, once it has ended.
    status: Option<i64>,
    /// `stop` was called: the threads have nobody to work for.
    stopped: bool,
}

#[derive(Default)]
struct Stream {
    bytes: Vec<u8>,
    ended: bool,
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, State> {
        // A thread of ours that panicked left the state readable all the same.
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }
    fn change(&self, f: impl FnOnce(&mut State)) {
        f(&mut self.lock());
        self.changed.notify_all();
    }
    /// Wait until `ready`, or `ms` at most.
    fn wait_for(&self, ms: u64, ready: impl Fn(&State) -> bool) -> MutexGuard<'_, State> {
        // Past what a clock can count, there is no deadline.
        let deadline = Instant::now().checked_add(Duration::from_millis(ms));
        let mut state = self.lock();
        while !ready(&state) {
            state = match deadline {
                None => self.changed.wait(state).unwrap_or_else(|e| e.into_inner()),
                Some(at) => {
                    let left = at.saturating_duration_since(Instant::now());
                    if left.is_zero() {
                        break;
                    }
                    self.changed.wait_timeout(state, left).unwrap_or_else(|e| e.into_inner()).0
                }
            };
        }
        state
    }
}

static PROCESSES: LazyLock<Mutex<HashMap<String, Process>>> = LazyLock::new(Mutex::default);

fn hard(message: String) -> Failure {
    Failure::Hard(message)
}

/// Call `proc::name` with `args`.
pub fn call(name: &str, args: Vec<Arg>) -> Result<Answer, Failure> {
    let mut it = args.into_iter();
    let (a, b, c) = (it.next(), it.next(), it.next());
    match (name, a, b, c) {
        ("start", Some(Arg::Text(name)), Some(Arg::Text(cmd)), Some(Arg::Texts(args))) => start(name, &cmd, &args),
        ("start", ..) => Err(hard("proc::start: expected (String, String, Array of String)".into())),
        ("write", Some(Arg::Text(name)), Some(Arg::Text(bytes)), _) => write(&name, &bytes),
        ("write", ..) => Err(hard("proc::write: expected (String, String)".into())),
        ("read" | "read_err", Some(Arg::Text(process)), Some(Arg::Int(ms)), _) => {
            read(&process, name == "read_err", limit(name, ms)?)
        }
        ("wait", Some(Arg::Text(process)), Some(Arg::Int(ms)), _) => wait(&process, limit(name, ms)?),
        ("read" | "read_err" | "wait", ..) => Err(hard(format!("proc::{name}: expected (String, Int)"))),
        ("close_input", Some(Arg::Text(name)), ..) => close_input(&name),
        ("stop", Some(Arg::Text(name)), ..) => stop(&name),
        _ => Err(hard(format!("proc::{name}: expected (String)"))),
    }
}

/// A time limit in milliseconds.
fn limit(function: &str, ms: i64) -> Result<u64, Failure> {
    u64::try_from(ms).map_err(|_| hard(format!("proc::{function}: a wait of {ms} ms is out of range: it goes from 0")))
}

fn table() -> MutexGuard<'static, HashMap<String, Process>> {
    PROCESSES.lock().unwrap_or_else(|e| e.into_inner())
}

/// The process a name stands for. The table is not held while it is waited on.
fn shared(name: &str) -> Result<Arc<Shared>, Failure> {
    table().get(name).map(|p| p.shared.clone()).ok_or_else(|| unknown(name))
}

fn unknown(name: &str) -> Failure {
    Failure::Io(format!("no process is named '{name}'"))
}

fn start(name: String, cmd: &str, args: &[String]) -> Result<Answer, Failure> {
    let mut table = table();
    if let Some(p) = table.get(&name) {
        return Err(Failure::Io(if p.shared.lock().status.is_none() {
            format!("process '{name}' is already running")
        } else {
            format!("process '{name}' has ended and its name is still taken: proc::stop frees it")
        }));
    }
    let mut command = Command::new(cmd);
    command.args(args).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        command.process_group(0);
    }
    ending::prepare();
    let slot = ending::reserve().ok_or_else(|| Failure::Io(format!("cannot start '{cmd}': too many processes are running")))?;
    let mut child = command.spawn().map_err(|e| Failure::Io(format!("cannot start '{cmd}': {e}")))?;
    slot.keep(child.id());

    let shared = Arc::new(Shared::default());
    if let Some(pipe) = child.stdin.take() {
        let shared = shared.clone();
        std::thread::spawn(move || feed(pipe, &shared));
    }
    if let Some(pipe) = child.stdout.take() {
        let shared = shared.clone();
        std::thread::spawn(move || drain(pipe, &shared, |s| &mut s.out));
    }
    if let Some(pipe) = child.stderr.take() {
        let shared = shared.clone();
        std::thread::spawn(move || drain(pipe, &shared, |s| &mut s.err));
    }
    ending::watch(&child, shared.clone());
    table.insert(name, Process { child, shared });
    Ok(Answer::Unit)
}

/// The thread that writes the queue to the child's input, and closes it.
fn feed(mut pipe: impl Write, shared: &Shared) {
    loop {
        let bytes = {
            let mut state = shared.lock();
            while state.input.is_empty() && !state.input_closed && !state.stopped {
                state = shared.changed.wait(state).unwrap_or_else(|e| e.into_inner());
            }
            if state.stopped || state.input.is_empty() {
                return;
            }
            std::mem::take(&mut state.input)
        };
        if pipe.write_all(&bytes).and_then(|()| pipe.flush()).is_err() {
            // The child closed its input, or ended: nobody will read the rest.
            shared.change(|s| {
                s.input_closed = true;
                s.input = Vec::new();
            });
            return;
        }
    }
}

/// The thread that empties one of the child's outputs.
fn drain(mut pipe: impl Read, shared: &Shared, stream: fn(&mut State) -> &mut Stream) {
    let mut chunk = [0u8; 16 * 1024];
    loop {
        let n = match pipe.read(&mut chunk) {
            Ok(0) => break,
            Ok(n) => n,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(_) => break,
        };
        let mut state = shared.lock();
        // Past the line of the memory guard, what is kept stops growing: the
        // child waits on its pipe until the program reads.
        while crate::memory::pending() && !stream(&mut state).bytes.is_empty() && !state.stopped {
            state = shared.changed.wait_timeout(state, Duration::from_millis(50)).unwrap_or_else(|e| e.into_inner()).0;
        }
        if state.stopped {
            return;
        }
        stream(&mut state).bytes.extend_from_slice(&chunk[..n]);
        drop(state);
        shared.changed.notify_all();
    }
    shared.change(|s| stream(s).ended = true);
}

fn write(name: &str, text: &str) -> Result<Answer, Failure> {
    let mut bytes = Vec::with_capacity(text.len());
    for c in text.chars() {
        bytes.push(u8::try_from(c).map_err(|_| {
            hard(format!(
                "proc::write: '{}' is U+{:04X}, out of range for a byte: a byte is a Char from 0x00 to 0xFF",
                c, c as u32
            ))
        })?);
    }
    let shared = shared(name)?;
    let mut state = shared.lock();
    writable(name, &state)?;
    state.input.append(&mut bytes);
    drop(state);
    shared.changed.notify_all();
    Ok(Answer::Unit)
}

fn writable(name: &str, state: &State) -> Result<(), Failure> {
    if state.status.is_some() {
        return Err(Failure::Io(format!("process '{name}' is not running")));
    }
    if state.input_closed {
        return Err(Failure::Io(format!("the input of process '{name}' is closed")));
    }
    Ok(())
}

fn close_input(name: &str) -> Result<Answer, Failure> {
    let shared = shared(name)?;
    writable(name, &shared.lock())?;
    // What is queued is still written: `feed` empties it before it returns.
    shared.change(|s| s.input_closed = true);
    Ok(Answer::Unit)
}

fn read(name: &str, error_output: bool, ms: u64) -> Result<Answer, Failure> {
    let shared = shared(name)?;
    let of = |s: &State| if error_output { (s.err.bytes.is_empty(), s.err.ended) } else { (s.out.bytes.is_empty(), s.out.ended) };
    let mut state = shared.wait_for(ms, |s| {
        let (empty, ended) = of(s);
        !empty || ended
    });
    let (empty, ended) = of(&state);
    if empty && ended {
        return Err(Failure::Io(if error_output {
            format!("process '{name}' has closed its error output, and nothing is left to read")
        } else {
            format!("process '{name}' has closed its output, and nothing is left to read")
        }));
    }
    let stream = if error_output { &mut state.err } else { &mut state.out };
    let bytes = std::mem::take(&mut stream.bytes);
    drop(state);
    // A reader held by the memory guard may go on.
    shared.changed.notify_all();
    Ok(Answer::Bytes(bytes.into_iter().map(char::from).collect()))
}

fn wait(name: &str, ms: u64) -> Result<Answer, Failure> {
    let shared = shared(name)?;
    let state = shared.wait_for(ms, |s| s.status.is_some());
    Ok(state.status.map_or(Answer::Unit, Answer::Int))
}

fn stop(name: &str) -> Result<Answer, Failure> {
    let mut process = table().remove(name).ok_or_else(|| unknown(name))?;
    process.shared.change(|s| s.stopped = true);
    ending::end(&mut process.child);
    Ok(Answer::Unit)
}

/// Ending what was started: by name, and all of it with the program.
#[cfg(unix)]
mod ending {
    use super::{Arc, Child, Shared};
    use std::sync::Once;
    use std::sync::atomic::{AtomicI32, Ordering::SeqCst};

    /// The groups that are alive, by the number of their leader. A plain array
    /// of atomics because a signal handler reads it, and one may not take a lock
    /// or allocate. `0` is free, `RESERVED` is about to be used.
    static GROUPS: [AtomicI32; 1024] = [const { AtomicI32::new(0) }; 1024];
    const RESERVED: i32 = -1;

    pub struct Slot(Option<&'static AtomicI32>);
    impl Slot {
        pub fn keep(mut self, pid: u32) {
            if let Some(slot) = self.0.take() {
                slot.store(i32::try_from(pid).unwrap_or(0), SeqCst);
            }
        }
    }
    impl Drop for Slot {
        fn drop(&mut self) {
            if let Some(slot) = self.0 {
                slot.store(0, SeqCst);
            }
        }
    }

    /// Room for one more, given back if the process does not start.
    pub fn reserve() -> Option<Slot> {
        GROUPS.iter().find(|g| g.compare_exchange(0, RESERVED, SeqCst, SeqCst).is_ok()).map(|g| Slot(Some(g)))
    }

    /// Kill every group: async-signal-safe, for the handler and for `atexit`.
    extern "C" fn kill_all() {
        for group in &GROUPS {
            kill_group(group.load(SeqCst));
        }
    }

    fn kill_group(pid: i32) {
        // 0 is our own group and -1 everybody: neither is ever signalled.
        if pid > 1 {
            // SAFETY: kill(2) takes plain integers and touches no memory of ours.
            unsafe {
                libc::kill(-pid, libc::SIGKILL);
            }
        }
    }

    extern "C" fn on_signal(signal: libc::c_int) {
        kill_all();
        // Then what the signal would have done without us.
        // SAFETY: signal(2) and raise(3) are async-signal-safe.
        unsafe {
            libc::signal(signal, libc::SIG_DFL);
            libc::raise(signal);
        }
    }

    /// Before the first process: from now on none outlives this program.
    pub fn prepare() {
        static ONCE: Once = Once::new();
        ONCE.call_once(|| {
            // SAFETY: plain C calls; both functions only read `GROUPS` and call
            // kill(2). A signal somebody already handles, or ignores, is left alone.
            unsafe {
                libc::atexit(kill_all);
                for signal in [libc::SIGINT, libc::SIGTERM, libc::SIGHUP] {
                    let mut old: libc::sigaction = std::mem::zeroed();
                    if libc::sigaction(signal, std::ptr::null(), &mut old) == 0 && old.sa_sigaction == libc::SIG_DFL {
                        libc::signal(signal, on_signal as extern "C" fn(libc::c_int) as libc::sighandler_t);
                    }
                }
            }
        });
    }

    /// A thread that learns when the process ends, and leaves it unreaped.
    pub fn watch(child: &Child, shared: Arc<Shared>) {
        let pid = child.id();
        std::thread::spawn(move || {
            let status = loop {
                // SAFETY: `info` is ours and waitid(2) fills it in.
                let (rc, info) = unsafe {
                    let mut info: libc::siginfo_t = std::mem::zeroed();
                    (libc::waitid(libc::P_PID, pid as libc::id_t, &mut info, libc::WEXITED | libc::WNOWAIT), info)
                };
                if rc == 0 {
                    // SAFETY: after waitid(2) these fields are the ones set.
                    let status = unsafe { info.si_status() } as i64;
                    // Ended by a signal: 128 and its number, as a shell says it.
                    break if info.si_code == libc::CLD_EXITED { status } else { 128 + status };
                }
                if std::io::Error::last_os_error().raw_os_error() != Some(libc::EINTR) {
                    return; // `stop` reaped it first
                }
            };
            shared.change(|s| s.status = Some(status));
        });
    }

    /// End the process and everything in its group, now.
    pub fn end(child: &mut Child) {
        let pid = i32::try_from(child.id()).unwrap_or(0);
        kill_group(pid);
        // The slot goes before the number does.
        for group in &GROUPS {
            let _ = group.compare_exchange(pid, 0, SeqCst, SeqCst);
        }
        let _ = child.wait();
    }
}

#[cfg(windows)]
mod ending {
    use super::{Arc, Child, Shared};
    use std::sync::{Mutex, Once};
    use std::time::Duration;

    static ALIVE: Mutex<Vec<u32>> = Mutex::new(Vec::new());

    pub struct Slot;
    impl Slot {
        pub fn keep(self, pid: u32) {
            if let Ok(mut alive) = ALIVE.lock() {
                alive.push(pid);
            }
        }
    }
    pub fn reserve() -> Option<Slot> {
        Some(Slot)
    }

    fn kill_tree(pid: u32) {
        let _ = std::process::Command::new("taskkill")
            .args(["/T", "/F", "/PID", &pid.to_string()])
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status();
    }

    unsafe extern "C" {
        fn atexit(f: extern "C" fn()) -> i32;
    }

    extern "C" fn kill_all() {
        let alive = ALIVE.lock().map(|a| a.clone()).unwrap_or_default();
        alive.into_iter().for_each(kill_tree);
    }

    /// Ctrl+C reaches the whole console, the children included.
    pub fn prepare() {
        static ONCE: Once = Once::new();
        // SAFETY: the C runtime's own function, given one that only reads `ALIVE`.
        ONCE.call_once(|| unsafe {
            atexit(kill_all);
        });
    }

    pub fn watch(child: &Child, shared: Arc<Shared>) {
        use std::os::windows::io::AsRawHandle;
        unsafe extern "system" {
            fn GetExitCodeProcess(process: *mut std::ffi::c_void, code: *mut u32) -> i32;
        }
        const STILL_ACTIVE: u32 = 259;
        let handle = child.as_raw_handle() as usize;
        std::thread::spawn(move || {
            loop {
                {
                    // `stop` closes the handle after it sets this, under the lock.
                    let mut state = shared.lock();
                    if state.stopped {
                        return;
                    }
                    let mut code = 0u32;
                    // SAFETY: the handle is open while the process is in the table.
                    let ok = unsafe { GetExitCodeProcess(handle as *mut std::ffi::c_void, &mut code) };
                    if ok != 0 && code != STILL_ACTIVE {
                        state.status = Some(i64::from(code as i32));
                        break;
                    }
                }
                std::thread::sleep(Duration::from_millis(5));
            }
            shared.changed.notify_all();
        });
    }

    pub fn end(child: &mut Child) {
        let pid = child.id();
        // A process that has ended may have lent its number to another.
        if matches!(child.try_wait(), Ok(None)) {
            kill_tree(pid);
        }
        if let Ok(mut alive) = ALIVE.lock() {
            alive.retain(|&p| p != pid);
        }
        let _ = child.wait();
    }
}

#[cfg(not(any(unix, windows)))]
mod ending {
    use super::{Arc, Child, Shared};
    pub struct Slot;
    impl Slot {
        pub fn keep(self, _pid: u32) {}
    }
    pub fn reserve() -> Option<Slot> {
        Some(Slot)
    }
    pub fn prepare() {}
    pub fn watch(_child: &Child, _shared: Arc<Shared>) {}
    pub fn end(child: &mut Child) {
        let _ = child.kill();
        let _ = child.wait();
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    fn text(t: &str) -> Arg {
        Arg::Text(t.into())
    }
    fn sh(name: &str, script: &str) {
        call("start", vec![text(name), text("sh"), Arg::Texts(vec!["-c".into(), script.into()])]).unwrap();
    }
    fn read_all(name: &str, stream: &str) -> String {
        let mut all = String::new();
        while let Ok(Answer::Bytes(b)) = call(stream, vec![text(name), Arg::Int(5000)]) {
            all += &b;
        }
        all
    }
    fn io(m: &str) -> Result<Answer, Failure> {
        Err(Failure::Io(m.into()))
    }

    #[test]
    fn a_conversation_goes_both_ways() {
        sh("t1", "while read x; do echo \"<$x>\"; done; echo end >&2; exit 3");
        assert_eq!(call("read", vec![text("t1"), Arg::Int(0)]), Ok(Answer::Bytes(String::new())));
        call("write", vec![text("t1"), text("uno\n")]).unwrap();
        assert_eq!(call("read", vec![text("t1"), Arg::Int(5000)]), Ok(Answer::Bytes("<uno>\n".into())));
        assert_eq!(call("wait", vec![text("t1"), Arg::Int(0)]), Ok(Answer::Unit));
        call("write", vec![text("t1"), text("dos\n")]).unwrap();
        call("close_input", vec![text("t1")]).unwrap();
        assert_eq!(call("wait", vec![text("t1"), Arg::Int(5000)]), Ok(Answer::Int(3)));
        assert_eq!(read_all("t1", "read"), "<dos>\n");
        assert_eq!(read_all("t1", "read_err"), "end\n");
        assert_eq!(call("write", vec![text("t1"), text("x")]), io("process 't1' is not running"));
        call("stop", vec![text("t1")]).unwrap();
        assert_eq!(call("stop", vec![text("t1")]), io("no process is named 't1'"));
    }

    #[test]
    fn neither_side_stops_the_other_on_a_full_pipe() {
        // 4 MiB each way, sixty times what a pipe holds, and nobody reads until the end.
        sh("t2", "cat; head -c 4194304 /dev/zero >&2");
        call("write", vec![text("t2"), text(&"ÿ".repeat(4 << 20))]).unwrap();
        call("close_input", vec![text("t2")]).unwrap();
        assert_eq!(call("wait", vec![text("t2"), Arg::Int(20000)]), Ok(Answer::Int(0)));
        assert_eq!(read_all("t2", "read").chars().filter(|c| *c == 'ÿ').count(), 4 << 20);
        assert_eq!(read_all("t2", "read_err").len(), 4 << 20);
        call("stop", vec![text("t2")]).unwrap();
    }

    #[test]
    fn stop_ends_what_the_process_started() {
        sh("t3", "sleep 60 & echo $!; wait");
        let Ok(Answer::Bytes(pid)) = call("read", vec![text("t3"), Arg::Int(5000)]) else { panic!("no pid") };
        let pid: i32 = pid.trim().parse().unwrap();
        call("stop", vec![text("t3")]).unwrap();
        // Killed, it is a zombie until init reaps it: give it a moment.
        let gone = (0..200).any(|_| {
            std::thread::sleep(Duration::from_millis(10));
            unsafe { libc::kill(pid, 0) != 0 }
        });
        assert!(gone, "the sleep outlived its process");
    }

    #[test]
    fn what_cannot_be_done_says_so() {
        assert!(matches!(
            call("start", vec![text("t4"), text("no-such-program-zy"), Arg::Texts(vec![])]),
            Err(Failure::Io(m)) if m.starts_with("cannot start 'no-such-program-zy': ")
        ));
        sh("t4", "kill -TERM $$");
        assert_eq!(call("wait", vec![text("t4"), Arg::Int(5000)]), Ok(Answer::Int(128 + 15)));
        assert_eq!(
            call("start", vec![text("t4"), text("sh"), Arg::Texts(vec![])]),
            io("process 't4' has ended and its name is still taken: proc::stop frees it")
        );
        call("stop", vec![text("t4")]).unwrap();
        assert!(matches!(call("read", vec![text("t4"), Arg::Int(-1)]), Err(Failure::Hard(_))));
        assert!(matches!(call("write", vec![text("t4"), text("€")]), Err(Failure::Hard(_))));
    }
}
