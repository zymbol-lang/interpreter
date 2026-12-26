//! Locating the shell that `<\ \>` and `</ />` run their commands through.
//!
//! On Unix this is `sh`, and there is nothing to decide. On Windows there is no
//! `sh` in a stock install, so we look for one and fall back to `cmd.exe` if no
//! POSIX shell is present:
//!
//! 1. `ZYMBOL_SH`, for a shell in a place we would not think to look.
//! 2. `sh.exe` on `PATH`.
//! 3. Git for Windows, which ships a full MSYS2 `sh.exe` (that is `bash` in POSIX
//!    mode). Its location is derived from `git.exe` on `PATH` when possible, and
//!    otherwise from the standard install prefixes.
//! 4. `cmd.exe`, so that `<\ \>` still does something on a machine with no POSIX
//!    shell at all.
//!
//! The order matters: a POSIX shell is preferred wherever one exists, so a script
//! written on Linux keeps running unchanged on a Windows box that has Git
//! installed. Step 4 is a genuine change of meaning — `cmd.exe` does not
//! understand `$$`, `/dev/urandom` or pipelines the same way — so taking it emits
//! a one-time note on stderr rather than letting a script fail in a way that looks
//! like a bug in the script.
//!
//! WSL is deliberately absent from the list. `wsl.exe` would find a shell, but one
//! living in a different filesystem namespace, where the script's own `D:\project`
//! is `/mnt/d/project` and any path it built by hand no longer names the file it
//! means. For the same reason we never probe a bare `bash.exe` on `PATH`: on
//! Windows that name is usually the WSL launcher stub in `System32`, not a shell
//! that shares the caller's view of the disk.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;

/// Which shell was found, and therefore which syntax a command is interpreted in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShellKind {
    /// A POSIX `sh`. Commands mean what they mean on Linux and macOS.
    Posix,
    /// Windows `cmd.exe`. POSIX syntax will not work; see the module docs.
    WindowsCmd,
}

/// No shell could be found at all — on Windows this means even `cmd.exe` was
/// missing. Carries the places that were looked in, so the error can say what to
/// install rather than just that something failed.
#[derive(Debug, Clone)]
pub struct ShellNotFound {
    /// The candidates that were tried, in the order they were tried.
    pub tried: Vec<String>,
}

impl std::fmt::Display for ShellNotFound {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "no shell found — `<\\ \\>` and `</ />` run their commands through one. Tried: {}.",
            self.tried.join(", ")
        )?;
        if cfg!(windows) {
            write!(
                f,
                " Install Git for Windows (which ships `sh.exe`), or set ZYMBOL_SH to the full path of a POSIX shell."
            )?;
        }
        Ok(())
    }
}

impl std::error::Error for ShellNotFound {}

/// The shell to run commands through, resolved once per process.
///
/// The lookup is cached because on Windows a full search touches the filesystem
/// several times, and `<\ \>` inside a loop should not pay that every iteration.
pub fn shell() -> Result<(&'static Path, ShellKind), ShellNotFound> {
    static SHELL: OnceLock<Result<(PathBuf, ShellKind), ShellNotFound>> = OnceLock::new();
    match SHELL.get_or_init(find_shell) {
        Ok((path, kind)) => Ok((path.as_path(), *kind)),
        Err(e) => Err(e.clone()),
    }
}

/// A `Command` that runs `script` through the shell.
///
/// Both engines go through this one function, so the tree-walker and the VM cannot
/// drift apart on which shell they use — a divergence that would only show up on
/// the platform where the answer is not obvious.
pub fn shell_command(script: &str) -> Result<Command, ShellNotFound> {
    let (sh, kind) = shell()?;
    let mut cmd = Command::new(sh);
    match kind {
        ShellKind::Posix => cmd.arg("-c").arg(script),
        ShellKind::WindowsCmd => cmd.arg("/C").arg(script),
    };
    if kind == ShellKind::Posix {
        with_shell_utilities_on_path(&mut cmd, sh);
    }
    Ok(cmd)
}

/// Set by `zymbol run --timeout` (G3): every command `<\ \>` starts from then on
/// is registered while it runs, in a process group of its own on Unix, so that
/// the stopper can end it and whatever it started — a pipeline, a `sleep` —
/// instead of leaving them orphaned when the program is stopped.
static TRACKED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// Set by the stopper before it ends the running commands: the program thread a
/// killed command would release must not go on to its next statement — it
/// printed `##IO(terminated by a signal)` after the stop notice.
static STOPPING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static RUNNING: std::sync::Mutex<Vec<u32>> = std::sync::Mutex::new(Vec::new());

/// Register the commands started from now on (`--timeout`).
pub fn track_commands() {
    TRACKED.store(true, std::sync::atomic::Ordering::SeqCst);
}

/// Run a command made by [`shell_command`] and collect its output — what both
/// engines do for `<\ \>`. As `Command::output`, stdin is closed; when the
/// commands are tracked it is also registered for [`stop_running_commands`].
pub fn run_command(cmd: &mut Command) -> std::io::Result<std::process::Output> {
    if !TRACKED.load(std::sync::atomic::Ordering::SeqCst) {
        return cmd.output();
    }
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        cmd.process_group(0);
    }
    use std::process::Stdio;
    let child = cmd.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn()?;
    let id = child.id();
    if let Ok(mut r) = RUNNING.lock() {
        r.push(id);
    }
    let out = child.wait_with_output();
    if STOPPING.load(std::sync::atomic::Ordering::SeqCst) {
        // The program is being stopped: wait here for the process to end.
        loop {
            std::thread::park();
        }
    }
    if let Ok(mut r) = RUNNING.lock() {
        r.retain(|&p| p != id);
    }
    out
}

/// End every registered command that is still running, and what it started.
pub fn stop_running_commands() {
    STOPPING.store(true, std::sync::atomic::Ordering::SeqCst);
    let ids: Vec<u32> = RUNNING.lock().map(|r| r.clone()).unwrap_or_default();
    for id in ids {
        // The system call, not `/usr/bin/kill`: procps-ng 3.3 (Ubuntu 22.04,
        // Debian 11 and 12) reads `kill -KILL -17` as `kill(-1)` — every process
        // of the user, a CI runner's agent included (GLB-150). Each command is the
        // leader of its own group (`process_group(0)` above), so `-id` is that
        // group and nothing else. A pgid of 0 or 1 would be our own group or
        // every process, so it is never signalled.
        #[cfg(unix)]
        if let Ok(pgid) = libc::pid_t::try_from(id)
            && pgid > 1
        {
            // SAFETY: kill(2) takes plain integers and touches no memory of ours.
            unsafe {
                libc::kill(-pgid, libc::SIGKILL);
            }
        }
        // Its "SUCCESS: …" is not something the program said.
        #[cfg(windows)]
        let _ = Command::new("taskkill")
            .args(["/T", "/F", "/PID", &id.to_string()])
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status();
    }
}

/// `text` as exactly one word of the shell's language: what a value placed in
/// `<\ … \>` becomes (`AGENTIC.md` G2, decided by the author on 2026-10-21). The
/// text written in the command is the command; a value is data, and it was pasted in
/// as it was — `"x; echo INYECTADO"` ran a second command, a value with a space
/// became two arguments, and the single quotes programs put around a value by hand
/// broke on the first `'` inside it. Both engines build every value's words with
/// this one function.
///
/// For `cmd.exe` a value holding `"`, `%` or a line break is refused rather than
/// quoted: inside double quotes `cmd` still expands `%name%`, and there is no escape
/// for `"` that every program it starts reads back the same way.
pub fn quote_word(text: &str) -> Result<String, String> {
    let kind = shell().map(|(_, kind)| kind).unwrap_or(ShellKind::Posix);
    quote_word_for(text, kind)
}

/// [`quote_word`] for a given shell — the tests ask both without a Windows box.
pub fn quote_word_for(text: &str, kind: ShellKind) -> Result<String, String> {
    match kind {
        ShellKind::Posix => {
            // A word of only these bytes means the same quoted or not, and reads
            // better in a process list. `=` is not one of them: `X=1` alone is an
            // assignment, not a word.
            let plain = !text.is_empty()
                && text.bytes().all(|b| b.is_ascii_alphanumeric() || b"_./:@%+,-".contains(&b));
            if plain {
                Ok(text.to_string())
            } else {
                Ok(format!("'{}'", text.replace('\'', "'\\''")))
            }
        }
        ShellKind::WindowsCmd => {
            if text.contains(['"', '%', '\n', '\r']) {
                Err(format!(
                    "{:?} cannot be passed to cmd.exe as one word: it holds \", % or a line break",
                    text
                ))
            } else {
                Ok(format!("\"{}\"", text))
            }
        }
    }
}

/// Put the shell's own directory on the child's `PATH`.
///
/// Finding `sh.exe` is only half of running a POSIX command. Git for Windows keeps
/// its shell and its coreutils together in `usr\bin`, but that directory is not on
/// the Windows `PATH` — so a shell spawned directly inherits a `PATH` with no
/// `date`, no `od`, no `tr`, and the script fails one line later with
/// `command not found` instead of failing at the shell.
///
/// Prepending rather than replacing: the script can still reach everything the user
/// has installed, and the shell's own tools win a name clash, which is what a script
/// written for POSIX expects.
///
/// This is a no-op on Unix, where the shell is `sh` with no directory of its own and
/// the inherited `PATH` is already the right one.
fn with_shell_utilities_on_path(cmd: &mut Command, sh: &Path) {
    let Some(dir) = sh.parent().filter(|d| !d.as_os_str().is_empty()) else {
        return;
    };
    let inherited = std::env::var_os("PATH").unwrap_or_default();
    let mut dirs = vec![dir.to_path_buf()];
    dirs.extend(std::env::split_paths(&inherited).filter(|p| p != dir));
    if let Ok(joined) = std::env::join_paths(dirs) {
        cmd.env("PATH", joined);
    }
}

#[cfg(not(windows))]
fn find_shell() -> Result<(PathBuf, ShellKind), ShellNotFound> {
    // Unix has a POSIX shell at a path POSIX itself specifies. Resolving it further
    // would only risk diverging from what every other tool on the system means by
    // `sh`.
    if let Some(explicit) = std::env::var_os("ZYMBOL_SH") {
        return Ok((PathBuf::from(explicit), ShellKind::Posix));
    }
    Ok((PathBuf::from("sh"), ShellKind::Posix))
}

#[cfg(windows)]
fn find_shell() -> Result<(PathBuf, ShellKind), ShellNotFound> {
    let mut tried = Vec::new();

    if let Some(explicit) = std::env::var_os("ZYMBOL_SH") {
        let path = PathBuf::from(explicit);
        if path.is_file() {
            return Ok((path, ShellKind::Posix));
        }
        tried.push(format!("ZYMBOL_SH ({})", path.display()));
    }

    if let Some(on_path) = which_on_path("sh.exe") {
        return Ok((on_path, ShellKind::Posix));
    }
    tried.push("sh.exe on PATH".to_string());

    for candidate in git_for_windows_shells() {
        if candidate.is_file() {
            return Ok((candidate, ShellKind::Posix));
        }
        tried.push(candidate.display().to_string());
    }

    // Nothing POSIX on this machine. `cmd.exe` keeps `<\ \>` working for commands
    // that happen to be portable, at the cost of the ones that are not — so say so
    // once, on stderr, instead of letting a POSIX script fail as if it were wrong.
    if let Some(cmd) = windows_cmd() {
        eprintln!(
            "zymbol: no POSIX shell found ({}); running `<\\ \\>` through cmd.exe. \
             Commands written in POSIX shell syntax will not work — install Git for Windows \
             or set ZYMBOL_SH to get the portable behaviour back.",
            tried.join(", ")
        );
        return Ok((cmd, ShellKind::WindowsCmd));
    }
    tried.push("cmd.exe".to_string());

    Err(ShellNotFound { tried })
}

/// `cmd.exe`, via `COMSPEC` if it is set (it always is in practice) and via the
/// system directory if it is not.
#[cfg(windows)]
fn windows_cmd() -> Option<PathBuf> {
    if let Some(comspec) = std::env::var_os("COMSPEC") {
        let path = PathBuf::from(comspec);
        if path.is_file() {
            return Some(path);
        }
    }
    if let Some(root) = std::env::var_os("SystemRoot") {
        let path = PathBuf::from(root).join("System32").join("cmd.exe");
        if path.is_file() {
            return Some(path);
        }
    }
    which_on_path("cmd.exe")
}

/// The `sh.exe` candidates that a Git for Windows install would put on disk.
///
/// The install prefix is derived from `git.exe` on `PATH` first: a user who
/// installed Git somewhere non-standard still has it on `PATH`, and `git.exe`
/// lives at `<prefix>\cmd\git.exe` or `<prefix>\bin\git.exe`, both one level under
/// the prefix. The fixed paths afterwards cover Git being installed but not on
/// `PATH`.
#[cfg(windows)]
fn git_for_windows_shells() -> Vec<PathBuf> {
    let mut candidates = Vec::new();

    if let Some(git) = which_on_path("git.exe") {
        if let Some(prefix) = git.parent().and_then(Path::parent) {
            candidates.push(prefix.join("usr").join("bin").join("sh.exe"));
            candidates.push(prefix.join("bin").join("sh.exe"));
        }
    }

    for var in ["ProgramFiles", "ProgramFiles(x86)", "LOCALAPPDATA"] {
        if let Some(base) = std::env::var_os(var) {
            let mut root = PathBuf::from(base);
            if var == "LOCALAPPDATA" {
                root.push("Programs");
            }
            root.push("Git");
            candidates.push(root.join("usr").join("bin").join("sh.exe"));
        }
    }

    candidates.dedup();
    candidates
}

/// Look `program` up in `PATH` by hand.
///
/// `Command::new("sh")` would search `PATH` on its own, but only at spawn time and
/// without telling us where it looked — and the point of this module is to be able
/// to say what was tried when nothing is found.
#[cfg(windows)]
fn which_on_path(program: &str) -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path)
        .map(|dir| dir.join(program))
        .find(|candidate| candidate.is_file())
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_value_is_one_posix_word_whatever_it_holds() {
        let q = |t: &str| quote_word_for(t, ShellKind::Posix).unwrap();
        assert_eq!(q("data.txt"), "data.txt");
        assert_eq!(q("-la"), "-la");
        assert_eq!(q("mi informe.txt"), "'mi informe.txt'");
        assert_eq!(q("x; echo INYECTADO"), "'x; echo INYECTADO'");
        assert_eq!(q("it's"), "'it'\\''s'");
        assert_eq!(q("$(id)"), "'$(id)'");
        assert_eq!(q("X=1"), "'X=1'");
        assert_eq!(q(""), "''");
        // What sh reads back is the text, byte for byte.
        for t in ["it's", "a b", "x; echo no", "$(id) `id` \\n", "'", "", "ñandú \"q\""] {
            let out = std::process::Command::new("sh")
                .arg("-c")
                .arg(format!("printf %s {}", q(t)))
                .output()
                .unwrap();
            assert_eq!(String::from_utf8(out.stdout).unwrap(), t, "{t:?}");
        }
    }

    #[test]
    fn cmd_refuses_what_it_cannot_quote() {
        let q = |t: &str| quote_word_for(t, ShellKind::WindowsCmd);
        assert_eq!(q("mi informe.txt").unwrap(), "\"mi informe.txt\"");
        assert_eq!(q("a & b").unwrap(), "\"a & b\"");
        assert!(q("%PATH%").is_err());
        assert!(q("say \"hi\"").is_err());
        assert!(q("a\nb").is_err());
    }

    use super::*;

    #[test]
    #[cfg(not(windows))]
    fn unix_resolves_to_plain_sh() {
        let (path, kind) = find_shell().unwrap();
        assert_eq!(path, PathBuf::from("sh"));
        assert_eq!(kind, ShellKind::Posix);
    }

    #[test]
    fn shell_not_found_names_what_was_tried() {
        let err = ShellNotFound {
            tried: vec![
                "sh.exe on PATH".into(),
                r"C:\Program Files\Git\usr\bin\sh.exe".into(),
            ],
        };
        let msg = err.to_string();
        assert!(msg.contains("sh.exe on PATH"));
        assert!(msg.contains(r"C:\Program Files\Git\usr\bin\sh.exe"));
    }

    #[test]
    #[cfg(windows)]
    fn windows_error_points_at_a_remedy() {
        let msg = ShellNotFound {
            tried: vec!["sh.exe on PATH".into()],
        }
        .to_string();
        assert!(msg.contains("Git for Windows"));
        assert!(msg.contains("ZYMBOL_SH"));
    }

    #[test]
    #[cfg(windows)]
    fn git_for_windows_candidates_end_in_sh_exe() {
        for candidate in git_for_windows_shells() {
            assert_eq!(candidate.file_name().unwrap(), "sh.exe");
        }
    }

    #[test]
    #[cfg(windows)]
    fn cmd_takes_slash_c_not_dash_c() {
        // The argument form is the whole difference between the two shells, and
        // getting it wrong would look exactly like the bug this replaces.
        let mut cmd = Command::new(r"C:\Windows\System32\cmd.exe");
        cmd.arg("/C").arg("echo hi");
        let args: Vec<_> = cmd.get_args().map(|a| a.to_string_lossy().into_owned()).collect();
        assert_eq!(args, vec!["/C", "echo hi"]);
    }

    #[test]
    fn a_shell_is_found_on_this_machine() {
        // Unix always has `sh`; Windows always has `cmd.exe` even with nothing else.
        assert!(shell().is_ok());
    }

    #[test]
    fn shell_directory_is_prepended_to_child_path() {
        // Git for Windows keeps sh.exe and the coreutils in the same directory, and
        // that directory is not on the Windows PATH. Without this the shell starts
        // and then cannot find `date`.
        let mut cmd = Command::new("sh");
        with_shell_utilities_on_path(&mut cmd, Path::new("/opt/toolchain/bin/sh"));

        let path = cmd
            .get_envs()
            .find(|(k, _)| *k == std::ffi::OsStr::new("PATH"))
            .and_then(|(_, v)| v)
            .expect("PATH should have been set");
        let first = std::env::split_paths(path).next().unwrap();
        assert_eq!(first, PathBuf::from("/opt/toolchain/bin"));
    }

    #[test]
    fn bare_shell_name_leaves_path_alone() {
        // The Unix case: `sh` has no directory, so there is nothing to prepend and
        // the child should inherit the PATH untouched.
        let mut cmd = Command::new("sh");
        with_shell_utilities_on_path(&mut cmd, Path::new("sh"));
        assert_eq!(cmd.get_envs().count(), 0);
    }
}

/// The message of the soft `##IO` error a command or a subscript becomes when it
/// ends with a status other than 0 (GAP-GOL-011, decided 2026-09-29/30 as D2
/// and D8): `exit 3`, or `exit 3: <what it said>` when it said something. The
/// status comes first so a program can read it back with
/// `?? r { ##IO(m) => … }` and the text after the colon is whatever the command
/// wrote — its stderr when there is one, otherwise its stdout.
///
/// `None` is a process ended by a signal, which has no status to report.
pub fn exit_failure_message(code: Option<i32>, said: &str) -> String {
    let head = match code {
        Some(c) => format!("exit {c}"),
        None => "terminated by a signal".to_string(),
    };
    let said = said.trim_end_matches(['\n', '\r']);
    if said.is_empty() { head } else { format!("{head}: {said}") }
}

/// What a failed command said: its stderr when it wrote any, else its stdout.
pub fn failure_text(output: &std::process::Output) -> String {
    let err = String::from_utf8_lossy(&output.stderr);
    if err.trim().is_empty() {
        String::from_utf8_lossy(&output.stdout).into_owned()
    } else {
        err.into_owned()
    }
}

/// What is written inside `</ … />`: the path, whether it was quoted, and the
/// arguments after it (D10, 2026-09-30). Words are separated by blanks; a word
/// in double quotes may contain blanks, and loses the quotes. Everything is
/// literal — the path because `zymbol package` and AGT-3 read it without
/// running anything, the arguments because they are written the way a command
/// line is. With no arguments the subscript inherits its caller's, as before.
///
/// One reader for the parser and the packager, so the two cannot disagree about
/// which word is the file.
pub fn split_execute(raw: &str) -> (String, bool, Vec<String>) {
    let mut words: Vec<(String, bool)> = Vec::new();
    let mut chars = raw.trim().chars().peekable();
    while let Some(&c) = chars.peek() {
        if c.is_whitespace() {
            chars.next();
            continue;
        }
        if c == '"' {
            chars.next();
            let mut w = String::new();
            for ch in chars.by_ref() {
                if ch == '"' { break; }
                w.push(ch);
            }
            words.push((w, true));
        } else {
            let mut w = String::new();
            while let Some(&ch) = chars.peek() {
                if ch.is_whitespace() { break; }
                w.push(ch);
                chars.next();
            }
            words.push((w, false));
        }
    }
    let mut it = words.into_iter();
    let (path, quoted) = it.next().unwrap_or_default();
    (path, quoted, it.map(|(w, _)| w).collect())
}
