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
//! **A process ends with the program** (P-7), and what it started with it. On Unix
//! each is the leader of a process group of its own, and the group is killed by
//! `stop`, at any exit of this process, and by the signals that end it; on
//! Windows each is in a job of its own.
//!
//! On Unix the leader is not reaped until `stop`: while it is a zombie its number is
//! nobody else's, so a signal to its group can never reach a stranger (GLB-150
//! is what a wrong number costs).

use crate::native::{bytes_of, text_of, Answer, Arg, Hard, Outcome};
use std::collections::HashMap;
use std::io::{Read, Write};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Condvar, LazyLock, Mutex, MutexGuard};
use std::time::{Duration, Instant};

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
    /// It and everything it started, to be ended together.
    family: ending::Family,
    shared: Arc<Shared>,
}

/// How many can be started and not stopped.
const MOST: usize = 1024;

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

/// Why a call does not answer.
#[derive(Debug, PartialEq, Eq)]
enum Failure {
    /// The program's own mistake: raised.
    Mistake(Hard),
    /// Something outside it: a soft `##IO`, a value.
    Io(String),
}

impl From<Hard> for Failure {
    fn from(h: Hard) -> Self {
        Failure::Mistake(h)
    }
}

/// Call `proc::name` with `args`.
pub fn call(name: &str, args: Vec<Arg>) -> Outcome {
    match run(name, args) {
        Ok(answer) => Ok(answer),
        Err(Failure::Io(message)) => Ok(Answer::Soft("IO", message)),
        Err(Failure::Mistake(mistake)) => Err(mistake),
    }
}

fn run(name: &str, args: Vec<Arg>) -> Result<Answer, Failure> {
    let mut it = args.into_iter();
    let (a, b, c) = (it.next(), it.next(), it.next());
    match (name, a, b, c) {
        ("start", Some(Arg::Text(name)), Some(Arg::Text(cmd)), Some(Arg::Texts(args))) => start(name, &cmd, &args),
        ("start", ..) => Err(Hard("proc::start: expected (String, String, Array of String)".into()).into()),
        ("write", Some(Arg::Text(name)), Some(Arg::Text(bytes)), _) => write(&name, &bytes),
        ("write", ..) => Err(Hard("proc::write: expected (String, String)".into()).into()),
        ("read" | "read_err", Some(Arg::Text(process)), Some(Arg::Int(ms)), _) => {
            read(&process, name == "read_err", limit(name, ms)?)
        }
        ("wait", Some(Arg::Text(process)), Some(Arg::Int(ms)), _) => wait(&process, limit(name, ms)?),
        ("read" | "read_err" | "wait", ..) => Err(Hard(format!("proc::{name}: expected (String, Int)")).into()),
        ("close_input", Some(Arg::Text(name)), ..) => close_input(&name),
        ("stop", Some(Arg::Text(name)), ..) => stop(&name),
        _ => Err(Hard(format!("proc::{name}: expected (String)")).into()),
    }
}

/// A time limit in milliseconds.
fn limit(function: &str, ms: i64) -> Result<u64, Hard> {
    u64::try_from(ms).map_err(|_| Hard(format!("proc::{function}: a wait of {ms} ms is out of range: it goes from 0")))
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
    if table.len() >= MOST {
        return Err(Failure::Io(format!("cannot start '{cmd}': too many processes are running")));
    }
    let (mut child, family) =
        ending::spawn(&mut command).map_err(|e| Failure::Io(format!("cannot start '{cmd}': {e}")))?;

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
    table.insert(name, Process { child, family, shared });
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
    let mut bytes = bytes_of(text).map_err(|c| Hard(crate::net::not_a_byte("proc::write", c)))?;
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
    Ok(Answer::Text(text_of(&bytes)))
}

fn wait(name: &str, ms: u64) -> Result<Answer, Failure> {
    let shared = shared(name)?;
    let state = shared.wait_for(ms, |s| s.status.is_some());
    Ok(state.status.map_or(Answer::Unit, Answer::Int))
}

fn stop(name: &str) -> Result<Answer, Failure> {
    let mut process = table().remove(name).ok_or_else(|| unknown(name))?;
    process.shared.change(|s| s.stopped = true);
    ending::end(&mut process.child, process.family);
    Ok(Answer::Unit)
}

/// Ending what was started: by name, and all of it with the program.
#[cfg(unix)]
mod ending {
    use super::{Arc, Child, Command, Shared, MOST};
    use std::os::unix::process::CommandExt;
    use std::sync::Once;
    use std::sync::atomic::{AtomicI32, Ordering::SeqCst};

    /// The process group the child leads: its number is the child's.
    pub struct Family;

    /// The groups that are alive, by the number of their leader. A plain array
    /// of atomics because a signal handler reads it, and one may not take a lock
    /// or allocate. `0` is free, `RESERVED` is about to be used.
    static GROUPS: [AtomicI32; MOST] = [const { AtomicI32::new(0) }; MOST];
    const RESERVED: i32 = -1;

    /// Start it at the head of a group of its own, and write the group down.
    pub fn spawn(command: &mut Command) -> std::io::Result<(Child, Family)> {
        prepare();
        // Its place first: a process with none would outlive the program.
        let slot = GROUPS
            .iter()
            .find(|g| g.compare_exchange(0, RESERVED, SeqCst, SeqCst).is_ok())
            .ok_or_else(|| std::io::Error::other("too many processes are running"))?;
        let started = command.process_group(0).spawn();
        slot.store(started.as_ref().map_or(0, |c| i32::try_from(c.id()).unwrap_or(0)), SeqCst);
        Ok((started?, Family))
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
    fn prepare() {
        static ONCE: Once = Once::new();
        ONCE.call_once(|| {
            crate::native::at_exit(kill_all);
            // SAFETY: plain C calls; the handler only reads `GROUPS` and calls
            // kill(2). A signal somebody already handles, or ignores, is left alone.
            unsafe {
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
    pub fn end(child: &mut Child, _: Family) {
        let pid = i32::try_from(child.id()).unwrap_or(0);
        kill_group(pid);
        // The slot goes before the number does.
        for group in &GROUPS {
            let _ = group.compare_exchange(pid, 0, SeqCst, SeqCst);
        }
        let _ = child.wait();
    }
}

/// On Windows a process does not know who it started, so each goes in a job of
/// its own, with all that comes from it. The job ends with its last handle, and
/// that is ours: the system closes it however this program ends, an "End task"
/// included.
#[cfg(windows)]
mod ending {
    use super::{Arc, Child, Command, Shared};
    use std::io::{Error, Result};
    use std::os::windows::io::{AsHandle, AsRawHandle, FromRawHandle, OwnedHandle};
    use std::os::windows::process::{ChildExt, CommandExt};
    use windows_sys::Win32::System::JobObjects::{
        AssignProcessToJobObject, CreateJobObjectW, JobObjectExtendedLimitInformation, SetInformationJobObject,
        TerminateJobObject, JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
    };
    use windows_sys::Win32::System::Threading::{
        GetExitCodeProcess, ResumeThread, WaitForSingleObject, CREATE_SUSPENDED, INFINITE,
    };

    /// The job.
    pub struct Family(OwnedHandle);

    fn done(ok: i32) -> Result<()> {
        if ok == 0 { Err(Error::last_os_error()) } else { Ok(()) }
    }

    fn job() -> Result<OwnedHandle> {
        // SAFETY: no name and no attributes, so no child inherits it; the
        // handle is ours once it is known not to be null.
        let job = unsafe {
            let job = CreateJobObjectW(std::ptr::null(), std::ptr::null());
            if job.is_null() {
                return Err(Error::last_os_error());
            }
            OwnedHandle::from_raw_handle(job)
        };
        let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        // SAFETY: the structure is the one this class of information names.
        done(unsafe {
            SetInformationJobObject(
                job.as_raw_handle(),
                JobObjectExtendedLimitInformation,
                (&raw const limits).cast(),
                size_of_val(&limits) as u32,
            )
        })?;
        Ok(job)
    }

    /// Start it stopped, and let it run once it is in its job: nothing it starts
    /// can be outside.
    pub fn spawn(command: &mut Command) -> Result<(Child, Family)> {
        let job = job()?;
        let mut child = command.creation_flags(CREATE_SUSPENDED).spawn()?;
        // SAFETY: the three handles are open while `job` and `child` live.
        let running = unsafe {
            done(AssignProcessToJobObject(job.as_raw_handle(), child.as_raw_handle())).and_then(|()| {
                match ResumeThread(child.main_thread_handle().as_raw_handle()) {
                    u32::MAX => Err(Error::last_os_error()),
                    _ => Ok(()),
                }
            })
        };
        if let Err(e) = running {
            let _ = child.kill();
            let _ = child.wait();
            return Err(e);
        }
        Ok((child, Family(job)))
    }

    /// A thread that learns when the process ends, by a handle of its own.
    pub fn watch(child: &Child, shared: Arc<Shared>) {
        let Ok(process) = child.as_handle().try_clone_to_owned() else { return };
        std::thread::spawn(move || {
            let mut code = 0u32;
            // SAFETY: the handle is this thread's, and `code` is ours.
            let ok = unsafe {
                WaitForSingleObject(process.as_raw_handle(), INFINITE);
                GetExitCodeProcess(process.as_raw_handle(), &mut code)
            };
            if ok != 0 {
                shared.change(|s| s.status = Some(i64::from(code as i32)));
            }
        });
    }

    /// End the process and everything in its job, now.
    pub fn end(child: &mut Child, family: Family) {
        // SAFETY: the job is open until `family` is dropped.
        unsafe {
            TerminateJobObject(family.0.as_raw_handle(), 1);
        }
        let _ = child.wait();
    }
}

#[cfg(not(any(unix, windows)))]
mod ending {
    use super::{Arc, Child, Command, Shared};
    pub struct Family;
    pub fn spawn(command: &mut Command) -> std::io::Result<(Child, Family)> {
        Ok((command.spawn()?, Family))
    }
    pub fn watch(_child: &Child, _shared: Arc<Shared>) {}
    pub fn end(child: &mut Child, _: Family) {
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
        while let Ok(Answer::Text(b)) = call(stream, vec![text(name), Arg::Int(5000)]) {
            all += &b;
        }
        all
    }
    fn io(m: &str) -> Outcome {
        Ok(Answer::Soft("IO", m.into()))
    }

    #[test]
    fn a_conversation_goes_both_ways() {
        sh("t1", "while read x; do echo \"<$x>\"; done; echo end >&2; exit 3");
        assert_eq!(call("read", vec![text("t1"), Arg::Int(0)]), Ok(Answer::Text(String::new())));
        call("write", vec![text("t1"), text("uno\n")]).unwrap();
        assert_eq!(call("read", vec![text("t1"), Arg::Int(5000)]), Ok(Answer::Text("<uno>\n".into())));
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
        let Ok(Answer::Text(pid)) = call("read", vec![text("t3"), Arg::Int(5000)]) else { panic!("no pid") };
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
            Ok(Answer::Soft("IO", m)) if m.starts_with("cannot start 'no-such-program-zy': ")
        ));
        sh("t4", "kill -TERM $$");
        assert_eq!(call("wait", vec![text("t4"), Arg::Int(5000)]), Ok(Answer::Int(128 + 15)));
        assert_eq!(
            call("start", vec![text("t4"), text("sh"), Arg::Texts(vec![])]),
            io("process 't4' has ended and its name is still taken: proc::stop frees it")
        );
        call("stop", vec![text("t4")]).unwrap();
        assert!(matches!(call("read", vec![text("t4"), Arg::Int(-1)]), Err(Hard(_))));
        assert!(matches!(call("write", vec![text("t4"), text("€")]), Err(Hard(_))));
    }
}
