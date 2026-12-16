//! Command-line interface for Zymbol-Lang Compiler
//!
//! Supports interpreter (debug) and native compilation (release)

mod memory_config;

use anyhow::{Context, Result};
use clap::{Parser, Subcommand};
use std::fs;
use std::path::{Path, PathBuf};
use zymbol_compiler::Compiler;
use zymbol_error::{Diagnostic, DiagnosticBag};
use zymbol_formatter::{format_with_config, FormatterConfig};
use zymbol_interpreter::Interpreter;
use zymbol_lexer::Lexer;
use zymbol_parser::Parser as ZParser;
#[cfg(feature = "repl")]
use zymbol_repl::Repl;
use zymbol_semantic::{VariableAnalyzer, TypeChecker, ControlFlowGraph, DefUseAnalyzer, AmbiguityReason, ModuleAnalyzer};
use zymbol_span::SourceMap;
use zymbol_standalone::StandaloneBuilder;
use zymbol_vm::VM;
use zymbol_package::{
    compute_closure, effects_of, open_zyp, parse_effects, write_zyp, Effect, EffectReport, EngineMode,
    Manifest, PackageError, PackageMeta, ScriptEntry,
};

// `--version` prints the release's public stage after the version: "(alpha)".
// A label, never part of the semver version (decision D-01, v0.0.12): with
// `0.0.12-alpha` as the crate version every existing `.zyp` would stop running,
// because a pre-release only satisfies a requirement that names the same
// `0.0.12-…` — `engine = ">=0.0.11"` evaluates to false. Scripts that read
// `--version` look for the version as a substring, so the suffix is safe.
#[derive(Parser)]
#[command(name = "zymbol")]
#[command(about = "Zymbol-Lang compiler and interpreter", long_about = None)]
#[command(version = concat!(env!("CARGO_PKG_VERSION"), " (alpha)"))]
struct Cli {
    #[command(subcommand)]
    command: Commands,
}

#[derive(Subcommand)]
enum Commands {
    /// Run a Zymbol program — a .zy file directly, or a .zyp package — on the register VM
    Run {
        /// Path to the .zy file, or a .zyp package, to run
        file: PathBuf,

        /// Execute using the register VM. It is the default engine since v0.0.11, so for
        /// a plain .zy file the flag changes nothing and is kept because scripts written
        /// before then spell it. For a .zyp package it overrides a manifest that says
        /// `mode = "tw"`.
        #[arg(long, help = "Execute using the register VM (the default)")]
        vm: bool,

        /// Execute using the tree-walking interpreter instead of the register VM. For a
        /// .zyp package it overrides the manifest's `mode` as well.
        #[arg(long, conflicts_with = "vm", help = "Execute using the tree-walking interpreter")]
        tw: bool,

        /// Which [[script]] of a .zyp package to run (default: the one marked
        /// `default = true`, or the only one if there's just one). Ignored for a plain .zy
        /// file.
        #[arg(long)]
        script: Option<String>,

        /// Keep a .zyp's extraction directory instead of deleting it on exit, and print its
        /// path — useful for debugging a package. Ignored for a plain .zy file.
        #[arg(long)]
        keep_temp: bool,

        /// Run a full-screen program with no terminal: `>>|` draws on a virtual
        /// screen of 24×80, `<<|` reads its keys from FILE (one per line: a
        /// character, SPACE, ENTER, ESC, TAB, BACKSPACE, UP/DOWN/LEFT/RIGHT,
        /// CTRL+X, or WAIT n), and each block's last frame is printed as text.
        #[arg(long, value_name = "FILE")]
        keys: Option<PathBuf>,

        /// After the program ends, print what it cost on stderr, in units that
        /// do not depend on the machine: `count  steps=…  calls=…  allocs=…
        /// bytes=…  copied=…`. Steps and calls are the engine's own work and
        /// differ between `--vm` and the tree-walker; allocs and bytes are the
        /// whole run, reading and compiling the program included; copied is the
        /// elements duplicated because a collection being written was shared.
        #[arg(long)]
        count: bool,

        /// Refuse the program, before any of it runs, if anything it can reach uses one of
        /// these effects: io, net, db, time, random, mem (the `std/` modules), shell (`<\ \>`),
        /// sub (`</ />`), stdin (`<<`, `<<|`) and argv (`><`). Comma-separated, or the flag
        /// repeated. Every file the entry imports or runs is read first, so an effect hidden
        /// in a module or a sub-script is refused too; a file that cannot be read is refused,
        /// since nothing can say what it would do. See `zymbol check --effects`.
        #[arg(long, value_name = "EFFECTS")]
        deny: Vec<String>,

        /// Stop the program after this many seconds of wall-clock time — a loop, a
        /// recursion, a wait or a blocked command alike — with exit status 124, as
        /// coreutils' `timeout` does. Commands `<\ \>` started and still running are
        /// ended with it. The program cannot catch it: the limit belongs to whoever
        /// runs it. Without it nothing is limited.
        #[arg(long, value_name = "SECONDS")]
        timeout: Option<f64>,

        /// No more memory than this for the program — a number of bytes, or one
        /// with KiB, MiB, GiB or TiB. Near it the program meets a `##Memory`
        /// error that `!?` catches; it is never let past it. Without it, the
        /// limit is what the system can still give, less a reserve (by default
        /// the larger of 256 MiB and 10 % of the RAM). An administrator's
        /// /etc/zymbol/zymbol.toml (%ProgramData%\Zymbol\zymbol.toml) can
        /// only be tightened by this flag, the user's file or ZYMBOL_MEMORY_*.
        #[arg(long, value_name = "SIZE")]
        max_memory: Option<String>,

        /// Arguments to pass to the script
        #[arg(trailing_var_arg = true, allow_hyphen_values = true)]
        args: Vec<String>,
    },

    /// Build/compile a Zymbol program to standalone executable
    Build {
        /// Path to the .z file to compile
        file: PathBuf,

        /// Output file path
        #[arg(short, long)]
        output: Option<PathBuf>,

        /// Build in release mode (optimized)
        #[arg(short, long)]
        release: bool,
    },

    /// Package Zymbol source into a portable .zyp archive (source, not a compiled binary —
    /// see `build` for that). `path` is a directory containing zyp.toml, or a manifest file
    /// directly.
    Package {
        /// Directory containing zyp.toml, or the manifest file itself
        #[arg(default_value = ".")]
        path: PathBuf,

        /// Output .zyp path (default: <name>-<version>.zyp in the current directory)
        #[arg(short, long)]
        output: Option<PathBuf>,

        /// Entry script(s), relative to `path` — used to synthesize a manifest when `path`
        /// has no zyp.toml. Repeatable; the first one becomes the default script.
        #[arg(long = "script")]
        scripts: Vec<String>,

        /// Package name when synthesizing a manifest (default: path's directory name)
        #[arg(long)]
        name: Option<String>,

        /// Package version when synthesizing a manifest (default: "0.1.0")
        #[arg(long)]
        version: Option<String>,

        /// Print the closure and warnings without writing the archive
        #[arg(long)]
        dry_run: bool,
    },

    /// Check a Zymbol program for errors without running
    Check {
        /// Path to the .z file to check
        file: PathBuf,

        /// Also list the program's effect surface: every use of io, net, db, time, random, mem,
        /// shell, sub, stdin and argv in every file it can reach, with file and line —
        /// what `zymbol run --deny` decides on.
        #[arg(long)]
        effects: bool,
    },

    /// Format Zymbol source code
    Fmt {
        /// Path to the .zy file to format (use "-" for stdin)
        file: PathBuf,

        /// Write the formatted result back to the file
        #[arg(short, long)]
        write: bool,

        /// Check if the file is already formatted (exit with error if not)
        #[arg(short, long)]
        check: bool,

        /// Number of spaces for indentation (default: 4)
        #[arg(long, default_value = "4")]
        indent: usize,
    },

    /// Start interactive REPL
    Repl,

    /// Start the Language Server Protocol server (reads from stdin, writes to stdout)
    Lsp {
        /// Use stdio transport — accepted for LSP client compatibility (this is always the mode)
        #[arg(long, hide = true)]
        stdio: bool,
    },
}

/// Set by `zymbol run --count`.
static COUNT: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// The allocator underneath the counter: the system's, except in the static
/// musl binary, where it is mimalloc. musl's malloc is slow at what an
/// interpreter does most — growing and freeing blocks of every size — and it
/// made `s = s "x"` 2.1 times slower than glibc's, interpolation 1.5 (GLB-134).
#[cfg(target_env = "musl")]
static INNER: mimalloc::MiMalloc = mimalloc::MiMalloc;
#[cfg(not(target_env = "musl"))]
static INNER: std::alloc::System = std::alloc::System;

/// mimalloc as it comes keeps memory: it commits a whole arena up front and
/// gives freed pages back a second later, and a program that grows a text
/// peaked at twice what glibc's malloc needs (21 MiB against 11). Committing on
/// demand and a 4 MiB first arena take the start back to glibc's (10.8 MiB);
/// purging after 20 ms takes most of the rest. Purging at once went further
/// and cost the time back: `hof_chain`, which frees and remakes arrays of
/// 100 000 in a loop, ran 1.22 times glibc's; at 20 ms, 1.04 (GLB-134).
///
/// The ids are the positions in `mi_option_e` of the mimalloc v3 that
/// libmimalloc-sys 0.1.49 bundles (`Cargo.lock`); the crate names only some of
/// them. Its own constants for the ones it names — `reserve_os_memory` 9,
/// `use_numa_nodes` 16, `max_errors` 19 — are where this count was checked.
#[cfg(target_env = "musl")]
fn tune_allocator() {
    const ARENA_EAGER_COMMIT: libmimalloc_sys::mi_option_t = 4;
    const PURGE_DELAY: libmimalloc_sys::mi_option_t = 15;
    const ARENA_RESERVE_KIB: libmimalloc_sys::mi_option_t = 23;
    unsafe {
        libmimalloc_sys::mi_option_set(ARENA_EAGER_COMMIT, 0);
        libmimalloc_sys::mi_option_set(PURGE_DELAY, 20);
        libmimalloc_sys::mi_option_set(ARENA_RESERVE_KIB, 4096);
    }
}

/// The allocator, counting what it is asked for (`zymbol run --count`) and
/// asking the memory guard whether it may be given (D-35).
///
/// One block of thread-local cells per request (`count::alloc`) and, every
/// 16 MiB, a reading of the system: the counters have constant initializers and no destructors, and the
/// guard reads into buffers on the stack, so nothing here can allocate or
/// recurse. A request the guard refuses ends the process with Zymbol's words
/// (`zymbol_common::memory::refuse`) instead of Rust's abort.
struct CountingAllocator;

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

unsafe impl std::alloc::GlobalAlloc for CountingAllocator {
    unsafe fn alloc(&self, layout: std::alloc::Layout) -> *mut u8 {
        guard(layout.size());
        unsafe { std::alloc::GlobalAlloc::alloc(&INNER, layout) }
    }
    unsafe fn alloc_zeroed(&self, layout: std::alloc::Layout) -> *mut u8 {
        guard(layout.size());
        unsafe { std::alloc::GlobalAlloc::alloc_zeroed(&INNER, layout) }
    }
    unsafe fn realloc(&self, ptr: *mut u8, layout: std::alloc::Layout, new_size: usize) -> *mut u8 {
        // A growth is a request for the new size: that is what a `Vec` that
        // doubles costs, whether or not the block could be extended in place —
        // and moving it needs the old block and the new one at once.
        guard(new_size);
        unsafe { std::alloc::GlobalAlloc::realloc(&INNER, ptr, layout, new_size) }
    }
    unsafe fn dealloc(&self, ptr: *mut u8, layout: std::alloc::Layout) {
        unsafe { std::alloc::GlobalAlloc::dealloc(&INNER, ptr, layout) }
    }
}

#[global_allocator]
static ALLOCATOR: CountingAllocator = CountingAllocator;

fn main() -> Result<()> {
    #[cfg(target_env = "musl")]
    tune_allocator();
    let cli = Cli::parse();

    match cli.command {
        Commands::Run { file, vm, tw, script, keep_temp, keys, count, deny, timeout, max_memory, args } => {
            arm_memory_guard(max_memory);
            COUNT.store(count, std::sync::atomic::Ordering::Relaxed);
            if let Some(secs) = timeout {
                if !(secs.is_finite() && secs > 0.0) {
                    eprintln!("error: --timeout: {} is not a number of seconds greater than 0", secs);
                    std::process::exit(2);
                }
                arm_timeout(secs);
            }
            let deny = match parse_effects(&deny) {
                Ok(d) => d,
                Err(e) => {
                    eprintln!("error: --deny: {}", e);
                    std::process::exit(2);
                }
            };
            on_program_stack(move || run_file(file, args, vm, tw, script, keep_temp, keys, deny))
        }
        Commands::Build { file, output, release } => build_file(file, output, release),
        Commands::Package { path, output, scripts, name, version, dry_run } => {
            package_cmd(path, output, scripts, name, version, dry_run)
        }
        Commands::Check { file, effects } => {
            if effects {
                print_effects(&file)?;
            }
            check_file(file)
        }
        Commands::Fmt { file, write, check, indent } => format_file(file, write, check, indent),
        // On the program's stack too: the REPL runs the tree-walker, whose
        // 10 000 calls the depth limit allows do not fit in 8 MiB (GLB-133).
        Commands::Repl => {
            arm_memory_guard(None);
            on_program_stack(start_repl)
        }
        Commands::Lsp { .. } => start_lsp(),
    }
}

/// Watch the memory a program takes (D-35): install the system's reader, read
/// every layer of configuration, and arm the guard. A configuration that cannot
/// be read stops `zymbol` here, with status 2, before anything runs.
fn arm_memory_guard(cli_max: Option<String>) {
    zymbol_host::memory::prepare();
    zymbol_common::memory::install(zymbol_host::memory::read);
    let ram = zymbol_host::memory::read(false).map_or(0, |r| r.total);
    let policy = (|| -> Result<zymbol_common::memory::Policy, String> {
        let admin = memory_config::read_file(&memory_config::system_file())?;
        let user = match memory_config::user_file() {
            Some(p) => memory_config::read_file(&p)?,
            None => None,
        };
        let env = memory_config::env_layer(|k| std::env::var(k).ok())?;
        memory_config::resolve(ram, admin, user, env, cli_max)
    })();
    match policy {
        Ok(p) => zymbol_common::memory::arm(p),
        Err(e) => {
            eprintln!("error: memory configuration: {}", e);
            std::process::exit(2);
        }
    }
}

/// The stack a program runs on: `zymbol_common::depth::PROGRAM_STACK`, against
/// the 8 MiB of the main thread.
///
/// Both engines recurse in Rust where a Zymbol program recurses through
/// something that is not a plain call — every frame of the tree-walker, and in
/// the register VM every function a higher-order operator calls, which runs the
/// dispatch loop again (ZYVM-004). On the main thread's 8 MiB that was 1 099
/// levels of plain recursion in the tree-walker and 593 through `$>` in the VM,
/// and the next one aborted the process with no Zymbol error at all. 64 MiB
/// moved the abort to near 9 000 and 2 500; since D7 (GLB-133) a counter stops
/// a program at 10 000 active calls with a `##Depth` error, and the stack is
/// sized for that counter to come first. Reserved, not committed: a program
/// that does not recurse does not pay it.
fn on_program_stack<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> T {
    std::thread::Builder::new()
        .name("zymbol-program".into())
        .stack_size(zymbol_common::depth::PROGRAM_STACK)
        .spawn(move || {
            zymbol_common::depth::mark_stack_base(zymbol_common::depth::PROGRAM_STACK);
            f()
        })
        .expect("could not start the thread a program runs on")
        .join()
        .unwrap_or_else(|panic| std::panic::resume_unwind(panic))
}

#[cfg(feature = "repl")]
fn start_repl() -> Result<()> {
    let mut repl = Repl::new();
    repl.start().map_err(|e| anyhow::anyhow!("REPL error: {}", e))
}

#[cfg(not(feature = "repl"))]
fn start_repl() -> Result<()> {
    anyhow::bail!("this zymbol was built without the REPL (the `repl` feature)")
}

#[cfg(feature = "lsp")]
fn start_lsp() -> Result<()> {
    tokio::runtime::Runtime::new()
        .map_err(|e| anyhow::anyhow!("failed to create tokio runtime: {}", e))?
        .block_on(zymbol_lsp::run());
    Ok(())
}

#[cfg(not(feature = "lsp"))]
fn start_lsp() -> Result<()> {
    anyhow::bail!("this zymbol was built without the language server (the `lsp` feature)")
}

/// Options for [`run_file_inner`]. Kept separate from the plain `run_file(path, args, vm)`
/// entry point so that callers with special needs (e.g. running an extracted `.zyp` script
/// from a temp directory) can override the display name without duplicating the whole
/// compile/run pipeline.
struct RunOpts {
    /// Overrides the path shown in diagnostics and "Runtime error:" messages.
    /// Used by `.zyp` execution so errors read as `go.zyp!核/盤.zy:31:4` instead of a
    /// temp-directory path that means nothing to the user.
    display_name: Option<String>,
    args: Vec<String>,
    use_vm: bool,
    /// `--keys` (D11): the virtual screen and its key script, if asked for.
    keys: Option<zymbol_common::vscreen::KeyScript>,
}

fn run_file(
    path: PathBuf,
    args: Vec<String>,
    use_vm: bool,
    use_tw: bool,
    script: Option<String>,
    keep_temp: bool,
    keys_file: Option<PathBuf>,
    deny: Vec<Effect>,
) -> Result<()> {
    let keys = match keys_file {
        None => None,
        Some(f) => {
            let text = fs::read_to_string(&f)
                .with_context(|| format!("--keys: cannot read {}", f.display()))?;
            match zymbol_common::vscreen::KeyScript::parse(&text) {
                Ok(k) => Some(k),
                Err(e) => {
                    eprintln!("error: --keys {}: {}", f.display(), e);
                    std::process::exit(2);
                }
            }
        }
    };
    if is_zyp(&path) {
        return run_zyp(path, args, use_vm, use_tw, script, keep_temp, keys, deny);
    }
    // Named from where the user is, as they typed the entry; outside it, in full.
    if let Some(code) = refuse_denied(&path, &deny, Path::new("."), None)? {
        std::process::exit(code);
    }
    // The VM is the engine unless the tree-walker is asked for by name. `--vm`
    // decides nothing for a plain file: `--tw` conflicts with it, so it can only
    // repeat the default.
    let code = run_file_inner(&path, RunOpts { display_name: None, args, use_vm: !use_tw, keys })?;
    std::process::exit(code);
}

/// A `.zyp` is a ZIP archive, so this checks both the extension and (in case someone
/// renamed or extension-less'd it) the ZIP local-file-header magic bytes `PK\x03\x04`.
fn is_zyp(path: &Path) -> bool {
    if path.extension().is_some_and(|e| e == "zyp") {
        return true;
    }
    use std::io::Read;
    let Ok(mut f) = fs::File::open(path) else { return false };
    let mut magic = [0u8; 4];
    f.read_exact(&mut magic).is_ok() && magic == *b"PK\x03\x04"
}

/// Extracts a `.zyp` to an ephemeral temp directory and runs one of its `[[script]]`
/// entries out of there — never `chdir`s, so a script's `std/io` writes (relative paths)
/// still land in the user's real working directory while its *code* is read from the temp
/// extraction. That split is the whole point of ephemeral extraction: code is disposable,
/// data the script writes is not.
fn run_zyp(
    path: PathBuf,
    args: Vec<String>,
    force_vm: bool,
    force_tw: bool,
    script: Option<String>,
    keep_temp: bool,
    keys: Option<zymbol_common::vscreen::KeyScript>,
    deny: Vec<Effect>,
) -> Result<()> {
    // No `.with_context("failed to open …")` here: every PackageError already names the
    // package and says what was wrong with it, so adding a wrapper only stacks a second
    // line that repeats the path.
    let pkg = open_zyp(&path)?;
    // Fail before touching disk any further: an incompatible package shouldn't even get to
    // the point of being extracted.
    pkg.manifest.check_engine(env!("CARGO_PKG_VERSION"))?;

    let entry = pkg.manifest.resolve_script(script.as_deref())?;
    let (entry_name, entry_path) = (entry.name.clone(), entry.path.clone());

    // Precedence: --tw > --vm > manifest's `mode` > Vm. A plain .zy file has no
    // manifest, so for it this is --tw > Vm (`run_file`).
    let use_vm = if force_tw {
        false
    } else if force_vm {
        true
    } else {
        !matches!(pkg.manifest.package.mode, Some(EngineMode::Tw))
    };

    let temp = tempfile::Builder::new()
        .prefix("zymbol-zyp-")
        .tempdir()
        .with_context(|| "failed to create a temp directory to extract the package into")?;
    pkg.extract_to(temp.path())
        .with_context(|| format!("failed to extract {}", path.display()))?;
    if let Ok(mut e) = EXTRACTION.lock() {
        *e = Some(temp.path().to_path_buf());
    }

    if use_vm {
        // Only needed for the VM path: </ /> compiles to a shelled-out `zymbol run <path>`
        // (see zymbol-compiler's Expr::Execute codegen), which needs `zymbol` on $PATH.
        prepend_self_to_path();
    }

    let entry_abs = pkg.script_abs_path(temp.path(), &entry_name, &entry_path)?;
    let display_name = format!("{}!{}", path.display(), entry_path);

    // Read from the extraction, before anything runs; named inside the package.
    let shown = format!("{}!", path.display());
    // `src/` is where a package keeps its tree, and not part of a file's name in it.
    if let Some(code) = refuse_denied(&entry_abs, &deny, &temp.path().join("src"), Some(&shown))? {
        drop(temp);
        std::process::exit(code);
    }

    let code = run_file_inner(&entry_abs, RunOpts { display_name: Some(display_name), args, use_vm, keys })?;

    if keep_temp {
        let kept = temp.keep();
        eprintln!("kept extraction directory: {}", kept.display());
    } else {
        // `std::process::exit` below does NOT run destructors — it's a hard process
        // termination, not a normal return. Letting `temp` merely fall out of scope right
        // before calling it would silently leak the extraction directory on every run (this
        // was caught empirically: a first version of this function did exactly that, and
        // every invocation left a `zymbol-zyp-*` directory behind in the temp dir). Calling
        // `drop` explicitly runs `TempDir`'s destructor *now*, as an ordinary function call,
        // strictly before `exit` ends the process.
        drop(temp);
    }

    std::process::exit(code);
}

/// A `.zyp`'s extraction directory, for `--timeout` to remove: the process exits
/// from the stopper's thread, and no destructor runs.
static EXTRACTION: std::sync::Mutex<Option<PathBuf>> = std::sync::Mutex::new(None);

/// `zymbol run --timeout` (G3, decided by the author on 2026-10-22): a thread
/// that stops the program after `secs` of wall-clock time. It ends the commands
/// `<\ \>` left running, puts the terminal back if a `>>|` block is open, removes
/// a package's extraction, and exits with 124.
fn arm_timeout(secs: f64) {
    zymbol_common::shell::track_commands();
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_secs_f64(secs));
        zymbol_common::shell::stop_running_commands();
        if zymbol_common::screen::is_open() {
            let _ = crossterm::execute!(
                std::io::stdout(),
                crossterm::terminal::LeaveAlternateScreen,
                crossterm::cursor::Show
            );
            let _ = crossterm::terminal::disable_raw_mode();
        }
        if let Ok(Some(dir)) = EXTRACTION.lock().map(|d| d.clone()) {
            let _ = fs::remove_dir_all(dir);
        }
        eprintln!("error: stopped after {} s (--timeout) — the program had not finished", secs);
        std::process::exit(124);
    });
}

/// A file of the surface, as the user knows it: relative to `base` (the current directory,
/// or a package's extracted tree) and, for a package, after its name; in full when it is
/// not under `base`.
fn shown_path(file: &Path, base: &Path, prefix: Option<&str>) -> String {
    let base_abs = std::path::absolute(base).unwrap_or_else(|_| base.to_path_buf());
    let rel = file
        .strip_prefix(&base_abs)
        .map(|p| p.to_string_lossy().replace('\\', "/"))
        .unwrap_or_else(|_| file.display().to_string());
    format!("{}{}", prefix.unwrap_or(""), rel)
}

/// The surface, one use a line: effect, where, and how it is written.
fn effect_lines(report: &EffectReport, only: Option<&[Effect]>, base: &Path, prefix: Option<&str>) -> Vec<String> {
    let uses: Vec<_> = report.uses.iter().filter(|u| only.is_none_or(|d| d.contains(&u.effect))).collect();
    let width = uses.iter().map(|u| shown_path(&u.file, base, prefix).len() + 1 + u.line.to_string().len()).max().unwrap_or(0);
    uses.iter()
        .map(|u| {
            let at = format!("{}:{}", shown_path(&u.file, base, prefix), u.line);
            format!("  {:<7} {:<width$}  {}", u.effect.name(), at, u.effect.mark())
        })
        .collect()
}

/// `zymbol run --deny`: the program's surface read before anything runs, and the
/// program refused — `Some(exit code)` — when it uses a denied effect, or when part of
/// it cannot be read (G1, decided 2026-10-21).
fn refuse_denied(entry: &Path, deny: &[Effect], base: &Path, prefix: Option<&str>) -> Result<Option<i32>> {
    if deny.is_empty() {
        return Ok(None);
    }
    let report = effects_of(entry).with_context(|| format!("--deny: cannot read {}", entry.display()))?;
    let names = deny.iter().map(|e| e.name()).collect::<Vec<_>>().join(",");
    if report.denied(deny).next().is_some() {
        eprintln!("error: --deny {} refuses this program — nothing ran", names);
        for line in effect_lines(&report, Some(deny), base, prefix) {
            eprintln!("{}", line);
        }
        return Ok(Some(1));
    }
    if !report.unverified.is_empty() {
        eprintln!("error: --deny {} cannot verify this program — nothing ran", names);
        for (file, why) in &report.unverified {
            eprintln!("  {}  {}", shown_path(file, base, prefix), why);
        }
        return Ok(Some(1));
    }
    Ok(None)
}

/// `zymbol check --effects`: the surface `--deny` decides on.
fn print_effects(path: &Path) -> Result<()> {
    let report = effects_of(path).with_context(|| format!("failed to read file: {}", path.display()))?;
    let base = Path::new(".");
    let name = path.display().to_string();
    if report.uses.is_empty() && report.unverified.is_empty() {
        println!("effects of {}: none", name);
    } else {
        println!("effects of {}:", name);
        for line in effect_lines(&report, None, base, None) {
            println!("{}", line);
        }
        for (file, why) in &report.unverified {
            println!("  ?       {}  not verified — {}", shown_path(file, base, None), why);
        }
    }
    Ok(())
}

/// `</ />` in the register VM shells out to `zymbol run <path>` in a child process (rather
/// than executing inline) — so if this binary was invoked via a path not on `$PATH` (e.g.
/// `./target/debug/zymbol run go.zyp --vm`), that child would fail with "zymbol: not
/// found". Prepending this process's own directory to `$PATH` fixes that without requiring
/// a global install.
fn prepend_self_to_path() {
    let Ok(exe) = std::env::current_exe() else { return };
    let Some(exe_dir) = exe.parent() else { return };
    let existing = std::env::var_os("PATH").unwrap_or_default();
    let mut paths: Vec<PathBuf> = std::env::split_paths(&existing).collect();
    if paths.first().map(PathBuf::as_path) != Some(exe_dir) {
        paths.insert(0, exe_dir.to_path_buf());
        if let Ok(new_path) = std::env::join_paths(paths) {
            // SAFETY: called once, early in `main`, strictly before any additional thread
            // or child process exists in this program — mutating the environment is only
            // unsound when something else might be reading it concurrently.
            unsafe {
                std::env::set_var("PATH", new_path);
            }
        }
    }
}

/// Compiles and executes `path`. Never calls `std::process::exit` — every early-return path
/// that used to `exit(1)` now returns `Ok(1)` instead, so a caller holding a `TempDir` (or any
/// other RAII guard) gets to run its `Drop` before the process actually exits.
fn run_file_inner(path: &Path, opts: RunOpts) -> Result<i32> {
    let before = zymbol_common::count::now();
    let result = run_program(path, opts, std::io::stdout(), &mut Report::terminal());
    // `--count`: on every way out, a failed run included — what a program cost
    // before it failed is as much a fact as what it cost to finish.
    if COUNT.load(std::sync::atomic::Ordering::Relaxed) {
        eprintln!("{}", zymbol_common::count::now().since(&before).line());
    }
    result
}

/// The whole of `zymbol run`: read, analyse, run. `out` receives what the
/// program prints, and `report` what the CLI has to say about it.
///
/// A subscript `</ file />` goes down this same road (GLB-017 I, decided
/// 2026-09-26), with its output in a buffer and a report that keeps the
/// failure and drops the warnings — see [`subscript_runner`].
fn run_program<O: std::io::Write>(path: &Path, opts: RunOpts, out: O, report: &mut Report) -> Result<i32> {
    let RunOpts { display_name, args, use_vm, keys } = opts;

    // Read source file
    let source = fs::read_to_string(path)
        .with_context(|| format!("failed to read file: {}", path.display()))?;

    // Setup source map
    let mut source_map = SourceMap::new();
    let display_name = display_name.unwrap_or_else(|| {
        std::env::current_dir()
            .ok()
            .and_then(|cwd| path.strip_prefix(&cwd).ok().map(|p| p.to_string_lossy().into_owned()))
            .unwrap_or_else(|| path.display().to_string())
    });
    let file_id = source_map.add_file(display_name.clone(), source.clone());

    // Lex
    let lexer = Lexer::new(&source, file_id);
    let (tokens, lex_diagnostics) = lexer.tokenize();

    if !lex_diagnostics.is_empty() {
        let mut bag = DiagnosticBag::new();
        for diag in lex_diagnostics {
            bag.add(diag);
        }
        report.bag(&bag, &source_map);
        return Ok(1);
    }

    // `check_stdlib_access` reads tokens, not the AST (a re-export in an
    // export block is not an expression).
    let tokens_for_stdlib = tokens.clone();

    // Parse
    let parser = ZParser::new(tokens);
    let program = match parser.parse() {
        Ok(prog) => prog,
        Err(diagnostics) => {
            let mut bag = DiagnosticBag::new();
            for diag in diagnostics {
                bag.add(diag);
            }
            report.bag(&bag, &source_map);
            return Ok(1);
        }
    };

    // Module files are not directly executable
    if program.module_decl.is_some() {
        let module_name = program.module_decl.as_ref().map(|m| m.name.as_str()).unwrap_or("?");
        report.error(&format!("warning: '{}' is a module file and cannot be run directly", display_name));
        // `=>`, not the pre-v0.0.6 `<=`: that spelling is rejected by the parser
        // (`test_import_le_syntax_rejected`), so the help was handing out an
        // import line that cannot parse. The browser engine already said `=>`.
        report.error(&format!("  = help: module '{}' is meant to be imported with <# ./{} => alias", module_name, path.file_stem().and_then(|s| s.to_str()).unwrap_or("module")));
        return Ok(1);
    }

    // Run semantic analysis before execution
    let mut analyzer = VariableAnalyzer::new();
    let warnings = analyzer.analyze(&program);

    // Check for semantic errors (these are hard errors, not warnings)
    let semantic_errors = analyzer.semantic_errors();
    if !semantic_errors.is_empty() {
        let mut bag = DiagnosticBag::new();
        for err in semantic_errors {
            bag.add(err.clone());
        }
        report.bag(&bag, &source_map);
        return Ok(1);
    }

    // Show variable analysis warnings but continue
    if !warnings.is_empty() {
        for warning in &warnings {
            report.warning(&format!("warning: {}", warning.message));
            report.warning(&format!("  --> {}:{}:{}",
                display_name,
                warning.span.start.line,
                warning.span.start.column
            ));
            if let Some(help) = &warning.help {
                report.warning(&format!("  = help: {}", help));
            }
            report.warning("");
        }
    }

    // Module analysis, before anything executes.
    //
    // GLB-005: only `zymbol check` used to run this, so `zymbol check` refused a
    // program that `run`, `--vm` and the browser engine all executed happily. A
    // convention that one tool out of four enforces is not a convention, it is a
    // lint somebody can route around by using a different command.
    // Module analysis over the whole program, before anything executes.
    //
    // GLB-005: only `zymbol check` used to do this, so it refused programs that
    // `run`, `--vm` and the browser engine all executed happily. A convention
    // one tool out of four enforces is not a convention — it is a lint anybody
    // can route around by using a different command.
    //
    // Done HERE and not in each engine's module loader on purpose: the
    // tree-walker and the VM have a loader each and the browser engine a third,
    // and one rule written three times is how GLOBAL-001 happened. This covers
    // both Rust engines from one place.
    {
        let mut bag = DiagnosticBag::new();
        for err in module_decl_errors(path, &program, &mut source_map) {
            bag.add(err);
        }
        if !bag.is_empty() {
            report.bag(&bag, &source_map);
            return Ok(1);
        }
    }

    // Loop-context analysis, before anything executes: `@!`/`@>` need an
    // enclosing loop and `@:L!` needs an enclosing loop labelled L. Fatal for
    // the same reason arity is — the four engines used to give four different
    // answers to `@:nope!`, and the tree-walker's answer was to unwind every
    // loop in silence.
    let loop_errors = zymbol_semantic::check_loop_context(&program);
    if !loop_errors.is_empty() {
        let mut bag = DiagnosticBag::new();
        for err in loop_errors {
            bag.add(err);
        }
        report.bag(&bag, &source_map);
        return Ok(1);
    }

    // Run type checking. The arity table must be supplied here too, not only in
    // `check`: an argument-count mismatch is fatal before execution, and it has
    // to be fatal for `alias::func(...)` exactly as it already was for a bare
    // `func(...)`. Without it `run` would reject one and execute the other.
    let mut type_checker = TypeChecker::new();
    let mut tables = zymbol_semantic::ModuleTables::new();
    type_checker.set_module_arities(tables.arities(
        &program.imports,
        path.parent().unwrap_or(std::path::Path::new(".")),
    ));
    type_checker.set_module_out_slots(tables.out_slots(
        &program.imports,
        path.parent().unwrap_or(std::path::Path::new(".")),
    ));
    type_checker.set_module_exports(tables.exports(
        &program.imports,
        path.parent().unwrap_or(std::path::Path::new(".")),
    ));
    let type_errors = type_checker.check_errors(&program);

    // The warnings of this phase: the type checker's, an import nobody uses
    // (HLZ-015) and code that cannot run (HLZ-016).
    let mut phase_warnings: Vec<Diagnostic> = type_checker.get_warnings().to_vec();
    phase_warnings.extend(zymbol_semantic::check_unused_imports(&tokens_for_stdlib, &program.imports));
    phase_warnings.extend(zymbol_semantic::check_unreachable(&program));
    // A read `\` has certainly destroyed (G4): warned, still run.
    phase_warnings.extend(zymbol_semantic::check_destroyed_reads(&program));
    // A `??` that may find no arm (G5): warned, still run.
    phase_warnings.extend(zymbol_semantic::check_match_coverage(&program));

    // Type errors are fatal - stop execution. The phase's warnings go out
    // first: `check` reports them next to the errors and the browser engine
    // did too, and `run` dropped them — `? x { }` with an Int `x` warned in
    // `check` and said nothing in a `run` that was refused for another reason
    // (GO/Depurando_GO.md DG-08).
    if !type_errors.is_empty() {
        emit_phase_warnings(report, &phase_warnings, &display_name);
        let mut bag = DiagnosticBag::new();
        for err in type_errors {
            bag.add(err);
        }
        report.bag(&bag, &source_map);
        return Ok(1);
    }

    // A member a `std/` module does not have — `math::nada(1)`, `math.NADA` —
    // is refused here as `check` refuses it (ZYVM-008, decided 2026-09-26).
    // Only `check` and the editor asked, so `run` refused it when the line ran,
    // and in a branch that never ran it said nothing.
    let stdlib_errors = zymbol_semantic::check_stdlib_access(&tokens_for_stdlib, &program.imports);
    if !stdlib_errors.is_empty() {
        emit_phase_warnings(report, &phase_warnings, &display_name);
        let mut bag = DiagnosticBag::new();
        for err in stdlib_errors {
            bag.add(err);
        }
        report.bag(&bag, &source_map);
        return Ok(1);
    }

    // Def-use analysis, so `run` says what `check` says.
    //
    // It used to run only in `check`, and the split was invisible and wrong:
    // `@ i:1..3 { … }` warned about `i` on `zymbol check` and in the playground
    // — which mirrors `check` — and said nothing on `zymbol run`. Three ways to
    // ask the same question, two answers.
    //
    // And the warning is worth having. `i += 1` inside the loop is visible for
    // the rest of that pass and gone on the next, exactly as in Python:
    //
    //     @ i:1..3 { >> i " "  i += 1  >> i " " }   →  1 2 2 3 3 4
    //
    // Python does not warn; Zymbol does, and a modification that silently does
    // not persist is worth a word. A word — not an error: the program is
    // correct and runs.
    {
        let cfg = ControlFlowGraph::build_sequential(&program.statements);
        let mut def_use_analyzer = DefUseAnalyzer::new();
        let _ = def_use_analyzer.analyze(&program.statements, &cfg);
        // In source order. `get_ambiguous_variables` walks a HashMap, so the
        // same file reported `'k'` before `'w'` on one run and after it on the
        // next. A diagnostic whose ORDER changes between runs makes every
        // differential comparison flap: the formatter audit reported 13
        // failures twice in a row with two DIFFERENT files among them.
        let mut ambiguous = def_use_analyzer.get_ambiguous_variables();
        ambiguous.sort_by_key(|c| c.ambiguity.as_ref().map(|a| {
            (a.suggested_span.start.line, a.suggested_span.start.column)
        }));
        for chain in &ambiguous {
            if let Some(ambiguity) = &chain.ambiguity {
                let reason = match ambiguity.reason {
                    AmbiguityReason::LoopVariant => "variable is modified inside a loop",
                    AmbiguityReason::ConditionalUse => "variable is used in some branches but not others",
                    AmbiguityReason::MultipleExitPaths => "multiple possible last uses",
                };
                report.warning(&format!("warning: ambiguous lifetime for '{}'", chain.variable));
                report.warning(&format!("  --> {}:{}:{}", display_name,
                    ambiguity.suggested_span.start.line, ambiguity.suggested_span.start.column));
                report.warning(&format!("  = note: {}", reason));
                report.warning(&format!("  = help: consider using explicit lifetime annotation"));
                report.warning("");
            }
        }
    }

    // Show the phase's warnings but continue execution.
    emit_phase_warnings(report, &phase_warnings, &display_name);

    if use_vm {
        // Sprint 4: Register VM path
        let compiled = match Compiler::compile_named(&program, path.parent(), Some(&display_name)) {
            Ok(c) => c,
            Err(e) => {
                // These errors match the tree-walker "Runtime error:" format
                if matches!(e,
                    zymbol_compiler::CompileError::CircularImport(_) |
                    zymbol_compiler::CompileError::ModuleParse(_) |
                    zymbol_compiler::CompileError::ModuleNotFound(_)
                ) {
                    report.error(&format!("Runtime error: {}", e));
                } else {
                    // Never the engine's name: a reader is told what the
                    // LANGUAGE refuses, not which of its three implementations
                    // noticed. `VM compile error:` on a program the tree-walker
                    // refuses too is a fact about our build, not about Zymbol.
                    report.error(&format!("error: {}", e));
                }
                return Ok(1);
            }
        };
        let mut vm = VM::new(out);
        vm.set_terminal(Box::new(zymbol_host::NativeTerminal::new()));
        vm.set_host(Box::new(zymbol_host::NativeHost::new()));
        vm.set_cli_args(args.clone());
        vm.set_subscript_runner(subscript_runner(true, args.clone()));
        if let Some(k) = keys.clone() {
            vm.set_keys(k);
        }
        if let Err(e) = vm.run(&compiled) {
            report.error(&format!("Runtime error: {}", e));
            if let Some((file, line)) = e.location() {
                report.error(&format!("  --> {}:{}", file, line));
            }
            return Ok(1);
        }
        // GAP-ZYB-006: a top-level `<~ n` is the program's exit status.
        if let Some(code) = vm.exit_code() {
            return Ok(code as i32);
        }
    } else {
        // Execute with tree-walker interpreter
        let mut interpreter = Interpreter::with_output(out);
        interpreter.set_subscript_runner(subscript_runner(false, args.clone()));
        if let Some(k) = keys.clone() {
            interpreter.set_keys(k);
        }

        // Set the current file path for module resolution
        interpreter.set_current_file(path);

        // Set the base directory (parent of the file)
        if let Some(parent) = path.parent() {
            interpreter.set_base_dir(parent);
        }

        // Pass CLI arguments to the interpreter
        interpreter.set_cli_args(args);

        if let Err(e) = interpreter.execute(&program) {
            report.error(&format!("Runtime error: {}", e));
            // Where it happened, spelled as the warnings above spell it. An
            // error with no location says nothing extra rather than guessing at
            // the entry file: a program of five modules gives no way to guess.
            if let Some((file, line)) = e.location() {
                report.error(&format!("  --> {}:{}", file, line));
            }
            return Ok(1);
        }
        // GAP-ZYB-006: a top-level `<~ n` is the program's exit status.
        if let Some(code) = interpreter.exit_code() {
            return Ok(code as i32);
        }
    }

    Ok(0)
}

/// Where `run` writes what it has to say about a program.
///
/// On a terminal, everything goes to stderr as it always did. For a subscript
/// the failure is kept, as text without colour, to become the error the caller
/// sees (and `_err`), and the warnings are dropped: a subscript that runs
/// cleanly never showed them either.
struct Report {
    captured: Option<String>,
    failed: bool,
}

impl Report {
    fn terminal() -> Self {
        Report { captured: None, failed: false }
    }

    fn capture() -> Self {
        Report { captured: Some(String::new()), failed: false }
    }

    fn warning(&mut self, line: &str) {
        if self.captured.is_none() {
            eprintln!("{}", line);
        }
    }

    fn error(&mut self, line: &str) {
        self.failed = true;
        match &mut self.captured {
            None => eprintln!("{}", line),
            Some(text) => {
                text.push_str(line);
                text.push('\n');
            }
        }
    }

    fn bag(&mut self, bag: &DiagnosticBag, source_map: &SourceMap) {
        for diag in bag.iter() {
            let text = diag.render(source_map, self.captured.is_none());
            if diag.severity == zymbol_error::Severity::Warning {
                if self.captured.is_none() {
                    eprint!("{}", text);
                }
            } else {
                self.failed = true;
                match &mut self.captured {
                    None => eprint!("{}", text),
                    Some(buf) => buf.push_str(&text),
                }
            }
        }
    }
}

/// The runner both engines call for `</ file />` (GLB-017 I, decided
/// 2026-09-26): the subscript is analysed and run in this process by the
/// engine that runs its caller, and gives back what it printed — or, when it
/// fails, what `zymbol run` would have written about it, without the
/// warnings. The VM used to shell out to whatever `zymbol` was on the PATH,
/// always in the tree-walker, and passed the child's whole stderr on.
/// Print the warnings of the type-checking phase, as `run` prints them.
fn emit_phase_warnings(report: &mut Report, warnings: &[Diagnostic], display_name: &str) {
    for warning in warnings {
        report.warning(&format!("warning: {}", warning.message));
        if let Some(span) = &warning.span {
            report.warning(&format!("  --> {}:{}:{}",
                display_name,
                span.start.line,
                span.start.column
            ));
        }
        if let Some(help) = &warning.help {
            report.warning(&format!("  = help: {}", help));
        }
        report.warning("");
    }
}

fn subscript_runner(use_vm: bool, args: Vec<String>) -> zymbol_interpreter::SubscriptRunner {
    std::rc::Rc::new(move |file: &Path, own: &[String]| {
        let mut printed = Vec::new();
        let mut report = Report::capture();
        // The words after the path are the subscript's command line (D10);
        // without any it inherits the caller's, as it always has.
        let args = if own.is_empty() { args.clone() } else { own.to_vec() };
        // A subscript gets the words after its path, never the caller's `--keys`.
        let opts = RunOpts { display_name: None, args, use_vm, keys: None };
        let code = run_program(file, opts, &mut printed, &mut report).map_err(|e| format!("{:#}", e))?;
        if report.failed {
            let text = report.captured.unwrap_or_default();
            return Err(text.trim_end().to_string());
        }
        // The status goes back with the output: a `<~ 3` the subscript gave is
        // what its caller reads (D2).
        Ok((String::from_utf8_lossy(&printed).into_owned(), code))
    })
}

fn build_file(path: PathBuf, output: Option<PathBuf>, release: bool) -> Result<()> {
    // Read source file
    let source = fs::read_to_string(&path)
        .with_context(|| format!("failed to read file: {}", path.display()))?;

    // Verify it compiles (early error detection)
    let mut source_map = SourceMap::new();
    let display_name = std::env::current_dir()
        .ok()
        .and_then(|cwd| path.strip_prefix(&cwd).ok().map(|p| p.to_string_lossy().into_owned()))
        .unwrap_or_else(|| path.display().to_string());
    let file_id = source_map.add_file(display_name, source.clone());

    let lexer = Lexer::new(&source, file_id);
    let (tokens, lex_diagnostics) = lexer.tokenize();

    if !lex_diagnostics.is_empty() {
        let mut bag = DiagnosticBag::new();
        for diag in lex_diagnostics {
            bag.add(diag);
        }
        bag.emit_all(&source_map);
        std::process::exit(1);
    }

    let parser = ZParser::new(tokens);
    let program = match parser.parse() {
        Ok(prog) => prog,
        Err(diagnostics) => {
            let mut bag = DiagnosticBag::new();
            for diag in diagnostics {
                bag.add(diag);
            }
            bag.emit_all(&source_map);
            std::process::exit(1);
        }
    };

    // Run semantic analysis before building
    let mut analyzer = VariableAnalyzer::new();
    let warnings = analyzer.analyze(&program);

    // Check for semantic errors
    let semantic_errors = analyzer.semantic_errors();
    if !semantic_errors.is_empty() {
        let mut bag = DiagnosticBag::new();
        for err in semantic_errors {
            bag.add(err.clone());
        }
        bag.emit_all(&source_map);
        std::process::exit(1);
    }

    // Show variable analysis warnings
    if !warnings.is_empty() {
        for warning in &warnings {
            eprintln!("warning: {}", warning.message);
            eprintln!("  --> {}:{}:{}",
                path.display(),
                warning.span.start.line,
                warning.span.start.column
            );
            if let Some(help) = &warning.help {
                eprintln!("  = help: {}", help);
            }
            eprintln!();
        }
    }

    // Loop-context analysis, on the same terms as `run` and `check`.
    let loop_errors = zymbol_semantic::check_loop_context(&program);
    if !loop_errors.is_empty() {
        let mut bag = DiagnosticBag::new();
        for err in loop_errors {
            bag.add(err);
        }
        bag.emit_all(&source_map);
        std::process::exit(1);
    }

    // Run type checking, with the same arity table `run` and `check` use.
    let mut type_checker = TypeChecker::new();
    let mut tables = zymbol_semantic::ModuleTables::new();
    type_checker.set_module_arities(tables.arities(
        &program.imports,
        path.parent().unwrap_or(std::path::Path::new(".")),
    ));
    type_checker.set_module_out_slots(tables.out_slots(
        &program.imports,
        path.parent().unwrap_or(std::path::Path::new(".")),
    ));
    type_checker.set_module_exports(tables.exports(
        &program.imports,
        path.parent().unwrap_or(std::path::Path::new(".")),
    ));
    let type_errors = type_checker.check_errors(&program);

    // Type errors are fatal - stop build
    if !type_errors.is_empty() {
        let mut bag = DiagnosticBag::new();
        for err in type_errors {
            bag.add(err);
        }
        bag.emit_all(&source_map);
        std::process::exit(1);
    }

    // Show type warnings but continue build
    for warning in type_checker.get_warnings() {
        eprintln!("warning: {}", warning.message);
        if let Some(span) = &warning.span {
            eprintln!("  --> {}:{}:{}",
                path.display(),
                span.start.line,
                span.start.column
            );
        }
        if let Some(help) = &warning.help {
            eprintln!("  = help: {}", help);
        }
        eprintln!();
    }

    // Determine output path
    let output_path = output.unwrap_or_else(|| {
        let mut p = path.clone();
        p.set_extension("");
        p
    });

    // Build standalone executable
    let base_dir = path.canonicalize().ok().and_then(|p| p.parent().map(|d| d.to_path_buf()));
    let builder = StandaloneBuilder::new_from_source(source, base_dir, output_path, release);
    builder.build()
        .with_context(|| "failed to build executable")?;

    Ok(())
}

/// `zymbol package`: builds a `.zyp` from a `zyp.toml` (found at `path` if it's a directory,
/// or `path` itself if it's a manifest file), or — if no manifest exists — synthesizes one
/// from `--script` flags, prints it so the author can save it as `zyp.toml` for next time,
/// and packages with it anyway. Either way this only *reads* the source tree; the only
/// thing written to disk is the `.zyp` itself (never a `zyp.toml` the user didn't ask for).
fn package_cmd(
    path: PathBuf,
    output: Option<PathBuf>,
    scripts: Vec<String>,
    name: Option<String>,
    version: Option<String>,
    dry_run: bool,
) -> Result<()> {
    let (manifest_dir, manifest_source) = if path.is_dir() {
        let candidate = path.join("zyp.toml");
        if candidate.is_file() {
            let source = fs::read_to_string(&candidate)
                .with_context(|| format!("failed to read {}", candidate.display()))?;
            (path.clone(), Some(source))
        } else {
            (path.clone(), None)
        }
    } else if path.is_file() {
        let dir = path.parent().map(Path::to_path_buf).unwrap_or_else(|| PathBuf::from("."));
        let source = fs::read_to_string(&path)
            .with_context(|| format!("failed to read {}", path.display()))?;
        (dir, Some(source))
    } else {
        anyhow::bail!("path not found: {}", path.display());
    };

    let manifest = match manifest_source {
        Some(toml_src) => {
            // --script/--name/--version only feed manifest *synthesis*. With a zyp.toml
            // present they have nothing to act on, and silently ignoring them is a trap:
            // `--script other.zy` looks like it selected something and instead packaged
            // whatever the manifest already said. Refuse, and point at the two real options.
            let mut ignored = Vec::new();
            if !scripts.is_empty() {
                ignored.push("--script");
            }
            if name.is_some() {
                ignored.push("--name");
            }
            if version.is_some() {
                ignored.push("--version");
            }
            if !ignored.is_empty() {
                anyhow::bail!(
                    "{} cannot be combined with an existing zyp.toml ({})\n  \
                     = help: these flags only apply when synthesizing a manifest; edit the \
                     zyp.toml instead, or point `zymbol package` at a directory without one",
                    ignored.join("/"),
                    path.display(),
                );
            }
            let manifest = Manifest::from_toml(&toml_src)
                .with_context(|| format!("invalid manifest at {}", path.display()))?;
            // W012 (D-12): a key the manifest does not define used to vanish in silence.
            for w in Manifest::unknown_keys(&toml_src) {
                eprintln!("warning: {w}");
            }
            manifest
        }
        None => {
            if scripts.is_empty() {
                anyhow::bail!(
                    "no zyp.toml found under {}, and no --script given\n  \
                     = help: pass --script <file.zy> (repeatable) to synthesize a manifest for this run",
                    manifest_dir.display()
                );
            }
            let synthesized = synthesize_manifest(&manifest_dir, &scripts, name, version);
            println!("# no zyp.toml found — synthesized one for this run.");
            println!("# save this as {}/zyp.toml to reuse it next time:", manifest_dir.display());
            println!();
            print!("{}", synthesized.to_toml());
            println!();
            synthesized
        }
    };

    if manifest.scripts.is_empty() {
        anyhow::bail!("zyp.toml declares no [[script]] entries");
    }

    let mut script_abs_paths = Vec::with_capacity(manifest.scripts.len());
    for script in &manifest.scripts {
        let abs = manifest_dir.join(&script.path);
        if !abs.is_file() {
            anyhow::bail!("script '{}' not found: {}", script.name, abs.display());
        }
        reject_if_module_file(&script.name, &abs)?;
        script_abs_paths.push(abs);
    }

    let closure = compute_closure(&script_abs_paths)
        .with_context(|| "failed to walk the dependency closure")?;

    for w in &closure.warnings {
        eprintln!("warning: {w}");
    }

    if dry_run {
        println!("root: {}", closure.root.display());
        println!("{} file(s) would be packaged:", closure.files.len());
        for f in &closure.files {
            println!("  {}", f.rel_path);
        }
        println!("{} warning(s)", closure.warnings.len());
        return Ok(());
    }

    let output_path = output.unwrap_or_else(|| {
        PathBuf::from(format!("{}-{}.zyp", manifest.package.name, manifest.package.version))
    });

    let extra_warnings = write_zyp(&manifest, &closure, &output_path)
        .with_context(|| format!("failed to write {}", output_path.display()))?;
    for w in &extra_warnings {
        eprintln!("warning: {w}");
    }

    let total_bytes: u64 = closure
        .files
        .iter()
        .map(|f| fs::metadata(&f.abs_path).map(|m| m.len()).unwrap_or(0))
        .sum();
    println!(
        "✓ {} ({} file(s), {} bytes)",
        output_path.display(),
        closure.files.len(),
        total_bytes
    );

    Ok(())
}

/// Builds a manifest from `--script` flags when no `zyp.toml` exists. The first script
/// becomes `default = true`; each script's `name` is its file stem (so `go.zy` becomes
/// `go`, `囲碁.zy` becomes `囲碁`). `engine` always uses `>=`, never a bare version — a bare
/// pre-1.0 version is a semver caret requirement that matches *only* that exact version
/// (see `Manifest::check_engine`'s doc comment), which would break this package against
/// every other patch release of the interpreter.
fn synthesize_manifest(manifest_dir: &Path, scripts: &[String], name: Option<String>, version: Option<String>) -> Manifest {
    let name = name.unwrap_or_else(|| {
        manifest_dir
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("package")
            .to_string()
    });
    let version = version.unwrap_or_else(|| "0.1.0".to_string());

    let script_entries = scripts
        .iter()
        .enumerate()
        .map(|(i, path)| {
            let script_name = Path::new(path)
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or(path)
                .to_string();
            ScriptEntry { name: script_name, path: path.clone(), default: i == 0, desc: None }
        })
        .collect();

    Manifest {
        package: PackageMeta {
            name,
            version,
            engine: Some(format!(">={}", env!("CARGO_PKG_VERSION"))),
            mode: Some(EngineMode::Vm),
            desc: None,
            authors: Vec::new(),
            license: None,
        },
        scripts: script_entries,
    }
}

/// Enforces the one hard rule in an otherwise-permissive packaging policy: a `[[script]]`
/// that turns out to be a module file (has a `#` module declaration) can never run —
/// `run_file_inner` rejects it the same way for a loose `.zy` file (see the module-file
/// guard above in `run_file_inner`) — so a package built from one would never work.
fn reject_if_module_file(script_name: &str, abs_path: &Path) -> Result<()> {
    let source = fs::read_to_string(abs_path)
        .with_context(|| format!("failed to read script '{}': {}", script_name, abs_path.display()))?;
    let lexer = Lexer::new(&source, zymbol_span::FileId(0));
    let (tokens, _lex_diagnostics) = lexer.tokenize();
    let parser = ZParser::new(tokens);
    if let Ok(program) = parser.parse() {
        if program.module_decl.is_some() {
            return Err(PackageError::ScriptIsModule {
                name: script_name.to_string(),
                path: abs_path.display().to_string(),
            }
            .into());
        }
    }
    // A parse error here isn't this check's job to report — run_file_inner will surface it
    // properly (with real diagnostics) the moment someone tries to run the packaged script.
    Ok(())
}

/// What checking one file produced.
struct FileCheck {
    has_errors: bool,
    /// Style warnings printed (only counted for the file named on the command line)
    warnings: usize,
    /// Non-stdlib imports, resolved to real paths, with the span of the import
    imports: Vec<(PathBuf, zymbol_span::Span)>,
}

/// Path as the user would type it, for diagnostics.
fn display_path(path: &Path) -> String {
    std::env::current_dir()
        .ok()
        .and_then(|cwd| path.strip_prefix(&cwd).ok().map(|p| p.to_string_lossy().into_owned()))
        .unwrap_or_else(|| path.display().to_string())
}

/// Every module **declaration** violation reachable from `entry`, transitively:
/// a name that breaks the dot convention (E001), and a module that never says
/// what it exports (E014).
///
/// Mirrors `check_file`'s import walk and deliberately does far less: `check`
/// runs the whole analysis on every module, which is right for a checker and
/// wrong before executing — it would report a module's style warnings every
/// time a program that imports it runs. This asks only the questions that make
/// a module unusable rather than untidy (GLB-005, L48).
///
/// A module that cannot be read or parsed is skipped, not reported: the engine
/// is about to load it and will say so itself, in its own words.
fn module_decl_errors(
    entry: &Path,
    program: &zymbol_ast::Program,
    source_map: &mut SourceMap,
) -> Vec<zymbol_error::Diagnostic> {
    fn imports_of(program: &zymbol_ast::Program, base: &Path) -> Vec<PathBuf> {
        program
            .imports
            .iter()
            .filter(|i| !i.path.is_stdlib())
            .filter_map(|i| i.path.resolve_from(base))
            .collect()
    }

    let mut out = Vec::new();
    let mut visited: std::collections::HashSet<PathBuf> = std::collections::HashSet::new();
    visited.insert(canonical(entry));

    let entry_base = entry.parent().unwrap_or(Path::new(".")).to_path_buf();
    let mut stack: Vec<PathBuf> = imports_of(program, &entry_base);

    // The entry file itself, when it declares a module and is being run
    // directly — the caller already refuses that case, but a `.zyp` script may
    // legitimately carry one.
    let mut analyzer = ModuleAnalyzer::new(&entry_base);
    if let Err(errs) = analyzer.analyze(program, entry) {
        out.extend(errs.into_iter().filter(|d| is_module_decl_error(d)));
    }

    while let Some(module_path) = stack.pop() {
        if !visited.insert(canonical(&module_path)) {
            continue;
        }
        let Ok(src) = fs::read_to_string(&module_path) else { continue };
        let file_id = source_map.add_file(display_path(&module_path), src.clone());
        let (tokens, _) = zymbol_lexer::Lexer::new(&src, file_id).tokenize();
        let parser = zymbol_parser::Parser::new(tokens);
        let Ok(module_program) = parser.parse() else { continue };

        let base = module_path.parent().unwrap_or(Path::new(".")).to_path_buf();
        stack.extend(imports_of(&module_program, &base));

        let mut analyzer = ModuleAnalyzer::new(&base);
        if let Err(errs) = analyzer.analyze(&module_program, &module_path) {
            out.extend(errs.into_iter().filter(|d| is_module_decl_error(d)));
        }
    }
    out
}

/// The two findings that make a module unusable rather than untidy, and so are
/// worth stopping a `run` for: E001, a name that breaks the dot convention, and
/// E014, a module that never declares what it exports.
fn is_module_decl_error(d: &zymbol_error::Diagnostic) -> bool {
    d.message.starts_with("E001:") || d.message.starts_with("E014:")
}

/// Check the whole program, not just the file named on the command line.
///
/// A module's errors only surfaced at run time before: `zymbol check main.zy`
/// reported "No errors or warnings" while `main.zy`'s import target failed to
/// parse. Imports are followed transitively (stdlib excluded — it isn't on
/// disk) and each module is checked with the same rules as the entry file.
/// Style warnings stay with the entry file: they are per-file advice, and
/// checking a module directly still reports its own.
fn check_file(path: PathBuf) -> Result<()> {
    let source = fs::read_to_string(&path)
        .with_context(|| format!("failed to read file: {}", path.display()))?;

    let mut source_map = SourceMap::new();
    // One for the whole check: a module is parsed once, not once per file
    // that imports it (GLB-143).
    let mut tables = zymbol_semantic::ModuleTables::new();
    let entry = check_source(&path, &source, &mut source_map, &mut tables, true)?;
    let mut has_errors = entry.has_errors;

    // Walk the import graph depth-first so a cycle can be reported with the
    // chain that produced it, the way the interpreter reports E004.
    let mut visited: std::collections::HashSet<PathBuf> = std::collections::HashSet::new();
    visited.insert(canonical(&path));
    let mut stack: Vec<(PathBuf, zymbol_span::Span, PathBuf)> = entry
        .imports
        .into_iter()
        .map(|(target, span)| (target, span, path.clone()))
        .collect();
    stack.reverse();

    while let Some((module_path, import_span, importer)) = stack.pop() {
        if !visited.insert(canonical(&module_path)) {
            continue; // already checked through another import
        }

        let module_source = match fs::read_to_string(&module_path) {
            Ok(s) => s,
            Err(_) => {
                // The importing file's own module analysis already reports an
                // unreadable import as E002; nothing to add here.
                continue;
            }
        };

        let module = check_source(&module_path, &module_source, &mut source_map, &mut tables, false)?;
        if module.has_errors {
            eprintln!(
                "  = note: reached from {} ({}:{})",
                display_path(&importer),
                import_span.start.line,
                import_span.start.column
            );
            eprintln!();
            has_errors = true;
        }
        for (target, span) in module.imports.into_iter().rev() {
            stack.push((target, span, module_path.clone()));
        }
    }

    if has_errors {
        std::process::exit(1);
    }

    if entry.warnings > 0 {
        println!("Checked with {} warning(s)", entry.warnings);
    } else {
        println!("No errors or warnings");
    }
    Ok(())
}

/// Absolute, symlink-free form of `path`, falling back to the path itself.
fn canonical(path: &Path) -> PathBuf {
    fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

/// Check a single file. `report_warnings` prints style warnings (unused
/// variables, ambiguous lifetimes); errors are always reported.
fn check_source(
    path: &Path,
    source: &str,
    source_map: &mut SourceMap,
    tables: &mut zymbol_semantic::ModuleTables,
    report_warnings: bool,
) -> Result<FileCheck> {
    let file_id = source_map.add_file(display_path(path), source.to_string());

    // Lex
    let lexer = Lexer::new(source, file_id);
    let (tokens, lex_diagnostics) = lexer.tokenize();
    // Kept for the stdlib check below, which runs over tokens (the parser
    // consumes the vector).
    let tokens_for_stdlib = tokens.clone();

    let mut has_errors = false;

    if !lex_diagnostics.is_empty() {
        let mut bag = DiagnosticBag::new();
        for diag in lex_diagnostics {
            bag.add(diag);
        }
        bag.emit_all(source_map);
        has_errors = true;
    }

    // Parse
    let parser = ZParser::new(tokens);
    let program = match parser.parse() {
        Ok(prog) => prog,
        Err(diagnostics) => {
            let mut bag = DiagnosticBag::new();
            for diag in diagnostics {
                bag.add(diag);
            }
            bag.emit_all(source_map);
            // Without an AST there is nothing further to analyse in this file,
            // and no imports to follow.
            return Ok(FileCheck {
                has_errors: true,
                warnings: 0,
                imports: Vec::new(),
            });
        }
    };

    if has_errors {
        return Ok(FileCheck {
            has_errors: true,
            warnings: 0,
            imports: Vec::new(),
        });
    }

    // Run variable liveness analysis
    let mut analyzer = VariableAnalyzer::new();
    let warnings = analyzer.analyze(&program);

    // Check for semantic errors (e.g., _variable scope violations)
    let semantic_errors = analyzer.semantic_errors();
    if !semantic_errors.is_empty() {
        let mut bag = DiagnosticBag::new();
        for err in semantic_errors {
            bag.add(err.clone());
        }
        bag.emit_all(source_map);
        has_errors = true;
    }

    // Report variable warnings (unused variables, write-only variables)
    if report_warnings && !warnings.is_empty() {
        eprintln!();
        for warning in &warnings {
            eprintln!("warning: {}", warning.message);
            eprintln!("  --> {}:{}:{}",
                path.display(),
                warning.span.start.line,
                warning.span.start.column
            );
            if let Some(help) = &warning.help {
                eprintln!("  = help: {}", help);
            }
            eprintln!();
        }
    }

    // Loop-context analysis. `check` reports it alongside everything else
    // rather than bailing out, so one pass surfaces every problem in the file.
    let loop_errors = zymbol_semantic::check_loop_context(&program);
    if !loop_errors.is_empty() {
        let mut bag = DiagnosticBag::new();
        for err in loop_errors {
            bag.add(err);
        }
        bag.emit_all(source_map);
        has_errors = true;
    }

    // Run type checking. Feeding it the imports' arities extends the existing
    // argument-count check to `alias::func(...)`, which used to go unchecked —
    // a wrong count there only ever failed at runtime, on whichever branch
    // happened to make the call.
    let mut type_checker = TypeChecker::new();
    type_checker.set_module_arities(tables.arities(
        &program.imports,
        path.parent().unwrap_or(std::path::Path::new(".")),
    ));
    type_checker.set_module_out_slots(tables.out_slots(
        &program.imports,
        path.parent().unwrap_or(std::path::Path::new(".")),
    ));
    type_checker.set_module_exports(tables.exports(
        &program.imports,
        path.parent().unwrap_or(std::path::Path::new(".")),
    ));
    let type_errors = type_checker.check_errors(&program);

    // Type errors are fatal
    if !type_errors.is_empty() {
        let mut bag = DiagnosticBag::new();
        for err in type_errors {
            bag.add(err);
        }
        bag.emit_all(source_map);
        has_errors = true;
    }

    // Report type warnings
    let mut type_warning_count = 0;
    // An import whose alias the file never names again (HLZ-015) and code that
    // cannot run (HLZ-016), counted and printed with the type warnings.
    let mut unused_imports = zymbol_semantic::check_unused_imports(&tokens_for_stdlib, &program.imports);
    unused_imports.extend(zymbol_semantic::check_unreachable(&program));
    unused_imports.extend(zymbol_semantic::check_destroyed_reads(&program));
    unused_imports.extend(zymbol_semantic::check_match_coverage(&program));
    for diag in type_checker.get_warnings().iter().chain(unused_imports.iter()) {
        if !report_warnings {
            continue;
        }
        eprintln!("warning: {}", diag.message);
        if let Some(span) = &diag.span {
            eprintln!("  --> {}:{}:{}",
                path.display(),
                span.start.line,
                span.start.column
            );
        }
        if let Some(help) = &diag.help {
            eprintln!("  = help: {}", help);
        }
        eprintln!();
        type_warning_count += 1;
    }

    // Run module analysis if the file has module declarations
    if program.module_decl.is_some() || !program.imports.is_empty() {
        let base_dir = path.parent().unwrap_or(std::path::Path::new("."));
        let mut module_analyzer = ModuleAnalyzer::new(base_dir);

    if let Err(module_errors) = module_analyzer.analyze(&program, path) {
            for err in module_errors {
                eprintln!("error: {}", err.message);
                if let Some(span) = &err.span {
                    eprintln!("  --> {}:{}:{}",
                        path.display(),
                        span.start.line,
                        span.start.column
                    );
                }
                if let Some(help) = &err.help {
                    eprintln!("  = help: {}", help);
                }
                eprintln!();
            }
            has_errors = true;
        }

        // Validate exports exist
        module_analyzer.validate_exports(&program, path);
        for diag in module_analyzer.diagnostics() {
            eprintln!("error: {}", diag.message);
            if let Some(span) = &diag.span {
                eprintln!("  --> {}:{}:{}",
                    path.display(),
                    span.start.line,
                    span.start.column
                );
            }
            eprintln!();
            has_errors = true;
        }
    }

    // Validate uses of std/ modules against their export table. Same function
    // the LSP calls, so the editor and the CLI flag the same things.
    let stdlib_diagnostics = zymbol_semantic::check_stdlib_access(&tokens_for_stdlib, &program.imports);
    if !stdlib_diagnostics.is_empty() {
        let mut bag = DiagnosticBag::new();
        for diag in stdlib_diagnostics {
            bag.add(diag);
        }
        bag.emit_all(source_map);
        has_errors = true;
    }

    // Run def-use analysis for lifetime detection
    let cfg = ControlFlowGraph::build_sequential(&program.statements);
    let mut def_use_analyzer = DefUseAnalyzer::new();
    let _chains = def_use_analyzer.analyze(&program.statements, &cfg);

    // Report ambiguous lifetime warnings
    // Source order, for the same reason as in `run` above.
    let mut ambiguous_vars = def_use_analyzer.get_ambiguous_variables();
    ambiguous_vars.sort_by_key(|c| c.ambiguity.as_ref().map(|a| {
        (a.suggested_span.start.line, a.suggested_span.start.column)
    }));
    let mut lifetime_warning_count = 0;
    for chain in &ambiguous_vars {
        if !report_warnings {
            break;
        }
        if let Some(ambiguity) = &chain.ambiguity {
            let reason_str = match ambiguity.reason {
                crate::AmbiguityReason::LoopVariant => "variable is modified inside a loop",
                crate::AmbiguityReason::ConditionalUse => "variable is used in some branches but not others",
                crate::AmbiguityReason::MultipleExitPaths => "multiple possible last uses",
            };
            eprintln!("warning: ambiguous lifetime for '{}'", chain.variable);
            eprintln!("  --> {}:{}:{}",
                path.display(),
                ambiguity.suggested_span.start.line,
                ambiguity.suggested_span.start.column
            );
            eprintln!("  = note: {}", reason_str);
            eprintln!("  = help: consider using explicit lifetime annotation");
            eprintln!();
            lifetime_warning_count += 1;
        }
    }

    // Collect the imports to follow. Stdlib modules have no file on disk, so
    // `resolve_from` returns None for them and they drop out here.
    let base_dir = path.parent().unwrap_or(std::path::Path::new("."));
    let imports = program
        .imports
        .iter()
        .filter_map(|import| {
            import
                .path
                .resolve_from(base_dir)
                .map(|resolved| (resolved, import.span))
        })
        .collect();

    let total_warnings = if report_warnings {
        warnings.len() + type_warning_count + lifetime_warning_count
    } else {
        0
    };

    Ok(FileCheck {
        has_errors,
        warnings: total_warnings,
        imports,
    })
}

fn format_file(path: PathBuf, write: bool, check: bool, indent: usize) -> Result<()> {
    use std::io::Read;

    // Read source: from stdin if path is "-", otherwise from file
    let (source, is_stdin) = if path.as_os_str() == "-" {
        let mut buffer = String::new();
        std::io::stdin().read_to_string(&mut buffer)
            .with_context(|| "failed to read from stdin")?;
        (buffer, true)
    } else {
        let content = fs::read_to_string(&path)
            .with_context(|| format!("failed to read file: {}", path.display()))?;
        (content, false)
    };

    // Create formatter config
    let config = FormatterConfig::new().with_indent_size(indent);

    // Format the source
    let formatted = format_with_config(&source, config)
        .with_context(|| {
            if is_stdin {
                "failed to format input".to_string()
            } else {
                format!("failed to format file: {}", path.display())
            }
        })?;

    if check {
        // Check mode: exit with error if not formatted
        if formatted != source {
            if is_stdin {
                eprintln!("✗ Input is not formatted");
            } else {
                eprintln!("✗ {} is not formatted", path.display());
            }
            std::process::exit(1);
        }
        if is_stdin {
            println!("✓ Input is formatted");
        } else {
            println!("✓ {} is formatted", path.display());
        }
    } else if write {
        if is_stdin {
            // Cannot write back to stdin, just print
            print!("{}", formatted);
        } else {
            // Write mode: write formatted output back to file
            if formatted != source {
                fs::write(&path, &formatted)
                    .with_context(|| format!("failed to write file: {}", path.display()))?;
                println!("✓ Formatted {}", path.display());
            } else {
                println!("✓ {} already formatted", path.display());
            }
        }
    } else {
        // Default mode: print formatted output to stdout
        print!("{}", formatted);
    }

    Ok(())
}
