//! `std/proc`: what a program started ends with it (P-7 of
//! `zymbol-design/PROCESSES.md`), however the program ends — its last line, an
//! error nobody caught, `--timeout`, a signal. The consequence is asserted: a
//! process two levels down would write MARCA, and MARCA must not appear.
//!
//! The same questions on Unix and on Windows. There the processes are `cmd` and
//! two command files, which every Windows has.

use std::fs;
use std::path::Path;
use std::process::{Child, Command, Output, Stdio};
use std::time::{Duration, Instant};

/// Starts a process that starts another, which writes MARCA after two seconds;
/// the first one says it is ready and waits.
#[cfg(unix)]
const START: &str = r#"<# std/proc => p
p::start("a", "sh", ["-c", "(sleep 2; touch MARCA) & echo ready; wait"])
>> p::read("a", 10000) ¶
"#;
#[cfg(windows)]
const START: &str = r#"<# std/proc => p
p::start("a", "cmd", ["/d", "/c", "waits.cmd"])
>> p::read("a", 10000) ¶
"#;

/// The same, and the first one ends at once with status 5.
#[cfg(unix)]
const START_AND_LEAVE: &str = r#"<# std/proc => p
p::start("a", "sh", ["-c", "(sleep 2; touch MARCA) & echo ready; exit 5"])
>> p::read("a", 10000) ¶
>> "status " p::wait("a", 10000) ¶
"#;
#[cfg(windows)]
const START_AND_LEAVE: &str = r#"<# std/proc => p
p::start("a", "cmd", ["/d", "/c", "leaves.cmd"])
>> p::read("a", 10000) ¶
>> "status " p::wait("a", 10000) ¶
"#;

#[cfg(windows)]
fn command_files(dir: &Path) {
    let file = |name: &str, lines: &[&str]| fs::write(dir.join(name), lines.join("\r\n") + "\r\n").unwrap();
    // `ping` is the wait: `timeout` refuses an input that is not a console.
    file("marks.cmd", &["@ping -n 3 127.0.0.1 >nul", "@type nul >MARCA"]);
    file("waits.cmd", &["@start /b cmd /d /c marks.cmd", "@echo ready", "@ping -n 60 127.0.0.1 >nul"]);
    file("leaves.cmd", &["@start /b cmd /d /c marks.cmd", "@echo ready", "@exit 5"]);
}

fn command(dir: &Path, engine: &str, flags: &[&str], src: &str) -> Command {
    fs::write(dir.join("p.zy"), src).unwrap();
    #[cfg(windows)]
    command_files(dir);
    let mut c = Command::new(env!("CARGO_BIN_EXE_zymbol"));
    c.current_dir(dir).arg("run").arg(engine).args(flags).arg("p.zy");
    c.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
    // Ctrl+Break goes to a group: ours must not be in it.
    #[cfg(windows)]
    std::os::windows::process::CommandExt::creation_flags(&mut c, 0x200);
    c
}

/// What ends the program from outside.
#[derive(Clone, Copy)]
enum Outside {
    #[cfg(unix)]
    Signal(&'static str),
    /// Ctrl+Break, which reaches every process of the console's group.
    #[cfg(windows)]
    Break,
    /// The task manager's "End task": the program does nothing more.
    #[cfg(windows)]
    Terminate,
}

#[cfg(unix)]
fn send(what: Outside, child: &mut Child) {
    let Outside::Signal(signal) = what;
    let sent = Command::new("sh").args(["-c", &format!("kill -s {signal} {}", child.id())]).status();
    assert!(sent.unwrap().success());
}

#[cfg(windows)]
fn send(what: Outside, child: &mut Child) {
    unsafe extern "system" {
        fn GenerateConsoleCtrlEvent(event: u32, group: u32) -> i32;
    }
    match what {
        // SAFETY: plain integers; 1 is CTRL_BREAK_EVENT.
        Outside::Break => assert_ne!(unsafe { GenerateConsoleCtrlEvent(1, child.id()) }, 0, "no console to send it to"),
        Outside::Terminate => child.kill().unwrap(),
    }
}

/// Runs `src` in both engines at once, checks how it ended with `check`, and that
/// nothing it started was left.
fn nothing_is_left(flags: &[&str], src: &str, outside: Option<Outside>, check: fn(&Output)) {
    let mut runs: Vec<_> = ["--vm", "--tw"]
        .iter()
        .map(|engine| {
            let d = tempfile::tempdir().unwrap();
            let child = command(d.path(), engine, flags, src).spawn().unwrap();
            (engine, d, child)
        })
        .collect();
    if let Some(what) = outside {
        std::thread::sleep(Duration::from_millis(1000));
        for (_, _, child) in &mut runs {
            send(what, child);
        }
    }
    let start = Instant::now();
    let mut dirs = Vec::new();
    for (engine, d, child) in runs {
        let out = child.wait_with_output().unwrap();
        assert_eq!(String::from_utf8_lossy(&out.stdout).lines().next(), Some("ready"), "{engine}: {out:?}");
        check(&out);
        dirs.push((engine, d));
    }
    assert!(start.elapsed() < Duration::from_secs(8), "the program waited for what it started");
    std::thread::sleep(Duration::from_millis(2500));
    for (engine, d) in dirs {
        assert!(!d.path().join("MARCA").exists(), "{engine}: a process outlived the program");
    }
}

#[test]
fn at_its_last_line() {
    nothing_is_left(&[], START, None, |o| assert_eq!(o.status.code(), Some(0), "{o:?}"));
}

#[test]
fn at_an_error_nobody_caught() {
    let src = format!("{START}x = [1]\n>> x[5] ¶\n");
    nothing_is_left(&[], &src, None, |o| assert_eq!(o.status.code(), Some(1), "{o:?}"));
}

#[test]
fn at_the_time_limit() {
    let src = format!("{START}@ {{ p::wait(\"a\", 100) }}\n");
    nothing_is_left(&["--timeout", "1"], &src, None, |o| assert_eq!(o.status.code(), Some(124), "{o:?}"));
}

/// What a process started belongs to it after it has ended too: at the end of
/// the program, and at `stop` while the program goes on.
#[test]
fn though_the_process_itself_has_ended() {
    let said = |o: &Output| {
        assert_eq!(o.status.code(), Some(0), "{o:?}");
        let out = String::from_utf8_lossy(&o.stdout).to_string();
        assert_eq!(out.lines().rfind(|l| !l.trim().is_empty()), Some("status 5"), "{o:?}");
    };
    nothing_is_left(&[], START_AND_LEAVE, None, said);
    nothing_is_left(&[], &format!("{START_AND_LEAVE}p::stop(\"a\")\n@~ 3000\n"), None, said);
}

#[cfg(unix)]
#[test]
fn at_a_signal_and_the_signal_still_ends_it() {
    use std::os::unix::process::ExitStatusExt;
    let src = format!("{START}p::wait(\"a\", 60000)\n");
    nothing_is_left(&[], &src, Some(Outside::Signal("TERM")), |o| assert_eq!(o.status.signal(), Some(15), "{o:?}"));
    nothing_is_left(&[], &src, Some(Outside::Signal("INT")), |o| assert_eq!(o.status.signal(), Some(2), "{o:?}"));
}

#[cfg(windows)]
#[test]
fn at_ctrl_break_and_at_the_task_manager() {
    let src = format!("{START}p::wait(\"a\", 60000)\n");
    // 0xC000013A: STATUS_CONTROL_C_EXIT
    nothing_is_left(&[], &src, Some(Outside::Break), |o| {
        assert_eq!(o.status.code(), Some(0xC000_013A_u32 as i32), "{o:?}")
    });
    nothing_is_left(&[], &src, Some(Outside::Terminate), |o| assert_eq!(o.status.code(), Some(1), "{o:?}"));
}

/// Windows says "still running" with 259, which is also a status like any other.
#[cfg(windows)]
#[test]
fn every_status_is_told() {
    let src = "<# std/proc => p\n@ s:[\"0\", \"3\", \"259\", \"-1\"] {\n    \
               p::start(\"a\", \"cmd\", [\"/d\", \"/c\", \"exit\", s])\n    \
               >> p::wait(\"a\", 5000) \" \"\n    p::stop(\"a\")\n}\n";
    for engine in ["--vm", "--tw"] {
        let d = tempfile::tempdir().unwrap();
        let out = command(d.path(), engine, &[], src).output().unwrap();
        assert_eq!(String::from_utf8_lossy(&out.stdout), "0 3 259 -1 ", "{engine}: {out:?}");
    }
}

#[test]
fn a_program_that_denies_the_shell_does_not_start_one() {
    let d = tempfile::tempdir().unwrap();
    let out = command(d.path(), "--vm", &["--deny", "shell"], START).output().unwrap();
    assert_eq!(out.status.code(), Some(1));
    assert!(out.stdout.is_empty(), "it ran: {out:?}");
    let said = String::from_utf8_lossy(&out.stderr).to_string();
    assert!(said.contains("--deny shell refuses this program") && said.contains("<# std/proc"), "{said}");
}
