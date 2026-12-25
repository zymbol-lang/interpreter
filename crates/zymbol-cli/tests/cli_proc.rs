//! `std/proc`: what a program started ends with it (P-7 of
//! `zymbol-design/PROCESSES.md`), however the program ends — its last line, an
//! error nobody caught, `--timeout`, a signal. The consequence is asserted: a
//! process two levels down would write MARCA, and MARCA must not appear.
#![cfg(unix)]

use std::fs;
use std::path::Path;
use std::process::{Command, Output, Stdio};
use std::time::{Duration, Instant};

const START: &str = "<# std/proc => p\n\
    p::start(\"a\", \"sh\", [\"-c\", \"(sleep 2; touch MARCA) & echo ready; wait\"])\n\
    >> p::read(\"a\", 10000) ¶\n";

fn command(dir: &Path, engine: &str, flags: &[&str], rest: &str) -> Command {
    fs::write(dir.join("p.zy"), format!("{START}{rest}")).unwrap();
    let mut c = Command::new(env!("CARGO_BIN_EXE_zymbol"));
    c.current_dir(dir).arg("run").arg(engine).args(flags).arg("p.zy");
    c.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
    c
}

/// Runs `rest` after the start in both engines at once, checks how it ended with
/// `check`, and that nothing it started was left.
fn nothing_is_left(flags: &[&str], rest: &str, signal: Option<&str>, check: fn(&Output)) {
    let runs: Vec<_> = ["--vm", "--tw"]
        .iter()
        .map(|engine| {
            let d = tempfile::tempdir().unwrap();
            let child = command(d.path(), engine, flags, rest).spawn().unwrap();
            (engine, d, child)
        })
        .collect();
    if let Some(signal) = signal {
        std::thread::sleep(Duration::from_millis(1000));
        for (_, _, child) in &runs {
            let sent = Command::new("sh").args(["-c", &format!("kill -s {signal} {}", child.id())]).status();
            assert!(sent.unwrap().success());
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
    nothing_is_left(&[], "", None, |o| assert_eq!(o.status.code(), Some(0), "{o:?}"));
}

#[test]
fn at_an_error_nobody_caught() {
    nothing_is_left(&[], "x = [1]\n>> x[5] ¶\n", None, |o| assert_eq!(o.status.code(), Some(1), "{o:?}"));
}

#[test]
fn at_the_time_limit() {
    nothing_is_left(&["--timeout", "1"], "@ { p::wait(\"a\", 100) }\n", None, |o| {
        assert_eq!(o.status.code(), Some(124), "{o:?}")
    });
}

#[test]
fn at_a_signal_and_the_signal_still_ends_it() {
    use std::os::unix::process::ExitStatusExt;
    nothing_is_left(&[], "p::wait(\"a\", 60000)\n", Some("TERM"), |o| {
        assert_eq!(o.status.signal(), Some(15), "{o:?}")
    });
    nothing_is_left(&[], "p::wait(\"a\", 60000)\n", Some("INT"), |o| assert_eq!(o.status.signal(), Some(2), "{o:?}"));
}

#[test]
fn a_program_that_denies_the_shell_does_not_start_one() {
    let d = tempfile::tempdir().unwrap();
    let out = command(d.path(), "--vm", &["--deny", "shell"], "").output().unwrap();
    assert_eq!(out.status.code(), Some(1));
    assert!(out.stdout.is_empty(), "it ran: {out:?}");
    let said = String::from_utf8_lossy(&out.stderr).to_string();
    assert!(said.contains("--deny shell refuses this program") && said.contains("<# std/proc"), "{said}");
}
